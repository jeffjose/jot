//! How jot in the browser stands, as the one giving it says (webhost.rs)
//! and Settings › Machines shows: a line in a file beside the session's
//! socket, so that any window can tell, in a browser or not.

use std::path::PathBuf;

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    /// On its way, at a port.
    Starting(u16),
    On(u16),
    /// The port is another program's: its name, when it can be told.
    Taken(u16, String),
}

fn path() -> PathBuf {
    crate::mux::dir().join("web")
}

impl State {
    fn line(&self) -> String {
        match self {
            State::Starting(p) => format!("starting {p}"),
            State::On(p) => format!("on {p}"),
            State::Taken(p, who) => format!("taken {p} {who}"),
        }
    }

    fn parse(s: &str) -> Option<State> {
        let mut w = s.trim().splitn(3, ' ');
        let (what, port) = (w.next()?, w.next()?.parse().ok()?);
        match what {
            "starting" => Some(State::Starting(port)),
            "on" => Some(State::On(port)),
            "taken" => Some(State::Taken(port, w.next().unwrap_or("").to_string())),
            _ => None,
        }
    }
}

/// None: off, or a session from before it said.
pub fn read() -> Option<State> {
    State::parse(&std::fs::read_to_string(path()).ok()?)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn say(s: Option<&State>) {
    let _ = match s {
        Some(s) => std::fs::write(path(), s.line()),
        None => std::fs::remove_file(path()),
    };
}

/// A port as typed: one a program not root's may have.
pub fn port(typed: &str) -> Option<u16> {
    typed.trim().parse().ok().filter(|p| *p >= 1024)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_said_is_read_back() {
        for s in [State::Starting(5680), State::On(5680), State::Taken(5680, "python3 -m http".into()), State::Taken(5680, String::new())] {
            assert_eq!(State::parse(&s.line()), Some(s));
        }
        assert_eq!(State::parse(""), None);
        assert_eq!(State::parse("on many"), None);
    }

    #[test]
    fn a_port_is_one_jot_can_have() {
        assert_eq!(port(" 5680 "), Some(5680));
        for bad in ["", "80", "1023", "65536", "-1", "56.80", "five"] {
            assert_eq!(port(bad), None, "{bad}");
        }
    }
}
