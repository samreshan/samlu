//! How much of an agent's usage limit is left. Codex writes its limits into
//! its session files with every answer, so they are read from there: no
//! account, no key and no network. They are as fresh as Codex's last answer
//! on this Mac, and the page says how old that is.
//!
//! Claude Code writes none, so its own `/usage` report is asked for. That is
//! a local command: it starts no conversation and costs nothing. Claude Code
//! uses its own sign-in; Samlu never sees it.

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Session files looked into, newest first.
const FILES: usize = 6;
/// Read from the end of each, where the last answer is.
const TAIL: u64 = 2 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    pub agent: String,
    pub label: String,
    pub as_of: DateTime<Utc>,
    pub windows: Vec<Window>,
    /// The agent has to be signed in to before it can say.
    pub signed_out: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    pub minutes: u64,
    pub percent_left: f64,
    /// `None` once it has started over: what was used before says nothing
    /// about it now.
    pub resets_at: Option<DateTime<Utc>>,
}

fn window(value: &Value, now: DateTime<Utc>) -> Option<Window> {
    let used = value.get("used_percent")?.as_f64()?;
    let resets_at = value
        .get("resets_at")
        .and_then(Value::as_i64)
        .and_then(|at| DateTime::from_timestamp(at, 0));
    let over = resets_at.is_some_and(|at| at <= now);
    Some(Window {
        minutes: value.get("window_minutes")?.as_u64()?,
        percent_left: if over {
            100.0
        } else {
            (100.0 - used).clamp(0.0, 100.0)
        },
        resets_at: resets_at.filter(|_| !over),
    })
}

/// The limits one line of a session file reports, if it does.
fn parse(line: &str, now: DateTime<Utc>) -> Option<Limits> {
    if !line.contains("\"rate_limits\"") {
        return None;
    }
    let line: Value = serde_json::from_str(line).ok()?;
    let limits = line.get("payload")?.get("rate_limits")?;
    // Some models have a limit of their own beside the plan's.
    if limits
        .get("limit_id")
        .and_then(Value::as_str)
        .is_some_and(|id| id != "codex")
    {
        return None;
    }
    let windows: Vec<_> = ["primary", "secondary"]
        .iter()
        .filter_map(|name| window(limits.get(name)?, now))
        .collect();
    (!windows.is_empty()).then_some(Limits {
        agent: "codex".into(),
        label: "Codex".into(),
        as_of: line.get("timestamp")?.as_str()?.parse().ok()?,
        windows,
        signed_out: false,
    })
}

fn last_in(path: &Path, now: DateTime<Utc>) -> Option<Limits> {
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(TAIL)))
        .ok()?;
    let mut tail = Vec::new();
    file.take(TAIL).read_to_end(&mut tail).ok()?;
    String::from_utf8_lossy(&tail)
        .lines()
        .rev()
        .find_map(|line| parse(line, now))
}

/// Codex's limits as last reported under `home`, usually `~/.codex`.
pub fn codex(home: &Path, now: DateTime<Utc>) -> Option<Limits> {
    let mut files: Vec<(std::time::SystemTime, PathBuf)> =
        walkdir::WalkDir::new(home.join("sessions"))
            .into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.path().extension().is_some_and(|e| e == "jsonl"))
            .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.into_path())))
            .collect();
    files.sort_by_key(|file| std::cmp::Reverse(file.0));
    files
        .iter()
        .take(FILES)
        .filter_map(|(_, path)| last_in(path, now))
        .max_by_key(|limits| limits.as_of)
}

/* ----------------------------------------------------------------- Claude */

/// The empty folder Claude Code is run in for its report, by which session
/// discovery knows to leave it out.
pub const CLAUDE_FOLDER: &str = "samlu-usage";
/// Claude's report is asked for again after this long, and only when someone
/// opens the panel.
const CLAUDE_KEPT: Duration = Duration::from_secs(3 * 60);
const CLAUDE_TAKES: Duration = Duration::from_secs(25);

#[derive(Default)]
struct Claude {
    asked: Option<Instant>,
    last: Option<Limits>,
}

static CLAUDE: Mutex<Claude> = Mutex::new(Claude {
    asked: None,
    last: None,
});

fn claude_kept() -> std::sync::MutexGuard<'static, Claude> {
    CLAUDE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Claude Code's command, where its installers put it. An app opened from
/// Finder doesn't have the shell's PATH.
fn claude_command() -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    let name = if cfg!(windows) {
        "claude.exe"
    } else {
        "claude"
    };
    [
        home.join(".local/bin"),
        home.join(".claude/local"),
        "/opt/homebrew/bin".into(),
        "/usr/local/bin".into(),
    ]
    .into_iter()
    .map(|folder| folder.join(name))
    .find(|path| path.is_file())
}

/// Runs Claude Code and returns what it printed, or `None` when it takes too
/// long. Hooks are off, so Samlu isn't told of a session.
fn ask(command: &Path, folder: &Path, arguments: &[&str]) -> Option<String> {
    let mut child = Command::new(command)
        .args(arguments)
        .current_dir(folder)
        .env("DISABLE_AUTOUPDATER", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = out.read_to_end(&mut text);
        text
    });
    let started = Instant::now();
    while child.try_wait().ok()?.is_none() {
        if started.elapsed() > CLAUDE_TAKES {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(60));
    }
    Some(String::from_utf8_lossy(&reader.join().ok()?).into_owned())
}

/// The plan's 5-hour and weekly limits from a `/usage` report. Limits of a
/// single model are left to Claude itself.
fn claude_report(printed: &str, now: DateTime<Utc>) -> Option<Limits> {
    let report = printed
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find_map(|line| line.get("usage_report").cloned())?;
    let rows = report.get("rate_limits")?.get("limits")?.as_array()?;
    let windows: Vec<_> = [("session", 300), ("weekly_all", 7 * 24 * 60)]
        .iter()
        .filter_map(|(kind, minutes)| {
            let row = rows
                .iter()
                .find(|row| row.get("kind").and_then(Value::as_str) == Some(kind))?;
            Some(Window {
                minutes: *minutes,
                percent_left: (100.0 - row.get("percent")?.as_f64()?).clamp(0.0, 100.0),
                resets_at: row
                    .get("resets_at")
                    .and_then(Value::as_str)
                    .and_then(|at| at.parse().ok()),
            })
        })
        .collect();
    (!windows.is_empty()).then(|| claude_limits(windows, false, now))
}

fn claude_limits(windows: Vec<Window>, signed_out: bool, now: DateTime<Utc>) -> Limits {
    Limits {
        agent: "claude-code".into(),
        label: "Claude".into(),
        as_of: now,
        windows,
        signed_out,
    }
}

/// Whether `claude auth status` says nobody is signed in.
fn is_signed_out(printed: &str) -> bool {
    serde_json::from_str::<Value>(printed)
        .ok()
        .and_then(|status| status.get("loggedIn")?.as_bool())
        == Some(false)
}

/// Asks Claude Code again if what is known is old. True when it did, and the
/// page should be told. Takes a few seconds; `folder` is an empty one to run
/// it in.
pub fn refresh_claude(folder: &Path) -> bool {
    {
        let mut kept = claude_kept();
        // Someone who was signed out may have just signed in.
        let kept_for = match &kept.last {
            Some(last) if last.signed_out => Duration::from_secs(20),
            _ => CLAUDE_KEPT,
        };
        if kept.asked.is_some_and(|at| at.elapsed() < kept_for) {
            return false;
        }
        kept.asked = Some(Instant::now());
    }
    let Some(command) = claude_command() else {
        return false;
    };
    if std::fs::create_dir_all(folder).is_err() {
        return false;
    }
    let printed = ask(
        &command,
        folder,
        &[
            "-p",
            "/usage",
            "--output-format",
            "stream-json",
            "--verbose",
            "--no-session-persistence",
            "--strict-mcp-config",
            "--settings",
            r#"{"disableAllHooks":true}"#,
        ],
    );
    let found = printed.and_then(|printed| claude_report(&printed, Utc::now()));
    let found = found.or_else(|| {
        let status = ask(&command, folder, &["auth", "status"])?;
        is_signed_out(&status).then(|| claude_limits(Vec::new(), true, Utc::now()))
    });
    if let Some(found) = found {
        claude_kept().last = Some(found);
        return true;
    }
    false
}

/// What was last heard from Claude, with windows that ended since started
/// over.
fn claude(now: DateTime<Utc>) -> Option<Limits> {
    let mut limits = claude_kept().last.clone()?;
    for window in &mut limits.windows {
        if window.resets_at.is_some_and(|at| at <= now) {
            window.percent_left = 100.0;
            window.resets_at = None;
        }
    }
    Some(limits)
}

/// Every limit known now, without waiting for anyone.
pub fn read() -> Vec<Limits> {
    let now = Utc::now();
    let codex =
        super::discovery::agent_folder("CODEX_HOME", ".codex").and_then(|home| codex(&home, now));
    claude(now).into_iter().chain(codex).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(at: &str, used: f64, resets: i64, id: &str) -> String {
        format!(
            r#"{{"timestamp":"{at}","payload":{{"rate_limits":{{"limit_id":"{id}","primary":{{"used_percent":{used},"window_minutes":300,"resets_at":{resets}}},"secondary":null}}}}}}"#
        )
    }

    fn now() -> DateTime<Utc> {
        DateTime::from_timestamp(1_000_000, 0).unwrap()
    }

    #[test]
    fn what_is_left_is_read() {
        let limits = parse(
            &line("2026-01-01T00:00:00Z", 19.0, 1_000_060, "codex"),
            now(),
        )
        .unwrap();
        assert_eq!(limits.windows.len(), 1);
        assert_eq!(limits.windows[0].percent_left, 81.0);
        assert!(limits.windows[0].resets_at.is_some());
    }

    #[test]
    fn a_window_that_started_over_is_not_shown_as_used() {
        let limits = parse(&line("2026-01-01T00:00:00Z", 97.0, 999_999, "codex"), now()).unwrap();
        assert_eq!(limits.windows[0].percent_left, 100.0);
        assert_eq!(limits.windows[0].resets_at, None);
    }

    #[test]
    fn another_models_limit_and_broken_lines_are_passed_over() {
        assert!(parse(&line("2026-01-01T00:00:00Z", 1.0, 0, "premium"), now()).is_none());
        assert!(parse(r#"{"payload":{"rate_limits":null}}"#, now()).is_none());
        assert!(parse(r#"limits":{"rate_limits":"#, now()).is_none());
    }

    #[test]
    fn the_latest_answer_wins_over_the_latest_file() {
        let home = std::env::temp_dir().join(format!("samlu-limits-{}", std::process::id()));
        let day = home.join("sessions/2026/01/01");
        std::fs::create_dir_all(&day).unwrap();
        let newer = line("2026-01-02T00:00:00Z", 40.0, 2_000_000, "codex");
        let older = line("2026-01-01T00:00:00Z", 10.0, 2_000_000, "codex");
        std::fs::write(day.join("a.jsonl"), format!("{older}\n{newer}\n{{}}\n")).unwrap();
        std::fs::write(day.join("b.jsonl"), older).unwrap();
        let limits = codex(&home, now()).unwrap();
        assert_eq!(limits.windows[0].percent_left, 60.0);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn claudes_report_gives_the_plans_limits() {
        let printed = r#"{"type":"system"}
{"type":"assistant","usage_report":{"session":{},"rate_limits":{"limits":[
{"kind":"weekly_scoped","percent":34,"resets_at":null},
{"kind":"weekly_all","percent":30,"resets_at":"2026-12-31T13:00:00.000Z"},
{"kind":"session","percent":20,"resets_at":"2026-12-26T15:50:00Z"}]}}}"#
            .replace(",\n", ",")
            .replace("[\n", "[");
        let limits = claude_report(&printed, now()).unwrap();
        let left: Vec<_> = limits
            .windows
            .iter()
            .map(|window| (window.minutes, window.percent_left))
            .collect();
        assert_eq!(left, [(300, 80.0), (10080, 70.0)]);
        assert!(limits.windows.iter().all(|w| w.resets_at.is_some()));
    }

    #[test]
    fn no_report_is_not_a_full_limit() {
        for printed in [
            "",
            r#"{"type":"assistant"}"#,
            r#"{"usage_report":{"rate_limits":null}}"#,
            r#"{"usage_report":{"rate_limits":{"limits":null}}}"#,
        ] {
            assert!(claude_report(printed, now()).is_none(), "{printed}");
        }
        assert!(is_signed_out("{\n  \"loggedIn\": false\n}"));
        assert!(!is_signed_out(r#"{"loggedIn":true}"#));
        assert!(!is_signed_out("nonsense"));
    }
}
