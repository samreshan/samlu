//! Notices when a session finishes what it was doing. It only follows the
//! list of sessions, so it works for one Samlu has no hooks in, and for
//! Claude Code, whose hooks report every reply but not when the work is done.

use super::sessions::{SessionInfo, SessionState};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Work shorter than this ends while you are still looking at it.
const WORTH_TELLING: Duration = Duration::from_secs(15);
/// The same end reported twice, by a hook and by the list.
const SAME_END: Duration = Duration::from_secs(5);
/// News nobody looked at stops being news.
const NEWS_LASTS: Duration = Duration::from_secs(30 * 60);

/// Agent and session id.
pub type Key = (String, String);

pub fn key_of(session: &SessionInfo) -> Key {
    (session.agent.clone(), session.session_id.clone())
}

#[derive(Default)]
struct Followed {
    /// When the present stretch of work was first seen.
    since: Option<Instant>,
    working: bool,
    told: Option<Instant>,
}

#[derive(Default)]
pub struct Finishes {
    followed: HashMap<Key, Followed>,
    /// Finished and not looked at yet, oldest first.
    unseen: Vec<(Key, Instant)>,
}

impl Finishes {
    /// Takes the list as it is now and returns the sessions that finished
    /// since the last one, long enough at work to be worth telling.
    pub fn follow(&mut self, sessions: &[SessionInfo], now: Instant) -> Vec<Key> {
        let mut ended = Vec::new();
        for session in sessions {
            let key = key_of(session);
            let followed = self.followed.entry(key.clone()).or_default();
            match session.state {
                SessionState::Working => {
                    followed.since.get_or_insert(now);
                    followed.working = true;
                }
                // Asking is part of the same work; only its end counts.
                SessionState::Waiting => followed.working = false,
                SessionState::Idle => {
                    let worked = followed.since.take().filter(|_| followed.working);
                    followed.working = false;
                    if worked.is_some_and(|since| now - since >= WORTH_TELLING) {
                        ended.push(key);
                    }
                }
            }
        }
        let running = |key: &Key| {
            sessions
                .iter()
                .any(|s| s.agent == key.0 && s.session_id == key.1)
        };
        self.followed.retain(|key, followed| {
            running(key) || followed.told.is_some_and(|told| now - told < SAME_END)
        });
        self.unseen.retain(|(key, at)| {
            now - *at < NEWS_LASTS
                && sessions.iter().any(|s| {
                    s.agent == key.0
                        && s.session_id == key.1
                        // The list can be a moment behind the hook that told.
                        && (s.state == SessionState::Idle || now - *at < SAME_END)
                })
        });
        ended.retain(|key| self.tell(key, now));
        ended
    }

    /// Marks an end as told. False when it was told a moment ago.
    pub fn tell(&mut self, key: &Key, now: Instant) -> bool {
        let followed = self.followed.entry(key.clone()).or_default();
        if followed.told.is_some_and(|told| now - told < SAME_END) {
            return false;
        }
        followed.told = Some(now);
        followed.since = None;
        self.unseen.retain(|(unseen, _)| unseen != key);
        self.unseen.push((key.clone(), now));
        true
    }

    pub fn unseen(&self) -> Vec<Key> {
        self.unseen.iter().map(|(key, _)| key.clone()).collect()
    }

    /// The list was opened: everything in it has been looked at.
    pub fn look(&mut self) -> Vec<Key> {
        self.unseen.drain(..).map(|(key, _)| key).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::sessions::Sessions;

    fn list(state: SessionState) -> Vec<SessionInfo> {
        let registry = Sessions::new();
        registry.touch(
            "claude-code",
            "s",
            "/p",
            &Default::default(),
            Some(state),
            chrono::Utc::now(),
        );
        registry.list()
    }

    fn key() -> Key {
        ("claude-code".into(), "s".into())
    }

    fn after(start: Instant, seconds: u64) -> Instant {
        start + Duration::from_secs(seconds)
    }

    #[test]
    fn the_end_of_real_work_is_told_once() {
        let (mut finishes, t) = (Finishes::default(), Instant::now());
        assert!(finishes.follow(&list(SessionState::Working), t).is_empty());
        assert!(finishes
            .follow(&list(SessionState::Working), after(t, 30))
            .is_empty());
        assert_eq!(
            finishes.follow(&list(SessionState::Idle), after(t, 40)),
            [key()]
        );
        assert!(finishes
            .follow(&list(SessionState::Idle), after(t, 43))
            .is_empty());
        assert_eq!(finishes.unseen(), [key()]);
    }

    #[test]
    fn a_quick_reply_and_a_session_found_idle_say_nothing() {
        let (mut finishes, t) = (Finishes::default(), Instant::now());
        assert!(finishes.follow(&list(SessionState::Idle), t).is_empty());
        finishes.follow(&list(SessionState::Working), after(t, 1));
        assert!(finishes
            .follow(&list(SessionState::Idle), after(t, 9))
            .is_empty());
        assert!(finishes.unseen().is_empty());
    }

    #[test]
    fn a_question_in_the_middle_is_not_the_end() {
        let (mut finishes, t) = (Finishes::default(), Instant::now());
        finishes.follow(&list(SessionState::Working), t);
        assert!(finishes
            .follow(&list(SessionState::Waiting), after(t, 20))
            .is_empty());
        // Answered: it goes on, and its end counts from the beginning.
        finishes.follow(&list(SessionState::Working), after(t, 25));
        assert_eq!(
            finishes
                .follow(&list(SessionState::Idle), after(t, 30))
                .len(),
            1
        );
    }

    #[test]
    fn a_hook_and_the_list_do_not_both_tell() {
        let (mut finishes, t) = (Finishes::default(), Instant::now());
        finishes.follow(&list(SessionState::Working), t);
        assert!(finishes.tell(&key(), after(t, 60)));
        assert!(!finishes.tell(&key(), after(t, 61)));
        // The list is a moment behind the hook.
        finishes.follow(&list(SessionState::Working), after(t, 62));
        assert!(finishes
            .follow(&list(SessionState::Idle), after(t, 65))
            .is_empty());
        assert_eq!(finishes.unseen(), [key()]);
    }

    #[test]
    fn news_ends_when_looked_at_resumed_gone_or_old() {
        let told = |t| {
            let mut finishes = Finishes::default();
            finishes.follow(&list(SessionState::Idle), t);
            finishes.tell(&key(), t);
            finishes
        };
        let t = Instant::now();
        let mut looked = told(t);
        assert_eq!(looked.look(), [key()]);
        assert!(looked.unseen().is_empty());
        for (sessions, seconds) in [
            (list(SessionState::Working), 60),
            (vec![], 60),
            (list(SessionState::Idle), 31 * 60),
        ] {
            let mut finishes = told(t);
            finishes.follow(&sessions, after(t, seconds));
            assert!(finishes.unseen().is_empty());
        }
    }
}
