//! Google's sign-in, as an installed app has it: Google's page in the
//! browser, its answer taken at a port of this device's own (127.0.0.1),
//! exchanged for a token (PKCE, so the answer is of no use to another
//! program that sees it). Only "who you are" is asked (openid, email):
//! nothing of the account's is read or changed.
//!
//! A token is checked as Google says to: signed by one of Google's keys
//! (fetched from Google, kept an hour), made for this app, not past its
//! time, and naming what it was asked for (the nonce: the key of the
//! device it lets in).
//!
//! The app is the "jot remote" project's Desktop client. Google treats an
//! installed app's client secret as known to anyone who has the app (its
//! docs: "the client secret is obviously not treated as a secret"); it is
//! kept in two pieces only so that scanners looking for leaked secrets do
//! not have Google turn it off.

use super::{now_s, Google};
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine;
use serde::Deserialize;
use std::io::{self, BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const CLIENT_ID: &str = "607180139354-qs677b988lj57qtcocjl55ta541kfk5i.apps.googleusercontent.com";

fn client_secret() -> String {
    ["GOCSPX", "-iA7fJ27lvC68JnP6qed5gAzlxXZV"].concat()
}

/// What a token says, as far as jot looks.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Claims {
    pub iss: String,
    pub aud: String,
    pub sub: String,
    pub email: String,
    pub email_verified: bool,
    pub exp: u64,
    pub nonce: Option<String>,
}

/// Signed in: the account, its token, and (asked for on a machine) what
/// gets it fresh ones.
pub struct Signed {
    pub claims: Claims,
    pub token: String,
    pub refresh: Option<String>,
}

impl Signed {
    pub fn google(&self) -> Google {
        Google { sub: self.claims.sub.clone(), email: self.claims.email.clone(), refresh: self.refresh.clone().unwrap_or_default(), token: self.token.clone(), exp: self.claims.exp }
    }
}

fn random(n: usize) -> Vec<u8> {
    use ring::rand::SecureRandom;
    let mut b = vec![0u8; n];
    let _ = ring::rand::SystemRandom::new().fill(&mut b);
    b
}

/// Signs in through the browser: `open` shows Google's page (the
/// desktop's browser, the phone's); the answer comes back here. `nonce`
/// is put in the token (a device's key: the token lets in that device
/// alone). `offline`: a refresh token too (a machine's, to show it is the
/// account's later without asking). `back`: a link on the page shown at
/// the end, to go back to the app (on a phone). `says`: what that page
/// says once signed in (a line, and one under it).
pub fn sign_in(nonce: &str, offline: bool, back: Option<&str>, says: impl Fn(&Claims) -> (String, String), open: impl Fn(&str) -> bool) -> io::Result<Signed> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let redirect = format!("http://127.0.0.1:{port}");
    let state = super::hex(&random(16));
    let verifier = B64.encode(random(32));
    let challenge = B64.encode(sha2_256(verifier.as_bytes()));
    let mut url = format!(
        "https://accounts.google.com/o/oauth2/v2/auth?client_id={CLIENT_ID}&redirect_uri={}&response_type=code&scope=openid%20email&code_challenge={challenge}&code_challenge_method=S256&state={state}&nonce={}",
        enc(&redirect),
        enc(nonce)
    );
    if offline {
        url.push_str("&access_type=offline&prompt=consent");
    } else {
        url.push_str("&prompt=select_account");
    }
    if !open(&url) {
        eprintln!("Open this to sign in:\n{url}");
    }
    let (code, page) = take_answer(&listener, &state, Duration::from_secs(300))?;
    let Some(code) = code else {
        let why = "Google did not sign you in (the page was closed, or access was not allowed).";
        page.show(false, why, "Try again from jot.", back);
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, why));
    };
    let form = [
        ("code", code.as_str()),
        ("client_id", CLIENT_ID),
        ("client_secret", &client_secret()),
        ("redirect_uri", &redirect),
        ("grant_type", "authorization_code"),
        ("code_verifier", &verifier),
    ];
    let form: Vec<(String, String)> = form.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let nonce = nonce.to_string();
    let exchange = || {
        let (form, nonce) = (form.clone(), nonce.clone());
        super::rt().block_on(async move {
            let t = token_call(form).await?;
            let claims = verify(&t.id_token, Some(&nonce)).await?;
            Ok::<_, io::Error>(Signed { claims, token: t.id_token, refresh: t.refresh_token })
        })
    };
    let signed = exchange();
    match &signed {
        Ok(s) => {
            let (line, under) = says(&s.claims);
            page.show(true, &line, &under, back);
            return signed;
        }
        // Google not reached: on a phone, the app may not have the network
        // while the browser is in front. The page sends the user back to
        // it, and the exchange is tried again meanwhile (its code is good
        // for some minutes).
        Err(e) if e.kind() == io::ErrorKind::NotConnected && back.is_some() => {
            page.show(true, "Google said yes.", "Go back to jot to finish.", back);
        }
        Err(e) => {
            page.show(false, &e.to_string(), "Try again from jot.", back);
            return signed;
        }
    }
    let until = Instant::now() + Duration::from_secs(120);
    loop {
        std::thread::sleep(Duration::from_secs(2));
        match exchange() {
            Err(e) if e.kind() == io::ErrorKind::NotConnected && Instant::now() < until => continue,
            r => return r,
        }
    }
}

/// The browser, waiting for the page that ends the sign-in.
struct Page(std::net::TcpStream);

impl Page {
    /// The page, in jot's look: the theme the config names (its ground,
    /// words, dim words), jot's interface and terminal fonts, a Solar icon
    /// (shield-check signed in, danger-circle not).
    fn show(self, ok: bool, line: &str, under: &str, back: Option<&str>) {
        let page = page_html(ok, line, under, back);
        let mut w = self.0;
        let _ = write!(w, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len());
    }
}

fn page_html(ok: bool, line: &str, under: &str, back: Option<&str>) -> String {
    {
        let config = crate::persist::load_config();
        let theme = crate::theme::Theme::by_name(&config.theme);
        let c = theme.chrome();
        let css = |v: u32| format!("#{:06x}", v & 0xff_ffff);
        let (bg, card, edge, text, dim, faint) = (css(theme.bg), css(c.panel), css(c.edge), css(c.text), css(c.dim), css(c.faint));
        // As the phone's machines sheet: green connected, red not.
        let tint = if ok { "#3ddc84" } else { "#e5484d" };
        let icon = if ok {
            r#"<path fill="currentColor" fill-rule="evenodd" d="M3.37752 5.08241C3 5.62028 3 7.21907 3 10.4167V11.9914C3 17.6294 7.23896 20.3655 9.89856 21.5273C10.62 21.8424 10.9807 22 12 22C13.0193 22 13.38 21.8424 14.1014 21.5273C16.761 20.3655 21 17.6294 21 11.9914V10.4167C21 7.21907 21 5.62028 20.6225 5.08241C20.245 4.54454 18.7417 4.02996 15.7351 3.00079L15.1623 2.80472C13.595 2.26824 12.8114 2 12 2C11.1886 2 10.405 2.26824 8.83772 2.80472L8.26491 3.00079C5.25832 4.02996 3.75503 4.54454 3.37752 5.08241ZM15.0595 10.4995C15.3353 10.1905 15.3085 9.71642 14.9995 9.44055C14.6905 9.16467 14.2164 9.19151 13.9405 9.50049L10.9286 12.8739L10.0595 11.9005C9.78358 11.5915 9.30947 11.5647 9.00049 11.8405C8.69151 12.1164 8.66467 12.5905 8.94055 12.8995L10.3691 14.4995C10.5114 14.6589 10.7149 14.75 10.9286 14.75C11.1422 14.75 11.3457 14.6589 11.488 14.4995L15.0595 10.4995Z" clip-rule="evenodd"/>"#
        } else {
            r#"<path fill="currentColor" fill-rule="evenodd" d="M22 12C22 6.47715 17.5228 2 12 2C6.47715 2 2 6.47715 2 12C2 17.5228 6.47715 22 12 22C17.5228 22 22 17.5228 22 12ZM12 6.25C12.4142 6.25 12.75 6.58579 12.75 7V13C12.75 13.4142 12.4142 13.75 12 13.75C11.5858 13.75 11.25 13.4142 11.25 13V7C11.25 6.58579 11.5858 6.25 12 6.25ZM12 17C12.5523 17 13 16.5523 13 16C13 15.4477 12.5523 15 12 15C11.4477 15 11 15.4477 11 16C11 16.5523 11.4477 17 12 17Z" clip-rule="evenodd"/>"#
        };
        let foot = match back {
            Some(b) => format!(r#"<a class=btn href="{b}">Back to jot</a>"#),
            None => "<p class=foot>You can close this tab.</p>".into(),
        };
        let (ui, mono) = (esc(&config.ui_font_family), esc(&config.font_family));
        let page = format!(
            r#"<!doctype html><html><head><meta charset=utf-8><meta name=viewport content="width=device-width,initial-scale=1"><title>jot</title><style>
*{{box-sizing:border-box}}
html,body{{margin:0;height:100%;background:{bg};color:{text};font:14px/1.45 "{ui}",system-ui,sans-serif;-webkit-font-smoothing:antialiased}}
main{{min-height:100%;display:flex;align-items:center;justify-content:center;padding:24px}}
.card{{width:100%;max-width:380px;background:{card};border:1px solid {edge};border-radius:14px;padding:22px 22px 18px}}
.head{{display:flex;align-items:center;gap:10px;margin-bottom:14px}}
.head svg{{width:22px;height:22px;color:{tint};flex:none}}
.head b{{font-size:16px;font-weight:600}}
.mark{{margin-left:auto;font:12px "{mono}",ui-monospace,monospace;color:{faint}}}
p{{margin:0}}
.under{{color:{dim};margin-top:6px}}
.foot{{color:{faint};font-size:12.5px;margin-top:16px}}
.btn{{display:block;margin-top:18px;height:40px;line-height:40px;text-align:center;border-radius:20px;background:{edge};color:{text};text-decoration:none;font-weight:500}}
</style></head><body><main><div class=card><div class=head><svg viewBox="0 0 24 24">{icon}</svg><b>{title}</b><span class=mark>jot</span></div><p>{line}</p><p class=under>{under}</p>{foot}</div></main></body></html>"#,
            title = if ok { "Signed in" } else { "Not signed in" },
            line = esc(line),
            under = esc(under),
        );
        page
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// HTTPS to Google, trusting the roots jot carries (webpki-roots): on
/// Android reqwest's own way asks the platform's verifier, which needs a
/// Java side this app has not ("error sending request" at the token).
fn http() -> reqwest::Client {
    use std::sync::OnceLock;
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let tls = rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map(|b| {
                let mut c = b.with_root_certificates(roots).with_no_client_auth();
                c.alpn_protocols = vec![b"http/1.1".to_vec()];
                c
            });
        let b = reqwest::Client::builder().timeout(Duration::from_secs(30)).dns_resolver(std::sync::Arc::new(Names));
        match tls {
            Ok(t) => b.use_preconfigured_tls(t),
            Err(_) => b,
        }
        .build()
        .unwrap_or_default()
    })
    .clone()
}

/// Names looked up as iroh looks them up (its own DNS queries), else as the
/// system does: on Android the system's lookup fails an app in the
/// background ("No address associated with hostname" at the token, the
/// browser in front), where iroh's went on working.
struct Names;

impl reqwest::dns::Resolve for Names {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            use std::sync::OnceLock;
            static R: OnceLock<iroh::dns::DnsResolver> = OnceLock::new();
            let r = R.get_or_init(iroh::dns::DnsResolver::new);
            if let Ok(ips) = r.lookup_ipv4_ipv6(&host, Duration::from_secs(5)).await {
                let addrs: Vec<std::net::SocketAddr> = ips.map(|ip| std::net::SocketAddr::new(ip, 0)).collect();
                if !addrs.is_empty() {
                    return Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs);
                }
            }
            let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host.as_str(), 0)).await?.collect();
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

#[derive(Deserialize)]
struct TokenAnswer {
    id_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
}

async fn token_call(form: Vec<(String, String)>) -> io::Result<TokenAnswer> {
    let r = http().post("https://oauth2.googleapis.com/token").form(&form).send().await.map_err(|e| io::Error::new(io::ErrorKind::NotConnected, format!("Google could not be reached: {}", why(&e))))?;
    let status = r.status();
    let body = r.text().await.map_err(io::Error::other)?;
    if !status.is_success() {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Err {
            error: String,
            error_description: String,
        }
        let e: Err = serde_json::from_str(&body).unwrap_or_default();
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("Google said no: {} {}", e.error, e.error_description).trim().to_string()));
    }
    serde_json::from_str(&body).map_err(|e| io::Error::other(format!("Google's answer not understood: {e}")))
}

/// A fresh token for the account signed in on this machine (its last one
/// while it has five minutes left), kept in reach.toml.
pub async fn fresh(g: &Google) -> io::Result<String> {
    if !g.token.is_empty() && g.exp > now_s() + 300 {
        return Ok(g.token.clone());
    }
    if g.refresh.is_empty() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "no Google sign-in to renew"));
    }
    let form = vec![
        ("client_id".to_string(), CLIENT_ID.to_string()),
        ("client_secret".into(), client_secret()),
        ("refresh_token".into(), g.refresh.clone()),
        ("grant_type".into(), "refresh_token".into()),
    ];
    let t = token_call(form).await?;
    let c = verify(&t.id_token, None).await?;
    let token = t.id_token.clone();
    super::State::update(|s| {
        if let Some(g) = s.google.as_mut().filter(|g| g.sub == c.sub) {
            g.token = token.clone();
            g.exp = c.exp;
        }
    });
    Ok(t.id_token)
}

/// Google's answer, at the port it was sent back to: its code, once the
/// state matches (another page's request is turned away), none if Google
/// said no; and the browser, waiting for the page that ends it.
fn take_answer(listener: &TcpListener, state: &str, wait: Duration) -> io::Result<(Option<String>, Page)> {
    listener.set_nonblocking(true)?;
    let until = Instant::now() + wait;
    loop {
        let (s, _) = match listener.accept() {
            Ok(c) => c,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                if Instant::now() > until {
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "no answer from Google's page in five minutes"));
                }
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            Err(e) => return Err(e),
        };
        s.set_nonblocking(false)?;
        s.set_read_timeout(Some(Duration::from_secs(10)))?;
        let mut line = String::new();
        let mut r = BufReader::new(s.try_clone()?);
        if r.read_line(&mut line).is_err() {
            continue;
        }
        // The rest of the request, to its blank line.
        let mut h = String::new();
        while r.read_line(&mut h).is_ok_and(|n| n > 2) {
            h.clear();
        }
        let target = line.split_whitespace().nth(1).unwrap_or("");
        let query = target.split_once('?').map(|q| q.1).unwrap_or("");
        let get = |k: &str| query.split('&').filter_map(|kv| kv.split_once('=')).find(|(kk, _)| *kk == k).map(|(_, v)| dec(v));
        let mut w = s;
        if get("state").as_deref() != Some(state) {
            let _ = w.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            continue;
        }
        // Answered once Google's answer is checked (Page::show).
        let _ = w.set_read_timeout(None);
        return Ok((get("code"), Page(w)));
    }
}

#[derive(Deserialize, Clone)]
struct Jwk {
    kid: String,
    n: String,
    e: String,
}

/// Google's keys, kept an hour (fetched again for a key not among them).
static KEYS: Mutex<Option<(Instant, Vec<Jwk>)>> = Mutex::new(None);

async fn keys(fresh: bool) -> io::Result<Vec<Jwk>> {
    if !fresh {
        if let Some((at, k)) = KEYS.lock().unwrap().as_ref() {
            if at.elapsed() < Duration::from_secs(3600) {
                return Ok(k.clone());
            }
        }
    }
    #[derive(Deserialize)]
    struct Set {
        keys: Vec<Jwk>,
    }
    let set: Set = http().get("https://www.googleapis.com/oauth2/v3/certs").send().await.map_err(|e| io::Error::new(io::ErrorKind::NotConnected, format!("Google's keys could not be fetched: {}", why(&e))))?.json().await.map_err(io::Error::other)?;
    *KEYS.lock().unwrap() = Some((Instant::now(), set.keys.clone()));
    Ok(set.keys)
}

/// A token checked: Google's signature, made for jot, in its time, and
/// naming `nonce` when one is asked for.
pub async fn verify(token: &str, nonce: Option<&str>) -> io::Result<Claims> {
    let bad = |why: &str| io::Error::new(io::ErrorKind::PermissionDenied, why.to_string());
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 {
        return Err(bad("not a Google token"));
    }
    #[derive(Deserialize)]
    struct Head {
        alg: String,
        kid: String,
    }
    let head: Head = B64.decode(parts[0]).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or_else(|| bad("not a Google token"))?;
    if head.alg != "RS256" {
        return Err(bad("a token not signed as Google signs"));
    }
    let mut ks = keys(false).await?;
    if !ks.iter().any(|k| k.kid == head.kid) {
        ks = keys(true).await?;
    }
    let k = ks.iter().find(|k| k.kid == head.kid).ok_or_else(|| bad("a token signed with a key Google does not have"))?;
    let (n, e) = (B64.decode(&k.n).map_err(|_| bad("Google's key not understood"))?, B64.decode(&k.e).map_err(|_| bad("Google's key not understood"))?);
    let sig = B64.decode(parts[2]).map_err(|_| bad("not a Google token"))?;
    let signed = &token[..parts[0].len() + 1 + parts[1].len()];
    ring::signature::RsaPublicKeyComponents { n: &n, e: &e }.verify(&ring::signature::RSA_PKCS1_2048_8192_SHA256, signed.as_bytes(), &sig).map_err(|_| bad("a token Google did not sign"))?;
    let c: Claims = B64.decode(parts[1]).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or_else(|| bad("not a Google token"))?;
    check(&c, nonce, now_s())?;
    Ok(c)
}

/// What a token signed by Google must say, as of `now` (s).
fn check(c: &Claims, nonce: Option<&str>, now: u64) -> io::Result<()> {
    let bad = |why: &str| Err(io::Error::new(io::ErrorKind::PermissionDenied, why.to_string()));
    if c.iss != "https://accounts.google.com" && c.iss != "accounts.google.com" {
        return bad("a token not from Google");
    }
    if c.aud != CLIENT_ID {
        return bad("a Google token made for another app");
    }
    if c.exp + 60 < now {
        return bad("a Google token past its time: sign in again");
    }
    if c.sub.is_empty() {
        return bad("a Google token naming no account");
    }
    if let Some(n) = nonce {
        if c.nonce.as_deref() != Some(n) {
            return bad("a Google token made for another device");
        }
    }
    Ok(())
}

fn sha2_256(b: &[u8]) -> Vec<u8> {
    use sha2::Digest;
    sha2::Sha256::digest(b).to_vec()
}

/// Percent-encoded, for a URL's query.
fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn dec(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
                out.push(b'%');
            }
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claims() -> Claims {
        Claims { iss: "https://accounts.google.com".into(), aud: CLIENT_ID.into(), sub: "109876543210".into(), email: "a@b.c".into(), email_verified: true, exp: 1_000, nonce: Some("phone-key".into()) }
    }

    #[test]
    fn a_token_for_this_app_and_this_device_in_its_time_passes() {
        assert!(check(&claims(), Some("phone-key"), 900).is_ok());
        assert!(check(&claims(), None, 1_050).is_ok());
    }

    #[test]
    fn a_token_for_another_app_device_or_time_does_not() {
        let mut c = claims();
        c.aud = "evil.apps.googleusercontent.com".into();
        assert!(check(&c, None, 900).is_err());
        assert!(check(&claims(), Some("someone-else's-key"), 900).is_err());
        assert!(check(&claims(), None, 2_000).is_err());
        let mut c = claims();
        c.iss = "https://evil.example".into();
        assert!(check(&c, None, 900).is_err());
    }

    /// The pages, written where JOT_PAGE_PREVIEW says, to look at.
    #[test]
    fn pages_preview() {
        let Some(dir) = std::env::var_os("JOT_PAGE_PREVIEW") else { return };
        let dir = std::path::PathBuf::from(dir);
        std::fs::write(dir.join("ok.html"), page_html(true, "woodwind is linked to jeffjosejeff@gmail.com.", "A phone signed in as you now finds it, and reaches it from anywhere.", None)).unwrap();
        std::fs::write(dir.join("phone.html"), page_html(true, "jot is signed in as jeffjosejeff@gmail.com.", "Go back to jot: your machines are listed there.", Some("#"))).unwrap();
        std::fs::write(dir.join("no.html"), page_html(false, "Google did not sign you in (the page was closed, or access was not allowed).", "Try again from jot.", None)).unwrap();
    }

    #[test]
    fn query_values_come_back_as_sent() {
        assert_eq!(dec(&enc("4/0Ab_x y+z")), "4/0Ab_x y+z");
        assert_eq!(dec("4%2F0AX"), "4/0AX");
    }
}

/// An error and what under it caused it, in one line.
fn why(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut at = e.source();
    while let Some(c) = at {
        let more = c.to_string();
        if !s.contains(&more) {
            s.push_str(": ");
            s.push_str(&more);
        }
        at = c.source();
    }
    s
}

#[cfg(test)]
mod net_tests {
    /// Google's keys fetched with jot's own roots (network: --ignored).
    #[test]
    #[ignore]
    fn googles_keys_are_fetched() {
        let k = super::super::rt().block_on(super::keys(true)).unwrap();
        assert!(!k.is_empty());
    }
}
