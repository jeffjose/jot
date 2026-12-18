//! Reaching a machine's session from anywhere: a phone on 5G, a laptop in
//! a hotel, with nothing set up but a Google sign-in (the user, 2026-12-17:
//! "if I can prove to Google I am jeffrey, then jot should trust me").
//!
//! - Each machine runs `jot gate` (started by its session, as web-host is):
//!   an iroh endpoint with a key of its own, dialed by that key from
//!   anywhere, directly where the networks allow and through a relay
//!   (which only passes encrypted bytes) where they do not.
//! - At home a phone finds it by mDNS and is let in without a sign-in.
//! - From outside, the phone signs in with Google: its token, made for this
//!   app and naming the phone's own key (so it is of no use to anyone
//!   else), is what the machine checks against the Google account linked
//!   to it with `jot google`. The machine shows its own Google token back,
//!   so a machine that is not the user's cannot pass for one.
//! - Where the machines are is listed on the BitTorrent DHT under a key
//!   made from the Google account (dir.rs), for a new phone to find them.
//! - A device let in once is remembered by its key, and comes in again
//!   without Google.
//!
//! What is kept is in reach.toml (state dir, readable only by the user):
//! this device's key, its Google sign-in, the devices let in (on a
//! machine), the machines reached (on a phone).

pub mod cli;
pub mod dial;
pub mod dir;
pub mod gate;
pub mod google;

use serde::{Deserialize, Serialize};
use std::io;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::OnceLock;

/// What a connection is for: the session's own protocol, after a hello.
pub const ALPN: &[u8] = b"jot/reach/1";

/// The runtime iroh, the DHT and Google's sign-in run on: two threads,
/// made the first time one is needed.
pub fn rt() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("reach").enable_all().build().expect("reach: no runtime"))
}

/// What is kept: reach.toml.
#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct State {
    /// This machine lets no one in from another device (Settings, or
    /// `jot reach off`).
    pub off: bool,
    /// This device's key (hex): what it is known and dialed by.
    pub key: String,
    /// The Google account signed in with here, if any.
    pub google: Option<Google>,
    /// On a machine: the devices let in, by their keys.
    pub devices: Vec<Device>,
    /// On a phone: the machines reached, by their keys.
    pub machines: Vec<Machine>,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Google {
    /// The account's number, what tokens name it by.
    pub sub: String,
    pub email: String,
    /// On a machine: what gets it a fresh token, to show it is the
    /// user's, without asking again.
    pub refresh: String,
    /// The last token, and when (s) it ends.
    pub token: String,
    pub exp: u64,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Device {
    pub id: String,
    pub name: String,
    /// When it was let in (ms).
    pub added: u64,
    /// When it was last in (ms).
    pub seen: u64,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Machine {
    pub name: String,
    pub id: String,
}

impl State {
    pub fn path() -> PathBuf {
        crate::persist::state_dir().join("reach.toml")
    }

    pub fn load() -> State {
        std::fs::read_to_string(Self::path()).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
    }

    /// Written whole, then put in place: readable by the user alone.
    pub fn save(&self) -> io::Result<()> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let path = Self::path();
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let text = toml::to_string(self).map_err(io::Error::other)?;
        let tmp = path.with_extension(format!("toml.{}", std::process::id()));
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        f.write_all(text.as_bytes())?;
        drop(f);
        std::fs::rename(tmp, path)
    }

    /// Changed as it is now on disk (another process may have written it).
    pub fn update<T>(f: impl FnOnce(&mut State) -> T) -> T {
        let mut s = State::load();
        let t = f(&mut s);
        if let Err(e) = s.save() {
            crate::debuglog::log(format!("reach: not saved: {e}"));
        }
        t
    }

    /// This device's key, made the first time.
    pub fn secret() -> iroh::SecretKey {
        let s = State::load();
        if let Some(k) = unhex(&s.key).and_then(|b| <[u8; 32]>::try_from(b.as_slice()).ok()) {
            return iroh::SecretKey::from_bytes(&k);
        }
        let k = iroh::SecretKey::generate();
        State::update(|s| s.key = hex(&k.to_bytes()));
        k
    }

    /// This device's id, as others know it.
    pub fn id() -> String {
        Self::secret().public().to_string()
    }
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || s.is_empty() {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

/// An address on the same network as this one: private, link-local or
/// this machine's own. Not 100.64/10, which a carrier's or Tailscale's
/// network uses: being on it is not being at home.
pub fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() || v.is_link_local() || v.is_loopback(),
        IpAddr::V6(v) => {
            if let Some(v4) = v.to_ipv4_mapped() {
                return private(IpAddr::V4(v4));
            }
            let s = v.segments()[0];
            v.is_loopback() || (s & 0xfe00) == 0xfc00 || (s & 0xffc0) == 0xfe80
        }
    }
}

/// What a device says first: its token (if it signed in with Google) and
/// its name, as the machine's list of devices shows it.
#[derive(Serialize, Deserialize, Default, Debug)]
#[serde(default)]
pub struct Hello {
    pub token: Option<String>,
    pub name: String,
}

/// The machine's answer: in or not (and why), its name, and its own token
/// (proof that it is the account's) when it has one.
#[derive(Serialize, Deserialize, Default, Debug)]
#[serde(default)]
pub struct Answer {
    pub ok: bool,
    pub why: Option<String>,
    pub name: String,
    pub proof: Option<String>,
}

/// One line of JSON, read a byte at a time (what follows it is the
/// session's, not to be read here).
pub async fn read_line<R: tokio::io::AsyncRead + Unpin>(r: &mut R) -> io::Result<String> {
    use tokio::io::AsyncReadExt;
    let mut line = Vec::new();
    let mut b = [0u8; 1];
    loop {
        if r.read(&mut b).await? == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the other side hung up"));
        }
        if b[0] == b'\n' {
            break;
        }
        line.push(b[0]);
        if line.len() > 64 << 10 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "a hello too long"));
        }
    }
    String::from_utf8(line).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "a hello not in UTF-8"))
}

pub async fn write_line<W: tokio::io::AsyncWrite + Unpin, T: Serialize>(w: &mut W, v: &T) -> io::Result<()> {
    use tokio::io::AsyncWriteExt;
    let mut s = serde_json::to_string(v).map_err(io::Error::other)?;
    s.push('\n');
    w.write_all(s.as_bytes()).await
}

/// What reaching did, told always (it is rare, and what is wanted when a
/// phone in a hotel does not get in): reach.log in the state dir (the last
/// 256 KB), and Android's log on a phone.
pub fn note(line: impl AsRef<str>) {
    use std::io::Write;
    let line = line.as_ref();
    #[cfg(target_os = "android")]
    log::info!("reach: {line}");
    crate::debuglog::log(format!("reach: {line}"));
    let path = crate::persist::state_dir().join("reach.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 256 << 10) {
        let _ = std::fs::rename(&path, path.with_extension("log.old"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let t = crate::mux::now_ms() / 1000;
        let _ = writeln!(f, "{t} {line}");
    }
}

/// Now, in seconds.
pub fn now_s() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_addresses_are_private_and_the_rest_are_not() {
        for a in ["192.168.1.20", "10.0.0.5", "172.20.1.1", "169.254.3.3", "127.0.0.1", "fd7a:115c::1", "fe80::1", "::ffff:192.168.0.9"] {
            assert!(private(a.parse().unwrap()), "{a}");
        }
        for a in ["8.8.8.8", "100.101.102.103", "2001:4860::8888", "172.32.0.1"] {
            assert!(!private(a.parse().unwrap()), "{a}");
        }
    }

    #[test]
    fn hex_goes_and_comes_back() {
        let b = [0u8, 1, 0xab, 0xff];
        assert_eq!(unhex(&hex(&b)).unwrap(), b);
        assert!(unhex("abc").is_none());
    }
}
