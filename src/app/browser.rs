//! Settings › Machines, Browser access: jot in the browser on or off, its port, and how it
//! stands (webstate.rs), its page opened from there.

use super::settings::{Hit, MACHINES};
use super::*;
use crate::webstate::{self, State};

impl App {
    pub(super) fn web_hit(&mut self, hit: Hit) {
        let port = self.config.web_port;
        let Some(s) = &mut self.settings else { return };
        let url = match &s.web_state {
            Some(State::On(p)) => format!("http://localhost:{p}"),
            _ => String::new(),
        };
        match hit {
            Hit::WebPort if s.web_port.is_none() => {
                let mut f = crate::field::TextField::new(&port.to_string());
                f.anchor = Some(0);
                s.web_port = Some(f);
            }
            Hit::WebCopy if !url.is_empty() => {
                s.copied = Some(hit);
                self.clip_set(url, false);
            }
            #[cfg(target_arch = "wasm32")]
            Hit::WebOpen if !url.is_empty() => std::link::page("{\"tab\":\"/\"}"),
            #[cfg(not(target_arch = "wasm32"))]
            Hit::WebOpen if !url.is_empty() => open_detached(std::path::Path::new("xdg-open"), &[url.as_ref()]),
            _ => {}
        }
    }

    /// The port typed, taken (Enter, a click elsewhere) or let go of; one
    /// jot cannot have is not taken.
    pub(super) fn web_port_typed(&mut self, keep: bool) {
        let Some(f) = self.settings.as_mut().and_then(|s| s.web_port.take()) else { return };
        if let Some(p) = webstate::port(&f.string()).filter(|p| keep && *p != self.config.web_port) {
            self.config.web_port = p;
            persist::set_config_value("web-port", &p.to_string());
            self.web_moved();
        }
        self.full = true;
        self.redraw();
    }

    /// Its keys, while the port is being typed.
    pub(super) fn web_key(&mut self, code: KeyCode, text: Option<&str>) -> bool {
        let Some(typed) = self.settings.as_ref().and_then(|s| s.web_port.as_ref()).map(|f| f.string()) else { return false };
        match code {
            KeyCode::Enter | KeyCode::NumpadEnter if webstate::port(&typed).is_none() => {}
            KeyCode::Enter | KeyCode::NumpadEnter => self.web_port_typed(true),
            KeyCode::Escape => self.web_port_typed(false),
            _ => {
                let pasted = if self.mods.control_key() && code == KeyCode::KeyV { self.clip_get(false) } else { None };
                let mods = self.mods;
                if let Some(f) = self.settings.as_mut().and_then(|s| s.web_port.as_mut()) {
                    f.key(code, mods, text, &mut || pasted.clone(), &mut |_| {});
                }
            }
        }
        self.full = true;
        self.redraw();
        true
    }

    /// Turned on or off, or to another port. In the browser the page goes
    /// with it: to the new port, or it says that it is off.
    pub(super) fn web_moved(&mut self) {
        if let Some(s) = &mut self.settings {
            s.copied = None;
        }
        #[cfg(target_arch = "wasm32")]
        std::link::page(&format!("{{\"moved\":{}}}", if self.config.web { self.config.web_port } else { 0 }));
    }

    /// While its page of Settings is open: drawn again when how it stands
    /// changes. When to look next.
    pub(super) fn web_tick(&mut self) -> Option<Duration> {
        let s = self.settings.as_ref().filter(|s| s.section == MACHINES)?;
        if webstate::read() != s.web_state {
            self.full = true;
            self.redraw();
        }
        Some(Duration::from_millis(300))
    }
}

impl App {
    /// The text's size in a browser's tabs, kept.
    pub(super) fn web_text_size(&mut self, size: f32) {
        self.config.web_font_size = Some(size);
        persist::set_config_value("web-font-size", &format!("{size}"));
    }
}
