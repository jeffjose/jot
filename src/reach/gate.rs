//! `jot gate`: this machine's door, for a device elsewhere. Started by the
//! machine's session (as web-host is) unless reach.toml says off, it ends
//! when the session does.
//!
//! A device comes in when:
//! - it was let in before (its key is in the list of devices), or
//! - it shows a Google token made for jot, for this machine's account,
//!   naming the device's own key (it is then added to the list), or
//! - it is on this network (a direct path from a private address), with
//!   no sign-in at all (the user: "on LAN, we don't need any login");
//!   such a device is not added, so from outside it still signs in once.
//!
//! Each device let in gets the session, as `jot bridge` gives it to ssh.

use super::{google, read_line, write_line, Answer, Device, Hello, State, ALPN};
use iroh::endpoint::presets;
use iroh::{Endpoint, TransportAddr};
use std::io;
use std::process::{ChildStdin, Command, Stdio};
use std::time::{Duration, SystemTime};

/// The session's hold on its gate: started, ended, as reach.toml says.
#[derive(Default)]
pub struct Host {
    running: Option<(i32, ChildStdin)>,
    seen: Option<Option<SystemTime>>,
}

impl Host {
    /// Looked at now and then: whether to start it, or end it.
    pub fn check(&mut self) {
        if self.running.as_ref().is_some_and(|r| unsafe { libc::kill(r.0, 0) } != 0) {
            self.running = None;
            self.seen = None;
        }
        let now = std::fs::metadata(State::path()).and_then(|m| m.modified()).ok();
        if self.seen == Some(now) && self.running.is_some() {
            return;
        }
        self.seen = Some(now);
        let want = !State::load().off;
        if want == self.running.is_some() {
            return;
        }
        if !want {
            // Its stdin closed: it ends.
            self.running = None;
            return;
        }
        let Ok(exe) = std::env::current_exe() else { return };
        let exe = exe.to_string_lossy().trim_end_matches(" (deleted)").to_string();
        match Command::new(exe).arg("gate").stdin(Stdio::piped()).stdout(Stdio::null()).spawn() {
            Ok(mut c) => self.running = c.stdin.take().map(|i| (c.id() as i32, i)),
            Err(e) => crate::debuglog::log(format!("gate: not started: {e}")),
        }
    }
}

/// `jot gate`.
pub fn run() -> i32 {
    // Ended with the session that started it (its stdin closes); typed in
    // a terminal, with that terminal.
    std::thread::spawn(|| {
        let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
        std::process::exit(0);
    });
    match super::rt().block_on(serve()) {
        Ok(()) => 0,
        Err(e) => {
            crate::debuglog::log(format!("gate: {e}"));
            eprintln!("jot gate: {e}");
            1
        }
    }
}

/// The endpoint this machine is reached at, as `jot:NAME` to mDNS.
pub async fn endpoint() -> io::Result<Endpoint> {
    let name = crate::mux::hostname().to_string();
    let ud = iroh::endpoint_info::UserData::try_from(format!("jot:{name}")).map_err(|e| io::Error::other(format!("{e}")))?;
    let ep = Endpoint::builder(presets::N0)
        .secret_key(State::secret())
        .alpns(vec![ALPN.to_vec()])
        .user_data_for_address_lookup(ud)
        .bind()
        .await
        .map_err(|e| io::Error::other(format!("{e}")))?;
    match iroh_mdns_address_lookup::MdnsAddressLookup::builder().build(ep.id()) {
        Ok(m) => {
            if let Ok(l) = ep.address_lookup() {
                l.add(m);
            }
        }
        Err(e) => crate::debuglog::log(format!("gate: no mDNS: {e}")),
    }
    Ok(ep)
}

async fn serve() -> io::Result<()> {
    let ep = endpoint().await?;
    let name = crate::mux::hostname().to_string();
    crate::debuglog::log(format!("gate: {name} at {}", ep.id()));
    // Written in the account's record now, and every half hour; at once
    // when the account signed in with changes.
    let id = ep.id().to_string();
    tokio::spawn({
        let name = name.clone();
        async move {
            let mut last: Option<(String, std::time::Instant)> = None;
            loop {
                if let Some(g) = State::load().google {
                    let due = last.as_ref().is_none_or(|(sub, at)| *sub != g.sub || at.elapsed() > Duration::from_secs(1800));
                    if due {
                        match super::dir::publish(&g.sub, &name, &id).await {
                            Ok(n) => {
                                crate::debuglog::log(format!("gate: listed for {} ({n} machines)", g.email));
                                last = Some((g.sub.clone(), std::time::Instant::now()));
                            }
                            // Again in a minute.
                            Err(e) => crate::debuglog::log(format!("gate: not listed: {e}")),
                        }
                    }
                }
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
        }
    });
    while let Some(incoming) = ep.accept().await {
        let name = name.clone();
        tokio::spawn(async move {
            let Ok(accepting) = incoming.accept() else { return };
            let Ok(conn) = accepting.await else { return };
            if let Err(e) = let_in(conn, &name).await {
                crate::debuglog::log(format!("gate: {e}"));
            }
        });
    }
    Ok(())
}

/// Whether the device is on this network: a direct path to it from a
/// private address, within two seconds (a phone found by mDNS reaches the
/// machine directly at once; one outside comes through a relay first).
async fn at_home(conn: &iroh::endpoint::Connection) -> bool {
    // To try the way in from outside while at home.
    if std::env::var_os("JOT_REACH_AWAY").is_some() {
        return false;
    }
    let near = |a: &TransportAddr| matches!(a, TransportAddr::Ip(sa) if super::private(sa.ip()));
    tokio::time::timeout(Duration::from_secs(2), async {
        let mut ps = conn.paths_stream();
        ps.wait_any(|p| near(p.remote_addr())).await.is_some()
    })
    .await
    .unwrap_or(false)
}

async fn let_in(conn: iroh::endpoint::Connection, name: &str) -> io::Result<()> {
    let who = conn.remote_id().to_string();
    let (mut send, mut recv) = conn.accept_bi().await.map_err(io::Error::other)?;
    let hello: Hello = tokio::time::timeout(Duration::from_secs(20), read_line(&mut recv)).await.map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "no hello"))?.and_then(|l| serde_json::from_str(&l).map_err(io::Error::other))?;
    let st = State::load();
    let known = st.devices.iter().any(|d| d.id == who);
    let verdict: Result<&str, String> = if known {
        Ok("known")
    } else if let Some(t) = &hello.token {
        match (&st.google, google::verify(t, Some(&who)).await) {
            (None, _) => Err(format!("{name} is not linked to Google yet: run jot google on it")),
            (Some(g), Ok(c)) if c.sub == g.sub => {
                let dev = Device { id: who.clone(), name: hello.name.clone(), added: crate::mux::now_ms(), seen: crate::mux::now_ms() };
                State::update(|s| {
                    s.devices.retain(|d| d.id != who);
                    s.devices.push(dev);
                });
                Ok("google")
            }
            (Some(g), Ok(c)) => Err(format!("{name} is linked to {}, not {}", g.email, c.email)),
            (_, Err(e)) => Err(format!("Google sign-in not taken: {e}")),
        }
    } else if at_home(&conn).await {
        Ok("home")
    } else {
        Err(format!("Sign in with Google to reach {name} from outside its network"))
    };
    crate::debuglog::log(format!("gate: {} ({}): {}", hello.name, conn.remote_id().fmt_short(), match &verdict { Ok(how) => format!("in ({how})"), Err(why) => format!("not in: {why}") }));
    let proof = match (&verdict, &st.google) {
        (Ok(_), Some(g)) => google::fresh(g).await.map_err(|e| crate::debuglog::log(format!("gate: no proof: {e}"))).ok(),
        _ => None,
    };
    let answer = Answer { ok: verdict.is_ok(), why: verdict.as_ref().err().cloned(), name: name.to_string(), proof };
    write_line(&mut send, &answer).await?;
    if verdict.is_err() {
        let _ = send.finish();
        tokio::time::sleep(Duration::from_millis(500)).await;
        return Ok(());
    }
    if known {
        State::update(|s| {
            if let Some(d) = s.devices.iter_mut().find(|d| d.id == who) {
                d.seen = crate::mux::now_ms();
            }
        });
    }
    // The session, as `jot bridge` reaches it (started if it is not running).
    let s = tokio::task::spawn_blocking(crate::mux::session_stream).await.map_err(io::Error::other)??;
    s.set_nonblocking(true)?;
    let s = tokio::net::UnixStream::from_std(s)?;
    let (mut sr, mut sw) = s.into_split();
    let up = async {
        let _ = tokio::io::copy(&mut recv, &mut sw).await;
        let _ = tokio::io::AsyncWriteExt::shutdown(&mut sw).await;
    };
    let down = async {
        let _ = tokio::io::copy(&mut sr, &mut send).await;
        let _ = send.finish();
    };
    tokio::join!(up, down);
    conn.close(0u32.into(), b"bye");
    Ok(())
}
