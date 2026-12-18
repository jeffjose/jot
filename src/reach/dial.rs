//! A device's side (the phone; `jot mobile` on a desktop): machines found
//! on this network by mDNS or in the Google account's record, reached by
//! their keys, the session's protocol then carried as over `jot bridge`.
//!
//! A machine found only in the record (not yet reached) must show a
//! Google token of the account signed in with here: the record can be
//! written by anyone who knows the account's number, so the machine it
//! names proves it is the account's before anything is typed into it.
//! One reached before is known by its key (iroh's handshake proves it).

use super::{google, read_line, write_line, Answer, Hello, Machine, State, ALPN};
use iroh::endpoint::presets;
use iroh::Endpoint;
use std::io;
use std::os::unix::net::UnixStream;
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::OnceCell;

/// How a machine was found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Via {
    /// mDNS, on this network.
    Home,
    /// The Google account's record.
    Google,
}

/// Machines found while the app runs: name, key, how.
static FOUND: Mutex<Vec<(String, String, Via)>> = Mutex::new(Vec::new());

/// What the phone is doing about reaching, in words (shown on the
/// machines sheet): looking, signing in, an error.
static SAYS: Mutex<String> = Mutex::new(String::new());

pub fn says() -> String {
    SAYS.lock().unwrap().clone()
}

fn say(s: impl Into<String>) {
    let s = s.into();
    if !s.is_empty() {
        super::note(&s);
    }
    *SAYS.lock().unwrap() = s;
}

/// The machines found so far (this network's, the account's), and those
/// reached before: name, key, how found (None: reached before).
pub fn machines() -> Vec<(String, String, Option<Via>)> {
    let mut out: Vec<(String, String, Option<Via>)> = FOUND.lock().unwrap().iter().map(|(n, i, v)| (n.clone(), i.clone(), Some(*v))).collect();
    for m in State::load().machines {
        if !out.iter().any(|o| o.0 == m.name) {
            out.push((m.name, m.id, None));
        }
    }
    out
}

fn found(name: &str, id: &str, via: Via) -> bool {
    let mut f = FOUND.lock().unwrap();
    // On this network beats in the record.
    if let Some(e) = f.iter_mut().find(|e| e.0 == name) {
        if e.1 == id && (e.2 == via || via == Via::Google) {
            return false;
        }
        *e = (name.to_string(), id.to_string(), via);
        return true;
    }
    super::note(format!("found {name} ({via:?})"));
    f.push((name.to_string(), id.to_string(), via));
    true
}

static EP: OnceCell<Endpoint> = OnceCell::const_new();
static MDNS: OnceCell<iroh_mdns_address_lookup::MdnsAddressLookup> = OnceCell::const_new();

async fn endpoint() -> io::Result<&'static Endpoint> {
    EP.get_or_try_init(|| async {
        let ep = Endpoint::builder(presets::N0).secret_key(State::secret()).bind().await.map_err(|e| io::Error::other(format!("{e}")))?;
        // Others on this network, found (this one not told).
        if let Ok(m) = iroh_mdns_address_lookup::MdnsAddressLookup::builder().advertise(false).build(ep.id()) {
            if let Ok(l) = ep.address_lookup() {
                l.add(m.clone());
            }
            let _ = MDNS.set(m);
        }
        Ok(ep)
    })
    .await
}

/// Looks for jot machines on this network, from now on: `wake` is called
/// when one is found.
pub fn watch_home(wake: impl Fn() + Send + Sync + 'static) {
    super::rt().spawn(async move {
        if let Err(e) = endpoint().await {
            say(format!("Can't look for machines: {e}"));
            return;
        }
        let Some(m) = MDNS.get() else { return };
        use n0_future::StreamExt;
        let mut events = m.subscribe().await;
        while let Some(ev) = events.next().await {
            if let iroh_mdns_address_lookup::DiscoveryEvent::Discovered { endpoint_info, .. } = ev {
                let Some(name) = endpoint_info.data.user_data().and_then(|u| u.as_ref().strip_prefix("jot:").map(str::to_string)) else { continue };
                if found(&name, &endpoint_info.endpoint_id.to_string(), Via::Home) {
                    wake();
                }
            }
        }
    });
}

/// Signs in with Google (the browser shows Google's page; `open` opens
/// it), then lists the account's machines: `wake` when done.
pub fn sign_in(open: impl Fn(&str) -> bool + Send + 'static, back: Option<String>, wake: impl Fn() + Send + Sync + 'static) {
    std::thread::spawn(move || {
        say("Waiting for Google…");
        wake();
        let me = State::id();
        match google::sign_in(&me, false, back.as_deref(), |c| (format!("jot is signed in as {}.", c.email), "Go back to jot: your machines are listed there.".into()), open) {
            Ok(s) => {
                let g = s.google();
                let email = g.email.clone();
                let sub = g.sub.clone();
                State::update(|st| st.google = Some(g));
                say(format!("Signed in as {email} · looking for its machines…"));
                wake();
                list_account(&sub, &email);
                // Each machine told of this phone now, while the token is
                // good (an hour): from then on it lets the phone in by its
                // key, from anywhere, with no sign-in (one let in only for
                // being on its network did not keep it).
                let (mut told, mut not) = (0, Vec::new());
                for (name, _, _) in machines() {
                    match dial(&name) {
                        Ok(s) => {
                            told += 1;
                            drop(s);
                        }
                        Err(e) => not.push(format!("{name}: {e}")),
                    }
                }
                let knows = if told == 1 { "1 machine knows this phone".to_string() } else { format!("{told} machines know this phone") };
                if not.is_empty() {
                    say(format!("Signed in as {email} · {knows}"));
                } else {
                    say(format!("Signed in as {email} · {knows} · not reached: {}", not.join("; ")));
                }
            }
            Err(e) => say(format!("Not signed in: {e}")),
        }
        wake();
    });
}

/// The account's machines, from its record (signed in before): on
/// opening, for machines the phone has not reached yet.
pub fn look_up(wake: impl Fn() + Send + Sync + 'static) {
    let Some(g) = State::load().google else { return };
    std::thread::spawn(move || {
        list_account(&g.sub, &g.email);
        wake();
    });
}

fn list_account(sub: &str, email: &str) {
    match super::rt().block_on(super::dir::list(sub)) {
        Ok(list) if list.is_empty() => say(format!("{email} has no machines yet: run jot google on one")),
        Ok(list) => {
            for e in &list {
                found(&e.name, &e.id, Via::Google);
            }
            say(format!("Signed in as {email}"));
        }
        Err(e) => say(format!("Signed in as {email} · its machines not found: {e}")),
    }
}

/// Signed out here: the account and its token forgotten (machines reached
/// keep letting this phone in by its key until removed there).
pub fn sign_out() {
    State::update(|s| s.google = None);
    FOUND.lock().unwrap().retain(|e| e.2 != Via::Google);
    say("");
}

/// Whether `host` is one this phone reaches by its key.
pub fn knows(host: &str) -> bool {
    machines().iter().any(|m| m.0 == host)
}

/// The session on `host`, reached: one end of a socket the session's
/// protocol goes over (the other end carried to the machine).
pub fn dial(host: &str) -> io::Result<UnixStream> {
    let (_, id, via) = machines().into_iter().find(|m| m.0 == host).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{host} not found")))?;
    let st = State::load();
    let reached_before = st.machines.iter().any(|m| m.id == id);
    // A token while it is good: a machine not reached before (or no longer
    // knowing this phone) takes it; one that knows the phone ignores it.
    let token = st.google.as_ref().filter(|g| g.exp > super::now_s() + 60 && !g.token.is_empty()).map(|g| g.token.clone());
    // Found only in the record: it must show it is the account's.
    let must_prove = (!reached_before && via == Some(Via::Google)).then(|| st.google.as_ref().map(|g| g.sub.clone())).flatten();
    if !reached_before && via == Some(Via::Google) && token.is_none() {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("Sign in with Google again to reach {host}")));
    }
    let me = device_name();
    let id2 = id.clone();
    let (stream, name) = super::rt().block_on(async move {
        let ep = endpoint().await?;
        let key: iroh::PublicKey = id2.parse().map_err(|e| io::Error::other(format!("{e}")))?;
        let conn = tokio::time::timeout(Duration::from_secs(25), ep.connect(key, ALPN)).await.map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "no answer in 25 s"))?.map_err(|e| io::Error::other(format!("{e}")))?;
        let (mut send, mut recv) = conn.open_bi().await.map_err(io::Error::other)?;
        write_line(&mut send, &Hello { token, name: me }).await?;
        let a: Answer = tokio::time::timeout(Duration::from_secs(20), read_line(&mut recv)).await.map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "no answer"))?.and_then(|l| serde_json::from_str(&l).map_err(io::Error::other))?;
        if !a.ok {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, a.why.unwrap_or_else(|| "not let in".into())));
        }
        if let Some(sub) = must_prove {
            let proof = a.proof.as_deref().ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "it could not show it is your account's machine"))?;
            let c = google::verify(proof, None).await?;
            if c.sub != sub {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, "it is not your account's machine"));
            }
        }
        let (mine, theirs) = UnixStream::pair()?;
        theirs.set_nonblocking(true)?;
        let theirs = tokio::net::UnixStream::from_std(theirs)?;
        tokio::spawn(async move {
            let (mut r, mut w) = theirs.into_split();
            let up = async {
                let _ = tokio::io::copy(&mut r, &mut send).await;
                let _ = send.finish();
            };
            let down = async {
                let _ = tokio::io::copy(&mut recv, &mut w).await;
                let _ = tokio::io::AsyncWriteExt::shutdown(&mut w).await;
            };
            tokio::join!(up, down);
            conn.close(0u32.into(), b"bye");
        });
        Ok::<_, io::Error>((mine, a.name))
    })
    .inspect_err(|e| super::note(format!("{host}: not reached: {e}")))?;
    super::note(format!("{host}: reached ({})", match via { Some(Via::Home) => "on this network", Some(Via::Google) => "found by Google", None => "known" }));
    if !reached_before {
        State::update(|s| {
            s.machines.retain(|m| m.id != id && m.name != name);
            s.machines.push(Machine { name: name.clone(), id: id.clone() });
        });
    }
    Ok(stream)
}

/// This device, as a machine's list of devices names it.
fn device_name() -> String {
    #[cfg(target_os = "android")]
    {
        crate::mobile::platform::device_name().unwrap_or_else(|| "Android phone".into())
    }
    #[cfg(not(target_os = "android"))]
    {
        crate::mux::hostname().to_string()
    }
}
