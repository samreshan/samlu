//! Finds the AI sessions already running on this computer, including those
//! that never sent Samlu a hook: started before Samlu, or by an agent whose
//! integration is switched off.
//!
//! Everything here only reads, and only session bookkeeping: names, folders,
//! times and states. Conversations are never read, except that a Codex
//! rollout's tail is searched for its turn markers. The files are private to
//! each agent and undocumented, so every reader treats a missing or changed
//! format as "nothing found" rather than an error, and Samlu's own hooks keep
//! working without any of it.
//!
//! What this cannot see: chats inside desktop chat apps, anything in a
//! browser, and what a terminal agent other than Claude Code or Codex is
//! doing (those are listed as open, with no state).

use super::origin::SessionOrigin;
use super::sessions::{SessionInfo, SessionState};
use super::{agent_label, project_label};
use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// A session only hooks know about is kept this long while its agent's own
/// list is readable, in case that list is a moment behind.
const HOOK_GRACE: Duration = Duration::seconds(30);
/// A process that started this long before its session file says it did is
/// some other process that was given the same id.
const START_SLACK: Duration = Duration::minutes(5);

/// What one look around found.
#[derive(Debug, Clone, Default)]
pub struct Found {
    pub sessions: Vec<SessionInfo>,
    /// Agents whose own list of sessions could be read, so a session missing
    /// from it has ended.
    pub authoritative: Vec<&'static str>,
}

/// One running process, from a single `ps` snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct Process {
    pub pid: i32,
    pub parent: i32,
    /// Runs in a terminal.
    pub terminal: bool,
    pub started: Option<DateTime<Utc>>,
    pub command: String,
}

pub type Processes = HashMap<i32, Process>;

// ----------------------------------------------------------- merging with hooks

/// Joins what was found with what the hooks reported. The agent's own record
/// decides which sessions exist and whether they work; a hook decides when
/// one is waiting for an answer, because no agent writes that down reliably.
pub fn merge(found: &Found, hooked: Vec<SessionInfo>, now: DateTime<Utc>) -> Vec<SessionInfo> {
    let mut merged = found.sessions.clone();
    for hook in hooked {
        let same = merged
            .iter_mut()
            .find(|s| s.agent == hook.agent && s.session_id == hook.session_id);
        match same {
            Some(session) => {
                let mut origin = session.origin.clone();
                origin.merge(&hook.origin);
                session.origin = origin;
                if hook.state == SessionState::Waiting {
                    session.state = SessionState::Waiting;
                }
                session.last_event_at = session.last_event_at.max(hook.last_event_at);
            }
            None => {
                let ended = found.authoritative.contains(&hook.agent.as_str())
                    && hook.state != SessionState::Waiting
                    && now - hook.last_event_at > HOOK_GRACE;
                if !ended {
                    merged.push(hook);
                }
            }
        }
    }
    sort(&mut merged);
    merged
}

fn rank(state: SessionState) -> u8 {
    match state {
        SessionState::Waiting => 0,
        SessionState::Working => 1,
        SessionState::Idle => 2,
    }
}

/// Waiting first, then working, then idle; the most recent first in each.
fn sort(sessions: &mut [SessionInfo]) {
    sessions.sort_by(|a, b| {
        rank(a.state)
            .cmp(&rank(b.state))
            .then(b.last_event_at.cmp(&a.last_event_at))
            .then(a.session_id.cmp(&b.session_id))
    });
}

// ----------------------------------------------------------------- Claude Code

/// The parts of `~/.claude/sessions/<pid>.json` Samlu uses.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeSession {
    pid: i32,
    session_id: String,
    #[serde(default)]
    cwd: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    entrypoint: Option<String>,
    #[serde(default)]
    host_session_id: Option<String>,
    #[serde(default)]
    started_at: Option<i64>,
    #[serde(default)]
    updated_at: Option<i64>,
    #[serde(default)]
    status_updated_at: Option<i64>,
}

fn millis(value: Option<i64>) -> Option<DateTime<Utc>> {
    value.and_then(DateTime::from_timestamp_millis)
}

fn claude_state(status: Option<&str>) -> SessionState {
    let status = status.unwrap_or_default().to_ascii_lowercase();
    if status == "busy" || status == "working" || status == "running" {
        SessionState::Working
    } else if ["wait", "input", "permission", "blocked"]
        .iter()
        .any(|word| status.contains(word))
    {
        SessionState::Waiting
    } else {
        SessionState::Idle
    }
}

fn claude_session(json: &str, processes: &Processes) -> Option<SessionInfo> {
    let file: ClaudeSession = serde_json::from_str(json).ok()?;
    // Samlu asking for the usage limits is not somebody's session.
    if Path::new(&file.cwd).ends_with(super::limits::CLAUDE_FOLDER) {
        return None;
    }
    let process = processes.get(&file.pid)?;
    if !process.command.to_ascii_lowercase().contains("claude") {
        return None;
    }
    let started_at = millis(file.started_at);
    if let (Some(session), Some(process)) = (started_at, process.started) {
        // Reopening keeps a session's file, so only a process that is much
        // younger than the file's last word is somebody else.
        let last = millis(file.updated_at).unwrap_or(session);
        if process > last + START_SLACK {
            return None;
        }
    }
    let started_at = started_at.or(process.started).unwrap_or_else(Utc::now);
    let origin = SessionOrigin {
        entrypoint: file.entrypoint,
        host_session: file.host_session_id,
        bundle_id: terminal_app(process, processes),
        ..Default::default()
    };
    Some(SessionInfo {
        agent: "claude-code".to_string(),
        agent_label: agent_label("claude-code"),
        session_id: file.session_id,
        project_label: project_label(&file.cwd),
        project_path: file.cwd,
        name: tidy_name(file.name),
        state: claude_state(file.status.as_deref()),
        origin,
        started_at,
        last_event_at: millis(file.status_updated_at)
            .or(millis(file.updated_at))
            .unwrap_or(started_at),
    })
}

/// Only `<pid>.json` is opened: the other files in that folder are keys.
fn is_session_file(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "json")
        && path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| !stem.is_empty() && stem.bytes().all(|b| b.is_ascii_digit()))
}

fn claude_sessions(folder: &Path, processes: &Processes) -> Option<Vec<SessionInfo>> {
    let entries = std::fs::read_dir(folder).ok()?;
    Some(
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| is_session_file(path))
            .filter_map(|path| std::fs::read_to_string(path).ok())
            .filter_map(|json| claude_session(&json, processes))
            .collect(),
    )
}

// ----------------------------------------------------------------------- Codex

/// How much of the end of a rollout is searched for its last turn marker.
const ROLLOUT_TAIL: u64 = 512 * 1024;
const ROLLOUT_TAIL_MAX: u64 = 8 * 1024 * 1024;

/// The state left by the last turn marker in a piece of a Codex rollout, or
/// `None` when the piece holds none.
fn codex_state(tail: &str) -> Option<SessionState> {
    #[derive(Deserialize)]
    struct Line {
        #[serde(rename = "type")]
        kind: String,
        payload: Payload,
    }
    #[derive(Deserialize)]
    struct Payload {
        #[serde(rename = "type")]
        kind: String,
    }
    tail.lines().rev().find_map(|line| {
        // Lines hold whole messages; parse only the few that can matter.
        if !line.contains("\"event_msg\"") {
            return None;
        }
        let line: Line = serde_json::from_str(line).ok()?;
        if line.kind != "event_msg" {
            return None;
        }
        match line.payload.kind.as_str() {
            "task_started" | "turn_started" => Some(SessionState::Working),
            "task_complete" | "turn_complete" | "turn_aborted" => Some(SessionState::Idle),
            _ => None,
        }
    })
}

fn read_tail(path: &Path, length: u64) -> Option<(String, bool)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(size.saturating_sub(length)))
        .ok()?;
    let mut bytes = Vec::new();
    file.take(length).read_to_end(&mut bytes).ok()?;
    Some((String::from_utf8_lossy(&bytes).into_owned(), size <= length))
}

fn rollout_state(path: &Path) -> SessionState {
    let mut length = ROLLOUT_TAIL;
    while let Some((tail, whole)) = read_tail(path, length) {
        if let Some(state) = codex_state(&tail) {
            return state;
        }
        if whole || length >= ROLLOUT_TAIL_MAX {
            // A turn longer than that with no end in sight is still running.
            return if whole {
                SessionState::Idle
            } else {
                SessionState::Working
            };
        }
        length *= 4;
    }
    SessionState::Idle
}

/// Remembers a rollout's state until the file changes, so an idle thread
/// costs one `stat`.
#[derive(Default)]
struct RolloutCache(HashMap<PathBuf, (u64, Option<std::time::SystemTime>, SessionState)>);

impl RolloutCache {
    fn state(&mut self, path: &Path) -> SessionState {
        let Ok(meta) = std::fs::metadata(path) else {
            return SessionState::Idle;
        };
        let stamp = (meta.len(), meta.modified().ok());
        if let Some((size, modified, state)) = self.0.get(path) {
            if (*size, *modified) == stamp {
                return *state;
            }
        }
        let state = rollout_state(path);
        self.0.insert(path.to_path_buf(), (stamp.0, stamp.1, state));
        state
    }
}

/// Whether another process holds `path` locked. Only asks: taking the lock,
/// even for a moment, could make Codex think the thread is open elsewhere.
#[cfg(unix)]
fn is_locked(path: &Path) -> bool {
    use std::os::fd::AsRawFd;
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let mut query: libc::flock = unsafe { std::mem::zeroed() };
    query.l_type = libc::F_WRLCK as _;
    query.l_whence = libc::SEEK_SET as _;
    let asked = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLK, &mut query) };
    asked == 0 && i32::from(query.l_type) != i32::from(libc::F_UNLCK)
}

#[cfg(not(unix))]
fn is_locked(_path: &Path) -> bool {
    false
}

/// Ids of the threads some Codex process has open.
fn open_threads(locks: &Path) -> Option<Vec<String>> {
    let entries = std::fs::read_dir(locks).ok()?;
    Some(
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "lock"))
            .filter(|path| is_locked(path))
            .filter_map(|path| Some(path.file_stem()?.to_str()?.to_string()))
            .filter(|id| !id.starts_with('.'))
            .collect(),
    )
}

/// `state_<n>.sqlite` with the highest number: Codex adds one per format.
fn codex_database(home: &Path) -> Option<PathBuf> {
    std::fs::read_dir(home)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_string();
            let version: u32 = name
                .strip_prefix("state_")?
                .strip_suffix(".sqlite")?
                .parse()
                .ok()?;
            Some((version, entry.path()))
        })
        .max_by_key(|(version, _)| *version)
        .map(|(_, path)| path)
}

fn codex_threads(
    database: &Path,
    ids: &[String],
    cache: &mut RolloutCache,
) -> rusqlite::Result<Vec<SessionInfo>> {
    use rusqlite::{Connection, OpenFlags, OptionalExtension};
    let db = Connection::open_with_flags(
        database,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.busy_timeout(std::time::Duration::from_millis(150))?;
    let mut query = db.prepare(
        "SELECT rollout_path, cwd, title, name, originator, thread_source, source, \
                created_at, updated_at \
         FROM threads WHERE id = ?1 AND archived = 0",
    )?;
    let mut sessions = Vec::new();
    for id in ids {
        let row = query
            .query_row([id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, i64>(7)?,
                    row.get::<_, i64>(8)?,
                ))
            })
            .optional()?;
        let Some((rollout, cwd, title, name, originator, thread_source, source, created, updated)) =
            row
        else {
            continue;
        };
        // A helper Codex started for one of its own threads is not a session
        // the user opened.
        let helper = thread_source.as_deref() == Some("subagent")
            || source.as_deref().is_some_and(|s| s.contains("subagent"));
        if helper {
            continue;
        }
        let updated = DateTime::from_timestamp(updated, 0).unwrap_or_else(Utc::now);
        sessions.push(SessionInfo {
            agent: "codex".to_string(),
            agent_label: agent_label("codex"),
            session_id: id.clone(),
            project_label: project_label(&cwd),
            project_path: cwd,
            name: tidy_name(name).or_else(|| tidy_name(title)),
            state: cache.state(Path::new(&rollout)),
            origin: SessionOrigin {
                originator,
                ..Default::default()
            },
            started_at: DateTime::from_timestamp(created, 0).unwrap_or(updated),
            last_event_at: updated,
        });
    }
    Ok(sessions)
}

// ------------------------------------------------------------- other terminals

/// Terminal agents with no session list Samlu can read, by program name.
const TERMINAL_AGENTS: [(&str, &str); 12] = [
    ("gemini", "gemini-cli"),
    ("opencode", "opencode"),
    ("aider", "aider"),
    ("cursor-agent", "cursor-agent"),
    ("copilot", "copilot"),
    ("goose", "goose"),
    ("amp", "amp"),
    ("crush", "crush"),
    ("qwen", "qwen-code"),
    ("droid", "droid"),
    ("kimi", "kimi"),
    ("antigravity", "antigravity"),
];

/// Interpreters whose first argument is the program really running.
const INTERPRETERS: [&str; 6] = ["node", "bun", "deno", "python", "python3", "uv"];

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Which terminal agent a command line runs, if any. Only the program is
/// looked at, never the rest of its arguments: `vim gemini` is not Gemini.
fn terminal_agent(command: &str) -> Option<&'static str> {
    let mut words = command.split_whitespace();
    let mut program = file_name(words.next()?);
    if INTERPRETERS.contains(&program) || program.starts_with("python3.") {
        program = file_name(words.find(|word| !word.starts_with('-'))?);
    }
    let program = program
        .trim_end_matches(".js")
        .trim_end_matches(".mjs")
        .trim_end_matches(".py");
    TERMINAL_AGENTS
        .iter()
        .find(|(name, _)| *name == program)
        .map(|(_, agent)| *agent)
}

fn terminal_sessions(processes: &Processes) -> Vec<SessionInfo> {
    let mut sessions: Vec<SessionInfo> = Vec::new();
    for process in processes.values().filter(|process| process.terminal) {
        let Some(agent) = terminal_agent(&process.command) else {
            continue;
        };
        // A launcher script and the program it starts are one session.
        let inside_itself = processes
            .get(&process.parent)
            .is_some_and(|parent| terminal_agent(&parent.command) == Some(agent));
        if inside_itself {
            continue;
        }
        let cwd = working_folder(process.pid).unwrap_or_default();
        let started = process.started.unwrap_or_else(Utc::now);
        sessions.push(SessionInfo {
            agent: agent.to_string(),
            agent_label: agent_label(agent),
            session_id: format!("pid-{}", process.pid),
            project_label: project_label(&cwd),
            project_path: cwd,
            name: None,
            state: SessionState::Idle,
            origin: SessionOrigin {
                bundle_id: terminal_app(process, processes),
                ..Default::default()
            },
            started_at: started,
            last_event_at: started,
        });
    }
    sessions
}

// ------------------------------------------------------------------- processes

/// `/Applications/iTerm.app` from a path inside it: the outermost app, not a
/// helper nested in one.
fn app_folder(command: &str) -> Option<&str> {
    let end = command.find(".app/Contents/")? + ".app".len();
    let folder = &command[..end];
    folder.starts_with('/').then_some(folder)
}

/// The bundle id of the app whose window this process runs in.
fn terminal_app(process: &Process, processes: &Processes) -> Option<String> {
    if !process.terminal {
        return None;
    }
    let mut parent = process.parent;
    // Bounded: a snapshot taken while processes die could contain a loop.
    for _ in 0..24 {
        let ancestor = processes.get(&parent)?;
        if let Some(folder) = app_folder(&ancestor.command) {
            return bundle_id(Path::new(folder));
        }
        parent = ancestor.parent;
    }
    None
}

fn bundle_id(app: &Path) -> Option<String> {
    plist::Value::from_file(app.join("Contents/Info.plist"))
        .ok()?
        .as_dictionary()?
        .get("CFBundleIdentifier")?
        .as_string()
        .map(str::to_string)
}

/// Reads `ps -axo pid=,ppid=,tty=,lstart=,command=` run with `LC_ALL=C`.
#[cfg(any(target_os = "macos", test))]
fn parse_processes(listing: &str) -> Processes {
    use chrono::{Local, NaiveDateTime, TimeZone};
    fn next<'a>(rest: &mut &'a str) -> Option<&'a str> {
        let text = rest.trim_start();
        let end = text.find(' ').unwrap_or(text.len());
        let (word, after) = text.split_at(end);
        *rest = after;
        (!word.is_empty()).then_some(word)
    }
    listing
        .lines()
        .filter_map(|line| {
            let mut rest = line;
            let pid = next(&mut rest)?.parse().ok()?;
            let parent = next(&mut rest)?.parse().ok()?;
            let tty = next(&mut rest)?;
            let started: Vec<&str> = (0..5).map_while(|_| next(&mut rest)).collect();
            let started = NaiveDateTime::parse_from_str(&started.join(" "), "%a %b %d %H:%M:%S %Y")
                .ok()
                .and_then(|naive| Local.from_local_datetime(&naive).earliest())
                .map(|local| local.with_timezone(&Utc));
            Some((
                pid,
                Process {
                    pid,
                    parent,
                    terminal: !tty.starts_with('?') && tty != "-",
                    started,
                    command: rest.trim_start().to_string(),
                },
            ))
        })
        .collect()
}

#[cfg(target_os = "macos")]
fn processes() -> Option<Processes> {
    let output = std::process::Command::new("/bin/ps")
        .env("LC_ALL", "C")
        .args(["-axww", "-o", "pid=,ppid=,tty=,lstart=,command="])
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| parse_processes(&String::from_utf8_lossy(&output.stdout)))
}

/// Session files are only trusted with the process list to check them
/// against, so other systems rely on hooks alone.
#[cfg(not(target_os = "macos"))]
fn processes() -> Option<Processes> {
    None
}

#[cfg(target_os = "macos")]
fn working_folder(pid: i32) -> Option<String> {
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as i32;
    let read = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            (&mut info as *mut libc::proc_vnodepathinfo).cast(),
            size,
        )
    };
    if read < size {
        return None;
    }
    let path = info.pvi_cdir.vip_path.as_ptr().cast::<libc::c_char>();
    let path = unsafe { std::ffi::CStr::from_ptr(path) };
    path.to_str()
        .ok()
        .filter(|path| !path.is_empty())
        .map(str::to_string)
}

#[cfg(not(target_os = "macos"))]
fn working_folder(_pid: i32) -> Option<String> {
    None
}

/// One line, no longer than a row can show.
fn tidy_name(name: Option<String>) -> Option<String> {
    let name = name?;
    let line = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return None;
    }
    let mut short: String = line.chars().take(80).collect();
    if line.chars().count() > 80 {
        short.push('…');
    }
    Some(short)
}

// ------------------------------------------------------------------ the scanner

pub struct Scanner {
    claude: PathBuf,
    codex: PathBuf,
    rollouts: RolloutCache,
}

/// Where an agent keeps its files, honouring the same variable it does.
pub(super) fn agent_folder(variable: &str, usual: &str) -> Option<PathBuf> {
    std::env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(usual)))
}

impl Scanner {
    pub fn new() -> Option<Self> {
        Some(Self {
            claude: agent_folder("CLAUDE_CONFIG_DIR", ".claude")?.join("sessions"),
            codex: agent_folder("CODEX_HOME", ".codex")?,
            rollouts: RolloutCache::default(),
        })
    }

    pub fn scan(&mut self) -> Found {
        let Some(processes) = processes() else {
            return Found::default();
        };
        let mut found = Found::default();
        if let Some(sessions) = claude_sessions(&self.claude, &processes) {
            found.authoritative.push("claude-code");
            found.sessions.extend(sessions);
        }
        if let Some(sessions) = self.codex_sessions() {
            found.authoritative.push("codex");
            found.sessions.extend(sessions);
        }
        found.sessions.extend(terminal_sessions(&processes));
        sort(&mut found.sessions);
        found
    }

    fn codex_sessions(&mut self) -> Option<Vec<SessionInfo>> {
        let ids = open_threads(&self.codex.join("thread-writer-locks"))?;
        if ids.is_empty() {
            return Some(Vec::new());
        }
        let database = codex_database(&self.codex)?;
        codex_threads(&database, &ids, &mut self.rollouts)
            .map_err(|error| log::debug!("could not read Codex's threads: {error}"))
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(seconds: i64) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 24, 9, 0, 0).unwrap() + Duration::seconds(seconds)
    }

    fn session(agent: &str, id: &str, state: SessionState, seconds: i64) -> SessionInfo {
        SessionInfo {
            agent: agent.to_string(),
            agent_label: agent_label(agent),
            session_id: id.to_string(),
            project_path: "/p/samlu".to_string(),
            project_label: "samlu".to_string(),
            name: None,
            state,
            origin: SessionOrigin::default(),
            started_at: at(0),
            last_event_at: at(seconds),
        }
    }

    fn process(pid: i32, parent: i32, terminal: bool, command: &str) -> (i32, Process) {
        (
            pid,
            Process {
                pid,
                parent,
                terminal,
                started: Some(at(0)),
                command: command.to_string(),
            },
        )
    }

    fn claude_file(pid: i32, status: &str, updated: DateTime<Utc>) -> String {
        serde_json::json!({
            "pid": pid, "sessionId": "s1", "cwd": "/Users/me/projects/samlu",
            "name": "Fix the\n  notch", "status": status, "entrypoint": "claude-desktop",
            "hostSessionId": "local_ab-1", "startedAt": at(0).timestamp_millis(),
            "updatedAt": updated.timestamp_millis(),
            "statusUpdatedAt": updated.timestamp_millis(),
            "somethingNew": {"nested": true},
        })
        .to_string()
    }

    #[test]
    fn a_claude_file_with_a_live_process_is_a_session() {
        let processes =
            Processes::from([process(7, 1, false, "/x/claude.app/Contents/MacOS/claude")]);
        let found = claude_session(&claude_file(7, "busy", at(60)), &processes).unwrap();
        assert_eq!(found.state, SessionState::Working);
        assert_eq!(found.name.as_deref(), Some("Fix the notch"));
        assert_eq!(found.project_label, "samlu");
        assert_eq!(found.last_event_at, at(60));
        assert_eq!(found.origin.host_session.as_deref(), Some("local_ab-1"));
    }

    #[test]
    fn samlus_own_question_is_not_a_session() {
        let processes = Processes::from([process(7, 1, false, "claude")]);
        let file = claude_file(7, "busy", at(60)).replace("projects/samlu", "Samlu/samlu-usage");
        assert!(claude_session(&file, &processes).is_none());
    }

    #[test]
    fn dead_and_reused_process_ids_are_not_sessions() {
        let file = claude_file(7, "busy", at(60));
        assert!(claude_session(&file, &Processes::new()).is_none(), "dead");
        let other = Processes::from([process(7, 1, false, "/usr/sbin/cfprefsd")]);
        assert!(claude_session(&file, &other).is_none(), "another program");
        let mut later = Processes::from([process(7, 1, false, "claude")]);
        later.get_mut(&7).unwrap().started = Some(at(60 * 60));
        assert!(claude_session(&file, &later).is_none(), "a later claude");
        assert!(claude_session("{not json", &other).is_none());
    }

    #[test]
    fn claude_states() {
        assert_eq!(claude_state(Some("busy")), SessionState::Working);
        assert_eq!(claude_state(Some("idle")), SessionState::Idle);
        assert_eq!(
            claude_state(Some("waiting_for_input")),
            SessionState::Waiting
        );
        assert_eq!(claude_state(Some("something new")), SessionState::Idle);
        assert_eq!(claude_state(None), SessionState::Idle);
    }

    #[test]
    fn key_files_are_never_opened() {
        assert!(is_session_file(Path::new("/s/123.json")));
        for other in ["/s/123.key", "/s/abc.json", "/s/.json", "/s/123"] {
            assert!(!is_session_file(Path::new(other)), "{other}");
        }
    }

    #[test]
    fn codex_state_follows_the_last_turn_marker() {
        let line = |kind: &str| {
            format!(r#"{{"timestamp":"t","type":"event_msg","payload":{{"type":"{kind}"}}}}"#)
        };
        let quoted = r#"{"type":"response_item","payload":{"type":"message","text":"\"event_msg\" task_complete"}}"#;
        let started = [
            line("task_started"),
            line("token_count"),
            quoted.to_string(),
        ]
        .join("\n");
        assert_eq!(codex_state(&started), Some(SessionState::Working));
        let done = [line("task_started"), line("task_complete")].join("\n");
        assert_eq!(codex_state(&done), Some(SessionState::Idle));
        let stopped = [line("task_started"), line("turn_aborted")].join("\n");
        assert_eq!(codex_state(&stopped), Some(SessionState::Idle));
        assert_eq!(codex_state("cut off\"}}\n"), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_lock_is_seen_without_being_taken() {
        use std::os::fd::AsRawFd;
        let folder = std::env::temp_dir().join(format!("samlu-locks-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let held = folder.join("thread-a.lock");
        std::fs::write(folder.join("thread-b.lock"), "").unwrap();
        std::fs::write(folder.join("notes.txt"), "").unwrap();
        assert!(open_threads(&folder).unwrap().is_empty());
        let holder = std::fs::File::create(&held).unwrap();
        assert_eq!(unsafe { libc::flock(holder.as_raw_fd(), libc::LOCK_EX) }, 0);
        if cfg!(target_os = "macos") {
            assert_eq!(open_threads(&folder).unwrap(), ["thread-a"]);
            assert_eq!(open_threads(&folder).unwrap(), ["thread-a"], "still held");
        }
        drop(holder);
        assert!(open_threads(&folder).unwrap().is_empty());
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(open_threads(&folder).is_none(), "no folder, no opinion");
    }

    #[test]
    fn codex_threads_come_from_its_database() {
        let folder = std::env::temp_dir().join(format!("samlu-codex-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("state_4.sqlite"), "old").unwrap();
        let rollout = folder.join("rollout.jsonl");
        std::fs::write(
            &rollout,
            "{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\"}}\n",
        )
        .unwrap();
        let path = folder.join("state_5.sqlite");
        let _ = std::fs::remove_file(&path);
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE threads (id TEXT, rollout_path TEXT, cwd TEXT, title TEXT, name TEXT, \
             originator TEXT, thread_source TEXT, source TEXT, archived INTEGER, \
             created_at INTEGER, updated_at INTEGER);",
        )
        .unwrap();
        for (id, source, archived) in [("a", "user", 0), ("b", "subagent", 0), ("c", "user", 1)] {
            db.execute(
                "INSERT INTO threads VALUES (?1, ?2, '/p/samlu', 'First words', 'Notch', \
                 'Codex Desktop', ?3, 'vscode', ?4, 100, 200)",
                rusqlite::params![id, rollout.to_str().unwrap(), source, archived],
            )
            .unwrap();
        }
        assert_eq!(codex_database(&folder).unwrap(), path);
        let ids = ["a", "b", "c", "missing"].map(str::to_string);
        let mut cache = RolloutCache::default();
        let found = codex_threads(&path, &ids, &mut cache).unwrap();
        assert_eq!(found.len(), 1, "helpers and archived threads stay out");
        assert_eq!(found[0].session_id, "a");
        assert_eq!(found[0].name.as_deref(), Some("Notch"));
        assert_eq!(found[0].state, SessionState::Working);
        std::fs::write(
            &rollout,
            "{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_complete\"}} \n",
        )
        .unwrap();
        let found = codex_threads(&path, &ids, &mut cache).unwrap();
        assert_eq!(
            found[0].state,
            SessionState::Idle,
            "a changed file is read again"
        );
        // Windows keeps an open file from being deleted.
        drop(db);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn only_the_program_names_a_terminal_agent() {
        for (command, agent) in [
            ("gemini", Some("gemini-cli")),
            (
                "node --no-warnings /opt/homebrew/bin/gemini -m x",
                Some("gemini-cli"),
            ),
            ("/usr/bin/python3.12 /usr/local/bin/aider", Some("aider")),
            ("/Users/me/.opencode/bin/opencode", Some("opencode")),
            ("vim gemini", None),
            ("node server.js gemini", None),
            ("/Applications/Gemini.app/Contents/MacOS/Gemini", None),
            ("", None),
        ] {
            assert_eq!(terminal_agent(command), agent, "{command}");
        }
    }

    #[test]
    fn terminal_agents_need_a_terminal_and_count_once() {
        let processes = Processes::from([
            process(10, 1, true, "node /opt/homebrew/bin/gemini"),
            process(11, 10, true, "node /opt/homebrew/bin/gemini --child"),
            process(12, 1, false, "gemini"),
        ]);
        let found = terminal_sessions(&processes);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].session_id, "pid-10");
        assert_eq!(found[0].agent_label, "Gemini CLI");
    }

    #[test]
    fn reads_a_ps_listing() {
        let listing =
            "    7     1 ??       Wed Dec 23 14:35:31 2026     /A B.app/Contents/MacOS/x -a  b\n\
                       12345  7 ttys003  Thu Dec  3 04:05:06 2026     -zsh\nrubbish\n";
        let processes = parse_processes(listing);
        assert_eq!(processes.len(), 2);
        assert!(!processes[&7].terminal);
        assert_eq!(processes[&7].command, "/A B.app/Contents/MacOS/x -a  b");
        assert!(processes[&7].started.is_some());
        assert!(processes[&12345].terminal);
        assert_eq!(processes[&12345].parent, 7);
        assert!(processes[&12345].started.is_some());
        assert_eq!(app_folder(&processes[&7].command), Some("/A B.app"));
        assert_eq!(app_folder("/bin/zsh"), None);
    }

    #[test]
    fn hooks_and_files_make_one_list() {
        let found = Found {
            sessions: vec![
                session("claude-code", "asked", SessionState::Working, 10),
                session("claude-code", "quiet", SessionState::Idle, 50),
                session("codex", "busy", SessionState::Working, 20),
            ],
            authoritative: vec!["claude-code"],
        };
        let mut asked = session("claude-code", "asked", SessionState::Waiting, 12);
        asked.origin.term_program = Some("WarpTerminal".into());
        let hooked = vec![
            asked,
            // Hooks last heard it working; its own file says it stopped.
            session("claude-code", "quiet", SessionState::Working, 40),
            session("claude-code", "gone", SessionState::Working, 0),
            session("claude-code", "just-started", SessionState::Working, 95),
            session("codex", "hook-only", SessionState::Idle, 0),
        ];
        let merged = merge(&found, hooked, at(100));
        let list: Vec<(&str, SessionState)> = merged
            .iter()
            .map(|s| (s.session_id.as_str(), s.state))
            .collect();
        assert_eq!(
            list,
            [
                ("asked", SessionState::Waiting),
                ("just-started", SessionState::Working),
                ("busy", SessionState::Working),
                ("quiet", SessionState::Idle),
                ("hook-only", SessionState::Idle),
            ]
        );
        assert_eq!(
            merged[0].origin.term_program.as_deref(),
            Some("WarpTerminal")
        );
    }

    #[test]
    fn a_session_waiting_for_an_answer_is_never_dropped() {
        let found = Found {
            sessions: Vec::new(),
            authoritative: vec!["claude-code"],
        };
        let hooked = vec![session("claude-code", "s", SessionState::Waiting, 0)];
        assert_eq!(merge(&found, hooked, at(9999)).len(), 1);
    }

    #[test]
    fn long_names_are_cut() {
        assert_eq!(tidy_name(Some("  ".into())), None);
        let long = tidy_name(Some("é".repeat(200))).unwrap();
        assert_eq!(long.chars().count(), 81);
    }

    /// Prints what is running on this computer. Counts and states only.
    #[test]
    #[ignore = "looks at the real sessions on this machine"]
    fn scans_this_machine() {
        let mut scanner = Scanner::new().unwrap();
        let start = std::time::Instant::now();
        let found = scanner.scan();
        println!("first scan {:?}", start.elapsed());
        let start = std::time::Instant::now();
        scanner.scan();
        println!("second scan {:?}", start.elapsed());
        println!("authoritative: {:?}", found.authoritative);
        for s in &found.sessions {
            println!("{:<12} {:?} named={}", s.agent, s.state, s.name.is_some());
        }
    }
}
