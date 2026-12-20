//! What ran in a pane, brought back after a restart: an agent's session
//! resumed (claude, agy, codex), not only a shell in its folder.
//!
//! The session asks, as it saves, what each pane's foreground program can
//! be resumed with, and keeps it by the pane's name for good (its key, the
//! same after a restart). Restore starts each pane with it, then the shell
//! (`command; exec $SHELL`), so the pane is a shell again when it ends.
//!
//! Two ways to know, the first that has an answer:
//! - Told: the program itself (a hook of it) runs `jot resume-as COMMAND`
//!   in the pane, written to state/jot/resume/<key> with the processes it
//!   ran under; it holds while one of those is the pane's program.
//! - A recipe, `[[resume]]` in the config (claude, agy and codex built in):
//!   the program by name; which session it is in, from a file it keeps by
//!   its pid (claude's ~/.claude/sessions/<pid>.json), or from the file of
//!   it it holds open; the command, with the flags it was started with
//!   less those that pick a session. With no session found, its fallback
//!   (agy --continue: the latest in the folder), if it has one.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How to resume one program.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub struct Rule {
    /// The program, by the name it runs as (claude, agy).
    pub program: String,
    /// A file it keeps by its pid, with `{pid}` for it: its session id is
    /// `key` in it (JSON).
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
    /// Files of its sessions, `*` for any part of the name: the one it has
    /// open is the session, its id the last UUID in the name (else the name
    /// without its extension).
    #[serde(default)]
    pub open: Option<String>,
    /// The command, with `{id}` for the session and `{args}` for the flags
    /// it was started with.
    pub command: String,
    /// With no session found: this, if any (`{args}` as well).
    #[serde(default)]
    pub fallback: Option<String>,
    /// Flags left out of `{args}`: switches, and those with a value.
    #[serde(default)]
    pub drop: Vec<String>,
    #[serde(default)]
    pub drop_value: Vec<String>,
}

/// The recipes jot knows, under the config's own (a config one for the
/// same program wins).
pub fn built_in() -> Vec<Rule> {
    let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    vec![
        Rule {
            program: "claude".into(),
            file: Some("~/.claude/sessions/{pid}.json".into()),
            key: Some("sessionId".into()),
            command: "claude {args} --resume {id}".into(),
            drop: s(&["-c", "--continue", "--fork-session"]),
            drop_value: s(&["-r", "--resume", "--session-id", "-n", "--name", "--from-pr"]),
            ..Default::default()
        },
        Rule {
            program: "agy".into(),
            // agy keeps no conversation file open: it holds a presence lock
            // named by the conversation (checked against a running agy,
            // 2026-12-16: presence/<id>.lock, conversations/<id>.db).
            open: Some("~/.gemini/antigravity-cli/presence/*.lock".into()),
            command: "agy {args} --conversation {id}".into(),
            fallback: Some("agy {args} --continue".into()),
            drop: s(&["-c", "--continue", "--new-project"]),
            drop_value: s(&["-r", "--resume", "--conversation", "-p", "--print", "--prompt", "-i", "--prompt-interactive"]),
            ..Default::default()
        },
        Rule { program: "codex".into(), open: Some("~/.codex/sessions/*.jsonl".into()), command: "codex resume {id}".into(), ..Default::default() },
    ]
}

/// The config's recipes, then the built-in ones for other programs.
pub fn rules(config: &[Rule]) -> Vec<Rule> {
    let mut all = config.to_vec();
    all.extend(built_in().into_iter().filter(|b| !config.iter().any(|c| c.program == b.program)));
    all
}

/// Where `jot resume-as` writes, one file a pane, by its key.
pub fn told_dir() -> PathBuf {
    crate::persist::state_dir().join("resume")
}

/// What the pane whose shell is `shell` (its key `key`, its foreground
/// group `pgrp`) can be resumed with, if anything.
pub fn of_pane(shell: i32, pgrp: i32, key: &str, rules: &[Rule]) -> Option<String> {
    let fg = foreground(shell, pgrp)?;
    // Its program, and the processes that program started (npx's node,
    // a wrapper's child).
    let mut procs = vec![fg];
    procs.extend(children(fg));
    if let Some(told) = told(key, &procs) {
        return Some(told);
    }
    for pid in procs {
        let argv = argv(pid);
        for rule in rules {
            if let Some(c) = by_rule(rule, pid, &argv) {
                return Some(c);
            }
        }
    }
    None
}

/// The process in front: the foreground group's, else (a command run by
/// `shell -c`, which has no job control) the shell's first child.
fn foreground(shell: i32, pgrp: i32) -> Option<i32> {
    if pgrp > 0 && pgrp != shell {
        return Some(pgrp);
    }
    children(shell).into_iter().next()
}

fn children(pid: i32) -> Vec<i32> {
    std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")).unwrap_or_default().split_whitespace().filter_map(|p| p.parse().ok()).collect()
}

fn argv(pid: i32) -> Vec<String> {
    std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default().split(|b| *b == 0).filter(|a| !a.is_empty()).map(|a| String::from_utf8_lossy(a).into_owned()).collect()
}

/// What `jot resume-as` told for this pane, while one of the processes it
/// was told under is among `procs`.
fn told(key: &str, procs: &[i32]) -> Option<String> {
    let text = std::fs::read_to_string(told_dir().join(key)).ok()?;
    let mut lines = text.lines();
    let command = lines.next()?.trim().to_string();
    let under: Vec<i32> = lines.next().unwrap_or("").split_whitespace().filter_map(|p| p.parse().ok()).collect();
    (!command.is_empty() && procs.iter().any(|p| under.contains(p))).then_some(command)
}

/// `jot resume-as`: written for the pane it runs in (JOT_PANE_KEY), with
/// the processes it runs under, from its parent up; `None` clears it.
pub fn tell(command: Option<&str>) -> Result<(), String> {
    let key = std::env::var("JOT_PANE_KEY").ok().filter(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_hexdigit())).ok_or("not in a jot pane (no JOT_PANE_KEY)")?;
    let path = told_dir().join(&key);
    let Some(command) = command else {
        let _ = std::fs::remove_file(&path);
        return Ok(());
    };
    let mut under = Vec::new();
    let mut pid = std::os::unix::process::parent_id() as i32;
    while pid > 1 && under.len() < 64 {
        under.push(pid);
        pid = parent(pid).unwrap_or(0);
    }
    std::fs::create_dir_all(told_dir()).map_err(|e| e.to_string())?;
    let line = command.replace('\n', " ");
    std::fs::write(&path, format!("{line}\n{}\n", under.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(" "))).map_err(|e| e.to_string())
}

fn parent(pid: i32) -> Option<i32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()
}

/// The command `rule` gives for process `pid` running `argv`, if it is
/// that program.
fn by_rule(rule: &Rule, pid: i32, argv: &[String]) -> Option<String> {
    // The program as run, or as an interpreter's script (node codex.js).
    let at = argv.iter().take(2).position(|a| program_name(a) == rule.program)?;
    let args = keep_args(&argv[at + 1..], rule);
    let id = rule
        .file
        .as_ref()
        .and_then(|f| {
            let path = expand(&f.replace("{pid}", &pid.to_string()));
            json_string(&std::fs::read_to_string(path).ok()?, rule.key.as_deref()?)
        })
        .or_else(|| rule.open.as_ref().and_then(|g| held_open(pid, g)));
    let template = match &id {
        Some(_) => &rule.command,
        None => rule.fallback.as_ref()?,
    };
    Some(fill(template, &args, id.as_deref().unwrap_or("")))
}

/// The string `key` has in a JSON object (a top-level one, as session
/// files keep it), without a JSON parser.
pub fn json_string(text: &str, key: &str) -> Option<String> {
    let re = regex::Regex::new(&format!(r#""{}"\s*:\s*"([^"\\]*)""#, regex::escape(key))).ok()?;
    re.captures(text).map(|c| c[1].to_string()).filter(|s| !s.is_empty())
}

/// A program's name as it runs: the last part of its path, a script's
/// extension off (codex.js).
fn program_name(arg: &str) -> &str {
    let name = arg.rsplit('/').next().unwrap_or(arg);
    name.strip_suffix(".js").or_else(|| name.strip_suffix(".mjs")).unwrap_or(name)
}

/// The flags it was started with, less those that pick or name a session,
/// each switch once (an alias that adds one adds it again at each resume).
pub fn keep_args(args: &[String], rule: &Rule) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let flag = a.split('=').next().unwrap_or(a);
        if rule.drop_value.iter().any(|d| d == flag) {
            // Its value: after `=`, or the next word unless that is a flag.
            i += if a.contains('=') || args.get(i + 1).is_none_or(|n| n.starts_with('-')) { 1 } else { 2 };
            continue;
        }
        if rule.drop.iter().any(|d| d == a) {
            i += 1;
            continue;
        }
        let switch = a.starts_with('-') && !a.contains('=') && args.get(i + 1).is_none_or(|n| n.starts_with('-'));
        if !(switch && out.contains(a)) {
            out.push(a.clone());
        }
        i += 1;
    }
    out
}

/// A template filled in: `{args}` quoted for a shell, `{id}`.
fn fill(template: &str, args: &[String], id: &str) -> String {
    let quoted: Vec<String> = args.iter().map(|a| quote(a)).collect();
    let line = template.replace("{args}", &quoted.join(" ")).replace("{id}", &quote(id));
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A word as any shell (sh, bash, zsh, tcsh, fish) reads it back.
pub fn quote(a: &str) -> String {
    if !a.is_empty() && a.bytes().all(|b| b.is_ascii_alphanumeric() || b"_./=:,@+%-".contains(&b)) {
        return a.to_string();
    }
    format!("'{}'", a.replace('\'', "'\\''"))
}

fn expand(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => crate::pty::home().join(rest),
        None => PathBuf::from(path),
    }
}

/// The session file `pid` holds open among `pattern`'s (`*` for any part
/// of a name, or of the folders under it): its id.
fn held_open(pid: i32, pattern: &str) -> Option<String> {
    let pattern = expand(pattern).display().to_string();
    let (head, tail) = match pattern.split_once('*') {
        Some((h, _)) => (h.to_string(), pattern.rsplit_once('*').map(|(_, t)| t.to_string()).unwrap_or_default()),
        None => (pattern.clone(), String::new()),
    };
    let fds = std::fs::read_dir(format!("/proc/{pid}/fd")).ok()?;
    let mut found = None;
    for fd in fds.flatten() {
        let Ok(target) = std::fs::read_link(fd.path()) else { continue };
        let t = target.display().to_string();
        if t.starts_with(&head) && t.ends_with(&tail) && target.is_file() {
            found = Some(target);
        }
    }
    found.and_then(|p| id_of(&p))
}

/// A session file's id: the last UUID in its name, else its name less
/// the extension.
pub fn id_of(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    let uuid = regex::Regex::new(r"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}").ok()?;
    if let Some(m) = uuid.find_iter(&name).last() {
        return Some(m.as_str().to_string());
    }
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    (!stem.is_empty()).then_some(stem)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn claude_s_flags_are_kept_less_those_that_pick_a_session() {
        let claude = built_in().into_iter().find(|r| r.program == "claude").unwrap();
        let args = words("--dangerously-skip-permissions --model opus --resume 1b59 --dangerously-skip-permissions -n mine");
        assert_eq!(keep_args(&args, &claude), words("--dangerously-skip-permissions --model opus"));
        assert_eq!(fill(&claude.command, &keep_args(&args, &claude), "1b59-x"), "claude --dangerously-skip-permissions --model opus --resume 1b59-x");
    }

    #[test]
    fn a_session_file_s_id_is_the_uuid_in_its_name() {
        let p = Path::new("/h/.codex/sessions/2026/08/16/rollout-2026-08-16T12-01-35-01a00bf3-6294-7842-9a41-4e310c6560fb.jsonl");
        assert_eq!(id_of(p).as_deref(), Some("01a00bf3-6294-7842-9a41-4e310c6560fb"));
        assert_eq!(id_of(Path::new("/h/conversations/abc123.pb")).as_deref(), Some("abc123"));
    }

    #[test]
    fn a_config_recipe_takes_the_place_of_the_built_in_one() {
        let mine = Rule { program: "claude".into(), command: "claude --continue".into(), ..Default::default() };
        let all = rules(std::slice::from_ref(&mine));
        assert_eq!(all.iter().filter(|r| r.program == "claude").count(), 1);
        assert_eq!(all[0], mine);
        assert!(all.iter().any(|r| r.program == "agy"));
    }

    #[test]
    fn claude_s_session_id_is_read_from_its_file() {
        let text = r#"{"pid":4600,"sessionId":"1b5989d5-52ee-49aa-9b8c-383702340f7b","cwd":"/x","kind":"interactive"}"#;
        assert_eq!(json_string(text, "sessionId").as_deref(), Some("1b5989d5-52ee-49aa-9b8c-383702340f7b"));
        assert_eq!(json_string(text, "nope"), None);
    }

    #[test]
    fn odd_words_are_quoted_for_the_shell() {
        assert_eq!(quote("--model"), "--model");
        assert_eq!(quote("it's here"), "'it'\\''s here'");
    }

    #[test]
    fn a_held_lock_named_by_its_conversation_gives_its_id() {
        // As agy holds presence/<conversation>.lock (it keeps no
        // conversation file open).
        let dir = std::env::temp_dir().join(format!("jot-presence-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let lock = dir.join("62900d06-6b17-43fa-b331-01d2015fa613.lock");
        let _held = std::fs::File::create(&lock).unwrap();
        let got = held_open(std::process::id() as i32, &format!("{}/*.lock", dir.display()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(got.as_deref(), Some("62900d06-6b17-43fa-b331-01d2015fa613"));
    }
}
