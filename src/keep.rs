//! Workspaces always open: a `[[workspace]]` of config.toml that says its
//! `agents` (Settings › Workspaces writes them). Whenever the last session
//! is brought back, each has its agents (claude, agy, both, or none: a
//! shell) running in its folder. The conversation one was in resumed; with
//! none to resume, the folder's latest; with none at all, a new one. One
//! added to the file while the session runs is opened then (Server::keep).
//!
//! Worked out on the session about to be brought back, before anything is
//! started: a terminal that had the agent keeps it, a shell left in the
//! folder is given it, and with neither it opens beside what the folder has
//! open, or in a workspace of its own.
//!
//! Also what Settings › Workspaces and `jot sessions` list: the agents
//! running on this machine, and which of them come back.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use crate::persist::{self, Session, Spec, WorkspaceSpec};

/// The agents Settings offers; any other command can be written in the config.
pub const PROGRAMS: &[&str] = &["claude", "agy"];

/// A workspace always open, and the agents it has.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Keep {
    pub name: String,
    pub folder: String,
    /// Each as typed at a prompt, with any flags; none, a shell.
    pub agents: Vec<String>,
}

/// Those of the config's workspaces, each folder once.
pub fn of(workspaces: &[WorkspaceSpec]) -> Vec<Keep> {
    let mut out: Vec<Keep> = Vec::new();
    for w in workspaces.iter().filter(|w| w.host.is_none()) {
        let (Some(agents), Some(cwd)) = (&w.agents, &w.cwd) else { continue };
        let k = Keep { name: w.name.clone(), folder: persist::shorten(&clean(&persist::expand(cwd.trim()))), agents: agents.iter().map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect() };
        if !out.iter().any(|o| o.folder == k.folder) {
            out.push(k);
        }
    }
    out
}

impl Keep {
    pub fn new(folder: &str, agent: &str) -> Keep {
        let dir = clean(&persist::expand(folder.trim()));
        Keep { name: folder_name(&dir), folder: persist::shorten(&dir), agents: vec![agent.into()] }
    }

    pub fn dir(&self) -> PathBuf {
        clean(&persist::expand(&self.folder))
    }

    /// Its workspace's name: as written, else its folder's.
    pub fn title(&self) -> String {
        if self.name.trim().is_empty() { folder_name(&self.dir()) } else { self.name.clone() }
    }

    /// What is to run, one at a time: its agents, or "" for a shell.
    pub fn runs(&self) -> Vec<String> {
        if self.agents.is_empty() { vec![String::new()] } else { self.agents.clone() }
    }

    /// The agents to choose from: those jot knows, then any other it has.
    /// Each by name, with its command when it is on.
    pub fn choices(&self) -> Vec<(String, Option<String>)> {
        let on = |name: &str| self.agents.iter().find(|a| name_of(a) == name).cloned();
        let mut out: Vec<(String, Option<String>)> = PROGRAMS.iter().map(|p| (p.to_string(), on(p))).collect();
        for a in &self.agents {
            if !out.iter().any(|(n, _)| n == name_of(a)) {
                out.push((name_of(a).to_string(), Some(a.clone())));
            }
        }
        out
    }
}

/// An agent in the folder's latest conversation, else a new one.
pub fn start(agent: &str) -> String {
    let p = agent.trim();
    match name_of(p) {
        "claude" | "agy" => format!("{p} --continue || {p}"),
        "codex" => format!("{p} resume --last || {p}"),
        _ => p.to_string(),
    }
}

fn folder_name(dir: &Path) -> String {
    dir.file_name().map_or_else(|| "~".into(), |n| n.to_string_lossy().into_owned())
}

/// A folder without a slash at its end.
pub fn clean(p: &Path) -> PathBuf {
    p.components().collect()
}

/// The program a command runs, by name.
pub fn name_of(command: &str) -> &str {
    let word = command.split_whitespace().next().unwrap_or("");
    word.rsplit('/').next().unwrap_or(word)
}

/// A terminal of a session: its key, its folder, whether it is in a
/// workspace's tab (not the quake terminal's, the roamer's or a window's of
/// its own), and there a bare shell.
struct Term {
    key: String,
    dir: PathBuf,
    tab: bool,
    bare: bool,
}

fn terms(spec: &Spec, cwd: Option<&str>, tab: bool, out: &mut Vec<Term>) {
    match spec {
        Spec::Across { v: kids, .. } | Spec::Down { h: kids, .. } => kids.iter().for_each(|k| terms(k, cwd, tab, out)),
        Spec::Pane { cmd, cwd: own, empty: false, host: None, key: Some(key), .. } => {
            let dir = own.as_deref().or(cwd).map(persist::expand).unwrap_or_else(crate::pty::home);
            if !out.iter().any(|t| t.key == *key) {
                out.push(Term { key: key.clone(), dir: clean(&dir), tab, bare: tab && cmd.trim().is_empty() });
            }
        }
        _ => {}
    }
}

/// Every terminal of this machine's in the session, its windows' too.
fn all_terms(s: &Session) -> Vec<Term> {
    let mut out = Vec::new();
    for s in std::iter::once(s).chain(&s.windows) {
        for w in s.workspaces.iter().filter(|w| w.host.is_none()) {
            // What it opens as.
            if let Some(l) = w.saved.as_ref().or(w.layout.as_ref()) {
                // The quake terminal's shell is left a shell.
                terms(l, w.cwd.as_deref(), w.name != "quake" && w.roamer.is_none(), &mut out);
            }
        }
        for p in &s.popouts {
            terms(p, None, false, &mut out);
        }
        if let Some(r) = &s.roamer {
            terms(&r.layout, None, false, &mut out);
        }
    }
    out
}

/// Whether terminal `key` is in a layout.
pub fn has(spec: &Spec, key: &str) -> bool {
    match spec {
        Spec::Across { v: kids, .. } | Spec::Down { h: kids, .. } => kids.iter().any(|k| has(k, key)),
        Spec::Pane { key: Some(k), .. } => k == key,
        _ => false,
    }
}

/// A terminal put at a layout's right.
pub fn beside(spec: &mut Spec, pane: Spec) {
    if let Spec::Across { v, sizes } = spec {
        if sizes.len() == v.len() && !v.is_empty() {
            sizes.push(sizes.iter().sum::<f32>() / v.len() as f32);
        }
        return v.push(pane);
    }
    let old = std::mem::replace(spec, Spec::Command(String::new()));
    *spec = Spec::Across { v: vec![old, pane], sizes: Vec::new() };
}

/// A workspace for it, its one terminal `pane`, named `key` for good.
pub fn workspace(k: &Keep, key: &str, pane: Spec) -> WorkspaceSpec {
    // A name in the session of its own: 53 bits of the key's.
    let id = u64::from_str_radix(key, 16).ok().map(|n| (n >> 11) | 1);
    WorkspaceSpec { name: k.title(), cwd: Some(k.folder.clone()), layout: Some(pane), id, ..Default::default() }
}

/// The session about to be brought back, with each project of `keeps` in it.
/// `new_key` names a terminal for good.
pub fn apply(s: &mut Session, keeps: &[Keep], mut new_key: impl FnMut() -> String) {
    for k in keeps {
        let dir = k.dir();
        if !dir.is_dir() {
            crate::debuglog::log(format!("always open: {} is not there", k.folder));
            continue;
        }
        for agent in k.runs() {
            one(s, k, &dir, &agent, &mut new_key);
        }
    }
}

fn one(s: &mut Session, k: &Keep, dir: &Path, agent: &str, new_key: &mut impl FnMut() -> String) {
    let runs = |s: &Session, key: &str| s.resume.get(key).is_some_and(|c| name_of(c) == name_of(agent));
    // One in a pane split since the workspace was last saved: the workspace
    // opens as it is now, with it.
    let resume = s.resume.clone();
    let windows = s.windows.iter_mut().flat_map(|w| w.workspaces.iter_mut());
    for w in s.workspaces.iter_mut().chain(windows).filter(|w| w.host.is_none()) {
        let (Some(now), Some(saved)) = (&w.layout, &w.saved) else { continue };
        let mut all = Vec::new();
        terms(now, w.cwd.as_deref(), false, &mut all);
        if all.iter().any(|t| t.dir == dir && resume.get(&t.key).is_some_and(|c| name_of(c) == name_of(agent)) && !has(saved, &t.key)) {
            w.saved = None;
        }
    }
    let here: Vec<Term> = all_terms(s).into_iter().filter(|t| t.dir == dir).collect();
    let had: Vec<String> = here.iter().filter(|t| runs(s, &t.key)).map(|t| t.key.clone()).collect();
    if !had.is_empty() {
        // Its own conversation gone, the latest; but with two in the folder
        // that may be the other's, so a new one.
        let or = if had.len() == 1 { start(agent) } else { agent.to_string() };
        for key in had {
            if let Some(c) = s.resume.get_mut(&key).filter(|c| !c.contains(" || ")) {
                *c = format!("{c} || {or}");
            }
        }
        return;
    }
    // Only to be open: it is.
    if agent.is_empty() && here.iter().any(|t| t.tab) {
        return;
    }
    if let Some(t) = here.iter().find(|t| t.bare && !s.resume.contains_key(&t.key)) {
        s.resume.insert(t.key.clone(), start(agent));
        return;
    }
    let key = new_key();
    if !agent.is_empty() {
        s.resume.insert(key.clone(), start(agent));
    }
    let pane = Spec::Pane { cmd: String::new(), cwd: Some(k.folder.clone()), empty: false, id: None, host: None, key: Some(key.clone()) };
    // Beside what the folder has open (its other agent), in every window's
    // copy of that workspace.
    let mut put = false;
    if let Some(t) = here.iter().find(|t| t.tab) {
        let windows = s.windows.iter_mut().flat_map(|w| w.workspaces.iter_mut());
        for w in s.workspaces.iter_mut().chain(windows).filter(|w| w.roamer.is_none()) {
            if [&w.layout, &w.saved].into_iter().flatten().any(|l| has(l, &t.key)) {
                for l in [w.layout.as_mut(), w.saved.as_mut()].into_iter().flatten() {
                    beside(l, pane.clone());
                }
                put = true;
            }
        }
    }
    if put {
        return;
    }
    let w = workspace(k, &key, pane);
    if let Some(first) = s.windows.first_mut() {
        first.workspaces.push(w.clone());
    }
    s.workspaces.push(w);
}

/// The last session as it is to be brought back: with what is always open.
/// With no last session, that and the config's other workspaces.
pub fn with_kept(last: Option<Session>, config: &persist::Config) -> Option<Session> {
    if config.keep_open.is_empty() {
        return last;
    }
    let mut s = last.unwrap_or_else(|| Session { workspaces: config.workspaces.iter().filter(|w| w.agents.is_none()).cloned().collect(), ..Default::default() });
    apply(&mut s, &config.keep_open, crate::mux::server::new_key);
    (!s.workspaces.is_empty()).then_some(s)
}

/// An agent running on this machine.
#[derive(Clone, Debug, PartialEq)]
pub struct Live {
    pub program: String,
    pub dir: PathBuf,
    /// Its conversation's name, where the agent keeps one.
    pub name: String,
    /// In a terminal of jot's: brought back after a restart.
    pub in_jot: bool,
}

/// The agents running: those the session saved to be resumed, and every
/// other, Claude Code by the file it keeps while it runs.
pub fn live() -> Vec<Live> {
    let saved = persist::load_session().unwrap_or_default();
    let mut claudes: BTreeMap<String, (PathBuf, String, bool)> = BTreeMap::new();
    for f in std::fs::read_dir(crate::pty::home().join(".claude/sessions")).into_iter().flatten().flatten() {
        let Some(pid) = f.file_name().to_string_lossy().strip_suffix(".json").and_then(|p| p.parse::<i32>().ok()) else { continue };
        // Its file left by one that was killed.
        let running = std::fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|c| String::from_utf8_lossy(&c).contains("claude"));
        if !running {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(f.path()) else { continue };
        let get = |k: &str| crate::resume::json_string(&text, k);
        if get("kind").is_some_and(|k| k != "interactive") {
            continue;
        }
        let (Some(id), Some(cwd)) = (get("sessionId"), get("cwd")) else { continue };
        // One given no name says its folder and a number.
        let name = get("name").filter(|_| get("nameSource").as_deref() != Some("derived")).unwrap_or_default();
        let env = std::fs::read(format!("/proc/{pid}/environ")).unwrap_or_default();
        let in_jot = env.split(|b| *b == 0).any(|v| v.starts_with(b"JOT_PANE_KEY="));
        claudes.insert(id, (clean(Path::new(&cwd)), name, in_jot));
    }
    let mut out = Vec::new();
    let mut said = HashSet::new();
    for t in all_terms(&saved) {
        let Some(cmd) = saved.resume.get(&t.key) else { continue };
        let cmd = cmd.split(" || ").next().unwrap_or(cmd);
        // Claude's own files say what runs, better than what was saved.
        if name_of(cmd) != "claude" {
            out.push(Live { program: name_of(cmd).into(), dir: t.dir, name: String::new(), in_jot: true });
        } else if let Some((id, (dir, name, _))) = claudes.iter().find(|(id, _)| cmd.contains(id.as_str())) {
            said.insert(id.clone());
            out.push(Live { program: PROGRAMS[0].into(), dir: dir.clone(), name: name.clone(), in_jot: true });
        }
    }
    out.extend(others());
    out.extend(claudes.into_iter().filter(|(id, _)| !said.contains(id)).map(|(_, (dir, name, in_jot))| Live { program: PROGRAMS[0].into(), dir, name, in_jot }));
    out.sort_by(|a, b| (&a.dir, &a.program, &a.name).cmp(&(&b.dir, &b.program, &b.name)));
    out
}

/// The projects always open as config.toml has them now; None when it cannot
/// be read (being edited).
pub fn read() -> Option<Vec<Keep>> {
    let text = std::fs::read_to_string(persist::config_path()).ok()?;
    toml::from_str::<persist::Config>(&text).ok().map(|c| of(&c.workspaces))
}

/// The agents but claude running outside jot, by their processes: they keep
/// no file of those.
fn others() -> Vec<Live> {
    use std::os::unix::fs::MetadataExt;
    let me = unsafe { libc::getuid() };
    let mut out = Vec::new();
    for p in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        if !p.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()) || !p.metadata().is_ok_and(|m| m.uid() == me) {
            continue;
        }
        let argv = std::fs::read(p.path().join("cmdline")).unwrap_or_default();
        let mut words = argv.split(|b| *b == 0).map(|w| String::from_utf8_lossy(w).into_owned()).filter(|w| !w.is_empty());
        let Some(program) = words.next().map(|w| name_of(&w).to_string()).filter(|n| n != PROGRAMS[0] && PROGRAMS.contains(&n.as_str())) else { continue };
        // (A command of it, `agy server`, is no session.)
        if words.next().is_some_and(|w| !w.starts_with('-')) {
            continue;
        }
        let env = std::fs::read(p.path().join("environ")).unwrap_or_default();
        if env.split(|b| *b == 0).any(|v| v.starts_with(b"JOT_PANE_KEY=")) {
            continue;
        }
        if let Ok(dir) = std::fs::read_link(p.path().join("cwd")) {
            out.push(Live { program, dir: clean(&dir), name: String::new(), in_jot: false });
        }
    }
    out
}

/// Whether `agent` runs in a folder: None, or whether it is in jot.
pub fn running(dir: &Path, agent: &str, live: &[Live]) -> Option<bool> {
    live.iter().filter(|l| l.dir == dir && l.program == name_of(agent)).map(|l| l.in_jot).max()
}

/// `jot sessions`.
pub fn command() -> i32 {
    let keeps = persist::load_config().keep_open;
    let live = live();
    let wide = live.iter().map(|l| persist::shorten(&l.dir).chars().count()).chain(keeps.iter().map(|k| k.folder.chars().count())).max().unwrap_or(0);
    let mut out = String::new();
    if !keeps.is_empty() {
        out += "Always open\n";
        for (k, agent) in keeps.iter().flat_map(|k| k.agents.iter().map(move |a| (k, a))) {
            let how = match running(&k.dir(), agent, &live) {
                _ if !k.dir().is_dir() => "folder not found",
                Some(true) => "running",
                Some(false) => "running outside jot",
                None => "not running",
            };
            out += &format!("  {:<wide$}  {:<6}  {how}\n", k.folder, name_of(agent));
        }
        for k in keeps.iter().filter(|k| k.agents.is_empty()) {
            out += &format!("  {:<wide$}  shell\n", k.folder);
        }
        out += "\n";
    }
    out += if live.is_empty() { "No sessions running\n" } else { "Running\n" };
    for l in &live {
        let line = format!("  {:<wide$}  {:<6}  {}{}", persist::shorten(&l.dir), l.program, l.name, if l.in_jot { "" } else { "  (outside jot: not brought back)" });
        out += &format!("{}\n", line.trim_end());
    }
    print!("{out}");
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder that is there, and a session of `text` in it.
    fn session(text: &str) -> (String, Session) {
        let dir = std::env::temp_dir().display().to_string();
        let s = toml::from_str(&text.replace("DIR", &dir)).unwrap();
        (dir, s)
    }

    fn keys() -> impl FnMut() -> String {
        let mut n = 0xabcd_0000_0000_0000u64;
        move || {
            n += 1;
            format!("{n:016x}")
        }
    }

    #[test]
    fn one_that_ran_is_resumed_else_the_latest_else_new() {
        let (dir, mut s) = session("[resume]\naaaaaaaaaaaaaaaa = \"claude --model opus --resume x\"\n[[workspace]]\nname = \"p\"\nlayout = { key = \"aaaaaaaaaaaaaaaa\", cwd = \"DIR\" }\n");
        apply(&mut s, &[Keep::new(&dir, "claude")], keys());
        assert_eq!(s.workspaces.len(), 1, "no second one beside it");
        assert_eq!(s.resume["aaaaaaaaaaaaaaaa"], "claude --model opus --resume x || claude --continue || claude");
        // Again (a window, after the session): as it was.
        apply(&mut s, &[Keep::new(&dir, "claude")], keys());
        assert_eq!(s.resume["aaaaaaaaaaaaaaaa"].matches("||").count(), 2);
    }

    #[test]
    fn two_in_a_folder_do_not_take_each_others_conversation() {
        let (dir, mut s) = session("[resume]\naaaaaaaaaaaaaaaa = \"claude --resume x\"\nbbbbbbbbbbbbbbbb = \"claude --resume y\"\n[[workspace]]\nname = \"p\"\ncwd = \"DIR\"\nlayout = { v = [{ key = \"aaaaaaaaaaaaaaaa\" }, { key = \"bbbbbbbbbbbbbbbb\" }] }\n");
        apply(&mut s, &[Keep::new(&dir, "claude")], keys());
        assert_eq!(s.resume["aaaaaaaaaaaaaaaa"], "claude --resume x || claude");
        assert_eq!(s.resume["bbbbbbbbbbbbbbbb"], "claude --resume y || claude");
    }

    #[test]
    fn a_shell_left_there_is_given_it_but_not_the_quakes() {
        let (dir, mut s) = session("[[workspace]]\nname = \"quake\"\nlayout = { key = \"aaaaaaaaaaaaaaaa\", cwd = \"DIR\" }\n[[workspace]]\nname = \"p\"\nlayout = { key = \"bbbbbbbbbbbbbbbb\", cwd = \"DIR/\" }\n");
        apply(&mut s, &[Keep::new(&dir, "agy")], keys());
        assert_eq!(s.workspaces.len(), 2);
        assert_eq!(s.resume.len(), 1);
        assert_eq!(s.resume["bbbbbbbbbbbbbbbb"], "agy --continue || agy");
    }

    #[test]
    fn a_project_has_claude_and_agy_side_by_side() {
        let (dir, mut s) = session("");
        let k = Keep { agents: vec!["claude".into(), "agy --model x".into()], ..Keep::new(&dir, "") };
        apply(&mut s, std::slice::from_ref(&k), keys());
        assert_eq!(s.workspaces.len(), 1);
        assert!(matches!(s.workspaces[0].layout, Some(Spec::Across { ref v, .. }) if v.len() == 2));
        let mut ran: Vec<_> = s.resume.values().cloned().collect();
        ran.sort();
        assert_eq!(ran, ["agy --model x --continue || agy --model x", "claude --continue || claude"]);
        // Back with both: nothing more is opened.
        let before = toml::to_string(&s.workspaces[0]).unwrap();
        apply(&mut s, &[k], keys());
        assert_eq!((s.workspaces.len(), toml::to_string(&s.workspaces[0]).unwrap()), (1, before));
    }

    #[test]
    fn one_with_no_agents_is_a_shell_once() {
        let (dir, mut s) = session("");
        let k = [Keep { agents: vec![], ..Keep::new(&dir, "") }];
        apply(&mut s, &k, keys());
        apply(&mut s, &k, keys());
        assert_eq!((s.workspaces.len(), s.resume.len()), (1, 0));
    }

    #[test]
    fn one_in_a_pane_not_saved_yet_is_kept_not_started_again() {
        let (dir, mut s) = session("[resume]\nbbbbbbbbbbbbbbbb = \"claude --resume y\"\n[[workspace]]\nname = \"p\"\ncwd = \"DIR\"\nlayout = { v = [{ key = \"aaaaaaaaaaaaaaaa\" }, { key = \"bbbbbbbbbbbbbbbb\" }] }\nsaved = { key = \"aaaaaaaaaaaaaaaa\" }\n");
        apply(&mut s, &[Keep::new(&dir, "claude")], keys());
        assert!(s.workspaces[0].saved.is_none());
        assert_eq!(s.resume.len(), 1);
    }

    #[test]
    fn one_never_open_has_a_workspace_of_its_own_in_the_first_window_too() {
        let (dir, mut s) = session("[resume]\naaaaaaaaaaaaaaaa = \"agy --conversation x\"\n[[workspace]]\nname = \"p\"\nlayout = { key = \"aaaaaaaaaaaaaaaa\", cwd = \"DIR\" }\n[[windows]]\n[[windows.workspace]]\nname = \"p\"\nlayout = { key = \"aaaaaaaaaaaaaaaa\", cwd = \"DIR\" }\n".replace("DIR", "/").as_str());
        apply(&mut s, &[Keep::new(&dir, "claude"), Keep::new("/not/there", "claude")], keys());
        assert_eq!((s.workspaces.len(), s.windows[0].workspaces.len()), (2, 2));
        assert_eq!(s.workspaces[1].id, s.windows[0].workspaces[1].id);
        assert_eq!(s.resume["aaaaaaaaaaaaaaaa"], "agy --conversation x");
        assert!(s.resume.values().any(|c| c == "claude --continue || claude"));
        // Its id is one toml can write.
        assert!(toml::to_string(&s).is_ok());
    }
}
