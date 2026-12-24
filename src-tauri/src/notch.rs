//! The notch surface, one black shape that is the camera housing until there
//! is something to say. Wings beside it say an agent is working or waiting;
//! it drops for a moment, with a sound, when one finishes; and resting the
//! pointer on it shows every AI session running on this Mac. Approvals stay
//! with the Samlu Island (`notify.rs`), and this window steps aside for it.

use crate::agents::finish::{key_of, Finishes, Key};
use crate::agents::hub::AgentHub;
use crate::agents::sessions::{SessionInfo, SessionState};
use crate::agents::sounds::SoundKind;
use crate::settings::AppConfig;
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use tauri::{utils::config::Color, AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "notch";
/// The window keeps this size whatever it shows: the shape in it grows and
/// shrinks, and only the shape takes clicks. Below the housing, that is.
const WIDTH: f64 = 460.0;
const HEIGHT: f64 = 400.0;
/// How long the news of something finished hangs from the housing.
const MOMENT_TAKES: Duration = Duration::from_millis(3800);
/// How long an end is remembered as told.
const TOLD_KEPT: Duration = Duration::from_secs(10 * 60);
/// The page's way back into the housing, and a little over.
const LEAVING_TAKES: Duration = Duration::from_millis(290);
/// How often the wings look whether their news is old.
const NEWS_CHECKED: Duration = Duration::from_secs(60);
/// More news than this at once is left to the list.
const MOMENTS_KEPT: usize = 3;

const LEAVE: i32 = 0;
const ENTER: i32 = 1;
const SCREENS_CHANGED: i32 = 2;
const NEIGHBOR_MOVED: i32 = 3;
const POINTED: i32 = 4;

/// How the native side places the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Rest,
    Moment,
    Open,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Signal {
    Enter,
    Leave,
    /// Sessions, settings, displays or the Island changed.
    Refresh,
    /// The Island is about to show: get out of its way at once.
    StepAside,
    /// Another notch app opened or closed beside an open list.
    NeighborMoved,
    /// An agent said it finished a task: whose, and in which project.
    Finished(Key, String),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Showing {
    Nothing,
    /// Wings beside the housing while something runs, waits or has news.
    Ears,
    /// A few seconds of news.
    Moment,
    /// The list, while the pointer is on it.
    Panel,
    /// On its way back into the housing.
    Leaving,
}

pub struct NotchState {
    signals: Sender<Signal>,
    open: AtomicBool,
    ready: AtomicBool,
    /// When each session's end was last told here, so a later notice about
    /// the same end stays quiet.
    told: Mutex<HashMap<Key, Instant>>,
    look: (Mutex<bool>, Condvar),
}

static SIGNALS: OnceLock<Mutex<Sender<Signal>>> = OnceLock::new();
static APP: OnceLock<AppHandle> = OnceLock::new();

extern "C" fn pointer_event(event: i32) {
    let signal = match event {
        ENTER => Signal::Enter,
        LEAVE => Signal::Leave,
        SCREENS_CHANGED => Signal::Refresh,
        NEIGHBOR_MOVED => Signal::NeighborMoved,
        POINTED => {
            // Straight to the page: a highlight should not wait its turn.
            if let Some(app) = APP.get() {
                let _ = app.emit_to(LABEL, "notch://pointer", crate::platform::notch_pointed());
            }
            return;
        }
        _ => return,
    };
    if let Some(sender) = SIGNALS.get() {
        let _ = lock(sender).send(signal);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the page needs to draw itself.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct View<'a> {
    /// `panel` | `ears` | `moment`
    showing: &'static str,
    /// The housing in points; its height is 0 when the shape floats.
    notch_width: f64,
    notch_height: f64,
    attached: bool,
    sessions: &'a [SessionInfo],
    /// Finished and not looked at yet, as `agent|session`.
    finished: Vec<String>,
    moment: Option<&'a Moment>,
}

/// What finished, in the words the page shows.
#[derive(Clone, Serialize, PartialEq, Debug)]
struct Moment {
    agent: String,
    title: String,
}

/// The wings appear only for something going on or something finished, so an
/// idle Mac shows nothing.
fn wants_ears(enabled: bool, island_visible: bool, sessions: &[SessionInfo], news: bool) -> bool {
    enabled && !island_visible && (news || sessions.iter().any(|s| s.state != SessionState::Idle))
}

pub fn init(app: &AppHandle) -> Result<(), String> {
    if !crate::platform::HAS_NOTCH_SURFACE || app.get_webview_window(LABEL).is_some() {
        return Ok(());
    }
    let (sender, receiver) = channel();
    let _ = SIGNALS.set(Mutex::new(sender.clone()));
    let _ = APP.set(app.clone());
    app.manage(Arc::new(NotchState {
        signals: sender,
        open: AtomicBool::new(false),
        ready: AtomicBool::new(false),
        told: Mutex::new(HashMap::new()),
        look: (Mutex::new(false), Condvar::new()),
    }));

    let builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("notch/notch.html".into()))
        .title("Samlu Notch")
        .inner_size(WIDTH, HEIGHT)
        .decorations(false)
        .transparent(true)
        .background_color(Color(0, 0, 0, 0))
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .focused(false)
        // One click opens a session, though the window is never the key one.
        .accept_first_mouse(true)
        .visible(false);
    let window =
        crate::platform::create_overlay(|| builder.build()).map_err(|error| error.to_string())?;
    crate::platform::configure_overlay(&window);
    crate::platform::notch_watch(&window, pointer_event);
    crate::platform::notch_set_enabled(enabled(app));

    let app = app.clone();
    std::thread::spawn(move || Surface::new(app).run(receiver));
    Ok(())
}

fn enabled(app: &AppHandle) -> bool {
    app.state::<Arc<AppConfig>>().agent_alerts().show_notch
}

fn island_visible(app: &AppHandle) -> bool {
    app.get_webview_window(crate::notify::ISLAND_LABEL)
        .and_then(|window| window.is_visible().ok())
        .unwrap_or(false)
}

/// Everything the notch thread knows. Only that thread touches it, so
/// presentations never overlap.
struct Surface {
    app: AppHandle,
    showing: Showing,
    /// Whether the shape hangs from the housing, rather than floating.
    attached: bool,
    /// When the present moment, or the way out, is over.
    until: Option<Instant>,
    finishes: Finishes,
    /// What the open list shows as finished: looked at now, not forgotten
    /// until it closes.
    looked_at: Vec<Key>,
    moments: VecDeque<Moment>,
}

impl Surface {
    fn new(app: AppHandle) -> Self {
        Self {
            app,
            showing: Showing::Nothing,
            attached: true,
            until: None,
            finishes: Finishes::default(),
            looked_at: Vec::new(),
            moments: VecDeque::new(),
        }
    }

    fn run(mut self, receiver: Receiver<Signal>) {
        let mut early = None;
        loop {
            let signal = match early.take() {
                Some(signal) => Some(signal),
                None => match self.until {
                    Some(until) => {
                        match receiver.recv_timeout(until.saturating_duration_since(Instant::now()))
                        {
                            Ok(signal) => Some(signal),
                            Err(RecvTimeoutError::Timeout) => None,
                            Err(RecvTimeoutError::Disconnected) => return,
                        }
                    }
                    None => match receiver.recv() {
                        Ok(signal) => Some(signal),
                        Err(_) => return,
                    },
                },
            };
            // A burst of refreshes is one refresh.
            if signal == Some(Signal::Refresh) {
                while early.is_none() {
                    match receiver.try_recv() {
                        Ok(Signal::Refresh) => {}
                        Ok(next) => early = Some(next),
                        Err(_) => break,
                    }
                }
            }
            match signal {
                Some(signal) => self.take(signal),
                None => self.time_is_up(),
            }
        }
    }

    fn sessions(&self) -> Vec<SessionInfo> {
        self.app.state::<Arc<AgentHub>>().sessions_list()
    }

    fn take(&mut self, signal: Signal) {
        let sessions = self.sessions();
        self.follow(&sessions);
        match signal {
            Signal::Enter => {
                let state = self.app.state::<Arc<NotchState>>().inner().clone();
                if !enabled(&self.app)
                    || island_visible(&self.app)
                    || !state.ready.load(Ordering::Acquire)
                {
                    return;
                }
                self.moments.clear();
                self.looked_at = self.finishes.look();
                look_now(&state);
                self.present(Showing::Panel, &sessions);
            }
            Signal::Leave if self.showing == Showing::Panel => self.settle(&sessions),
            Signal::Leave => {}
            Signal::StepAside => {
                self.moments.clear();
                self.hide();
            }
            Signal::NeighborMoved if self.showing == Showing::Panel => {
                self.present(Showing::Panel, &sessions);
            }
            Signal::NeighborMoved => {}
            Signal::Finished(key, project) => {
                if self.finishes.tell(&key, Instant::now()) {
                    self.ring();
                    self.announce(&key, &project, &sessions);
                }
                self.next(&sessions);
            }
            Signal::Refresh => self.next(&sessions),
        }
    }

    /// Looks for sessions that finished since the last list.
    fn follow(&mut self, sessions: &[SessionInfo]) {
        let ended = self.finishes.follow(sessions, Instant::now());
        if !celebrates(&self.app) {
            return;
        }
        // Two that end together ring once.
        if !ended.is_empty() {
            self.ring();
        }
        for key in ended {
            self.announce(&key, "", sessions);
        }
    }

    fn ring(&self) {
        self.app
            .state::<Arc<AgentHub>>()
            .play(&self.app, SoundKind::Completed);
    }

    /// Lines the news up to be shown.
    fn announce(&mut self, key: &Key, project: &str, sessions: &[SessionInfo]) {
        let state = self.app.state::<Arc<NotchState>>().inner().clone();
        {
            let mut told = lock(&state.told);
            told.retain(|_, at| at.elapsed() < TOLD_KEPT);
            told.insert(key.clone(), Instant::now());
        }
        if self.showing == Showing::Panel {
            // Already looking: the row says so itself.
            self.looked_at.extend(self.finishes.look());
            self.present(Showing::Panel, sessions);
        } else if self.moments.len() < MOMENTS_KEPT {
            self.moments.push_back(moment(key, project, sessions));
        }
    }

    /// Shows what matters now, without cutting short what is on screen.
    fn next(&mut self, sessions: &[SessionInfo]) {
        let hidden = !enabled(&self.app) || island_visible(&self.app);
        match self.showing {
            Showing::Panel | Showing::Moment if hidden => self.hide(),
            // The page follows `agents://sessions` by itself.
            Showing::Panel | Showing::Moment | Showing::Leaving => {}
            Showing::Nothing | Showing::Ears => self.settle(sessions),
        }
    }

    fn time_is_up(&mut self) {
        self.until = None;
        let sessions = self.sessions();
        match self.showing {
            Showing::Leaving => {
                self.hide();
                self.settle(&sessions);
            }
            Showing::Moment => self.settle(&sessions),
            Showing::Ears => {
                // Old news goes even when nothing else changes.
                self.follow(&sessions);
                self.settle(&sessions);
            }
            _ => {}
        }
    }

    /// The next piece of news, or the wings, or nothing.
    fn settle(&mut self, sessions: &[SessionInfo]) {
        self.app
            .state::<Arc<NotchState>>()
            .open
            .store(false, Ordering::Release);
        self.looked_at.clear();
        let free = enabled(&self.app) && !island_visible(&self.app);
        if !free {
            self.moments.clear();
        }
        // A floating card can't turn into wings: it leaves first.
        let floats = !self.attached && matches!(self.showing, Showing::Panel | Showing::Moment);
        if !floats {
            if !self.moments.is_empty() && self.present(Showing::Moment, sessions) {
                self.moments.pop_front();
                return;
            }
            let news = !self.finishes.unseen().is_empty();
            if wants_ears(free, false, sessions, news) && self.present(Showing::Ears, sessions) {
                return;
            }
        }
        if matches!(self.showing, Showing::Nothing | Showing::Leaving) {
            return;
        }
        let _ = self.app.emit_to(LABEL, "notch://hide", ());
        self.showing = Showing::Leaving;
        self.until = Some(Instant::now() + LEAVING_TAKES);
    }

    fn present(&mut self, showing: Showing, sessions: &[SessionInfo]) -> bool {
        let Some(window) = self.app.get_webview_window(LABEL) else {
            return false;
        };
        let (mode, name) = match showing {
            Showing::Panel => (Mode::Open, "panel"),
            Showing::Moment => (Mode::Moment, "moment"),
            _ => (Mode::Rest, "ears"),
        };
        let Some(place) = crate::platform::notch_present(&window, mode, WIDTH, HEIGHT) else {
            return false;
        };
        let state = self.app.state::<Arc<NotchState>>().inner().clone();
        state
            .open
            .store(showing == Showing::Panel, Ordering::Release);
        self.showing = showing;
        self.attached = place.attached;
        self.until = match showing {
            Showing::Moment => Some(Instant::now() + MOMENT_TAKES),
            Showing::Ears if !self.finishes.unseen().is_empty() => {
                Some(Instant::now() + NEWS_CHECKED)
            }
            _ => None,
        };
        let finished = if showing == Showing::Panel {
            self.looked_at.clone()
        } else {
            self.finishes.unseen()
        };
        let view = View {
            showing: name,
            notch_width: place.width,
            notch_height: place.height,
            attached: place.attached,
            sessions,
            finished: finished
                .iter()
                .map(|(agent, id)| format!("{agent}|{id}"))
                .collect(),
            moment: self.moments.front().filter(|_| showing == Showing::Moment),
        };
        if let Err(error) = self.app.emit_to(LABEL, "notch://show", view) {
            log::warn!("failed to update the notch: {error}");
        }
        true
    }

    fn hide(&mut self) {
        self.app
            .state::<Arc<NotchState>>()
            .open
            .store(false, Ordering::Release);
        self.showing = Showing::Nothing;
        self.until = None;
        let _ = self.app.emit_to(LABEL, "notch://hide", ());
        if let Some(window) = self.app.get_webview_window(LABEL) {
            crate::platform::notch_hide(&window);
        }
    }
}

/// The session's own name if it has one, else its project's.
fn moment(key: &Key, project: &str, sessions: &[SessionInfo]) -> Moment {
    let session = sessions.iter().find(|s| key_of(s) == *key);
    let title = session
        .map(|s| s.name.clone().unwrap_or_else(|| s.project_label.clone()))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| project.to_string());
    Moment {
        agent: key.0.clone(),
        title,
    }
}

/// Whether finished work is told here instead of on the Island: the Island is
/// chosen in Settings, in the style that belongs to the housing.
pub fn celebrates(app: &AppHandle) -> bool {
    let config = app.state::<Arc<AppConfig>>();
    let preferences = config.preferences();
    crate::platform::HAS_NOTCH_SURFACE
        && enabled(app)
        && preferences.notify_task_completed
        && preferences.delivery == crate::settings::DELIVERY_ISLAND
        && config.island_style() == "bloom"
}

/// An agent reported a finished task. The notch rings and shows it.
pub fn finished(app: &AppHandle, agent: &str, session_id: &str, project: &str) {
    let key = (agent.to_string(), session_id.to_string());
    send(app, Signal::Finished(key, project.to_string()));
}

/// Whether this session's end was told here within `recent`.
pub fn told(app: &AppHandle, agent: &str, session_id: &str, recent: Duration) -> bool {
    app.try_state::<Arc<NotchState>>().is_some_and(|state| {
        lock(&state.told)
            .get(&(agent.to_string(), session_id.to_string()))
            .is_some_and(|at| at.elapsed() < recent)
    })
}

/// Looks for sessions now, because one just reported something.
pub fn look(app: &AppHandle) {
    if let Some(state) = app.try_state::<Arc<NotchState>>() {
        look_now(&state);
    }
}

fn send(app: &AppHandle, signal: Signal) {
    if let Some(state) = app.try_state::<Arc<NotchState>>() {
        let _ = state.signals.send(signal);
    }
}

/// Sessions changed; the ears may need to come, go or change.
pub fn sessions_changed(app: &AppHandle, _sessions: &[SessionInfo]) {
    send(app, Signal::Refresh);
}

/// The Island is taking the housing.
pub fn step_aside(app: &AppHandle) {
    send(app, Signal::StepAside);
}

/// The Island left, or a setting changed.
pub fn refresh(app: &AppHandle) {
    crate::platform::notch_set_enabled(enabled(app));
    send(app, Signal::Refresh);
}

/// Waits before the next look for sessions, unless the panel opens first.
pub fn wait_for_look(app: &AppHandle, delay: Duration) {
    let Some(state) = app.try_state::<Arc<NotchState>>() else {
        std::thread::sleep(delay);
        return;
    };
    // While someone is reading the list it follows more closely.
    let delay = if state.open.load(Ordering::Acquire) {
        delay.min(Duration::from_secs(1))
    } else {
        delay
    };
    let until = Instant::now() + delay;
    let mut asked = lock(&state.look.0);
    while !*asked {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        asked = state
            .look
            .1
            .wait_timeout(asked, left)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
    *asked = false;
}

fn look_now(state: &NotchState) {
    *lock(&state.look.0) = true;
    state.look.1.notify_all();
}

// ------------------------------------------------------------------ commands

/// The page is listening.
#[tauri::command]
pub fn notch_ready(app: AppHandle) {
    if let Some(state) = app.try_state::<Arc<NotchState>>() {
        state.ready.store(true, Ordering::Release);
    }
    send(&app, Signal::Refresh);
}

/// The shape's size as drawn, housing included, so the pointer finds it and
/// clicks beside it reach the menu bar and the windows below.
#[tauri::command]
pub fn notch_body(width: f64, height: f64) {
    if width.is_finite() && height.is_finite() {
        crate::platform::notch_set_body(width.clamp(0.0, WIDTH), height.clamp(0.0, HEIGHT + 60.0));
    }
}

/// A row was clicked: close, then go to that session.
#[tauri::command(async)]
pub fn notch_open_session(app: AppHandle, agent: String, session_id: String) -> Result<(), String> {
    crate::agents::hub::agent_session_view(app.clone(), agent, session_id)?;
    send(&app, Signal::Leave);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::sessions::Sessions;

    fn sessions(state: SessionState) -> Vec<SessionInfo> {
        let registry = Sessions::new();
        registry.touch(
            "codex",
            "s",
            "/p",
            &Default::default(),
            Some(state),
            chrono::Utc::now(),
        );
        registry.list()
    }

    #[test]
    fn wings_only_for_something_going_on_or_finished() {
        let idle = sessions(SessionState::Idle);
        assert!(wants_ears(
            true,
            false,
            &sessions(SessionState::Working),
            false
        ));
        assert!(wants_ears(
            true,
            false,
            &sessions(SessionState::Waiting),
            false
        ));
        assert!(wants_ears(true, false, &idle, true));
        assert!(!wants_ears(true, false, &idle, false));
        assert!(!wants_ears(true, false, &[], false));
    }

    #[test]
    fn wings_give_way_to_the_island_and_the_setting() {
        let working = sessions(SessionState::Working);
        assert!(!wants_ears(true, true, &working, true));
        assert!(!wants_ears(false, false, &working, true));
    }

    #[test]
    fn news_is_named_after_the_session_then_its_project() {
        let mut list = sessions(SessionState::Idle);
        let key = key_of(&list[0]);
        assert_eq!(moment(&key, "", &list).title, "p");
        list[0].name = Some("Fix the upload test".into());
        assert_eq!(moment(&key, "", &list).title, "Fix the upload test");
        // Gone already: what the hook said is all there is.
        assert_eq!(moment(&key, "samlu", &[]).title, "samlu");
    }
}
