use crate::settings::AppConfig;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Manager};
use tauri_plugin_clipboard_manager::ClipboardExt;

const CAPACITY: usize = 40;

#[derive(Clone, Serialize, Deserialize)]
pub struct ClipboardItem {
    pub id: String,
    /// The text, or the names of the files.
    pub text: String,
    /// Set when files were copied rather than text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<PathBuf>,
    pub timestamp: DateTime<Utc>,
}

pub struct ClipboardHistory {
    path: PathBuf,
    items: Mutex<VecDeque<ClipboardItem>>,
}

impl ClipboardHistory {
    pub fn load(app_data_dir: &Path) -> Self {
        let path = app_data_dir.join("clipboard-history.json");
        let items = std::fs::read_to_string(&path)
            .ok()
            .and_then(|contents| serde_json::from_str(&contents).ok())
            .unwrap_or_default();
        Self {
            path,
            items: Mutex::new(items),
        }
    }

    /// Everything remembered, files included, newest first.
    pub fn recent(&self) -> Vec<ClipboardItem> {
        self.items.lock().unwrap().iter().cloned().collect()
    }

    pub fn find(&self, id: &str) -> Option<ClipboardItem> {
        let items = self.items.lock().unwrap();
        items.iter().find(|item| item.id == id).cloned()
    }

    /// Copied text, for the launcher.
    pub fn search(&self, query: &str, limit: usize) -> Vec<ClipboardItem> {
        let query = query.to_lowercase();
        self.items
            .lock()
            .unwrap()
            .iter()
            .filter(|item| item.files.is_empty())
            .filter(|item| query.is_empty() || item.text.to_lowercase().contains(&query))
            .take(limit)
            .cloned()
            .collect()
    }

    pub fn record(&self, text: String) {
        let text = text.trim().to_string();
        if text.is_empty() || text.chars().count() > 10_000 {
            return;
        }
        self.remember(text, Vec::new());
    }

    pub fn record_files(&self, files: Vec<PathBuf>) {
        let names: Vec<_> = files
            .iter()
            .filter_map(|path| path.file_name())
            .map(|name| name.to_string_lossy())
            .collect();
        if !names.is_empty() {
            self.remember(names.join(", "), files);
        }
    }

    fn remember(&self, text: String, files: Vec<PathBuf>) {
        let same = |item: &ClipboardItem| item.text == text && item.files == files;
        let mut items = self.items.lock().unwrap();
        if items.front().is_some_and(same) {
            return;
        }
        items.retain(|item| !same(item));
        items.push_front(ClipboardItem {
            id: format!(
                "{:x}",
                chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
            ),
            text,
            files,
            timestamp: Utc::now(),
        });
        while items.len() > CAPACITY {
            items.pop_back();
        }
        drop(items);
        self.save();
    }

    pub fn clear(&self) {
        self.items.lock().unwrap().clear();
        self.save();
    }

    fn save(&self) {
        let items = self.items.lock().unwrap();
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&*items) {
            let _ = std::fs::write(&self.path, json);
        }
    }
}

pub fn start_monitor(app: AppHandle, history: Arc<ClipboardHistory>) {
    std::thread::spawn(move || {
        let mut previous = String::new();
        let mut seen = None;
        loop {
            std::thread::sleep(Duration::from_millis(1200));
            if !app
                .state::<Arc<AppConfig>>()
                .preferences()
                .clipboard_history_enabled
            {
                continue;
            }
            if let Some((count, secret)) = crate::platform::clipboard_look() {
                if seen.replace(count) == Some(count) {
                    continue;
                }
                // A password manager's copy is never remembered.
                if secret {
                    continue;
                }
                let files = crate::platform::clipboard_files();
                if !files.is_empty() {
                    previous.clear();
                    history.record_files(files);
                    continue;
                }
            }
            if let Ok(text) = app.clipboard().read_text() {
                if text != previous {
                    previous = text.clone();
                    history.record(text);
                }
            }
        }
    });
}

#[tauri::command]
pub fn clear_clipboard_history(history: tauri::State<'_, Arc<ClipboardHistory>>) {
    history.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn history(name: &str) -> ClipboardHistory {
        let dir = std::env::temp_dir().join(format!("samlu-clips-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        ClipboardHistory::load(&dir)
    }

    #[test]
    fn files_are_remembered_but_not_offered_as_text() {
        let history = history("files");
        history.record("hello".into());
        history.record_files(vec!["/a/One.pdf".into(), "/b/Two.png".into()]);
        let recent = history.recent();
        assert_eq!(recent[0].text, "One.pdf, Two.png");
        assert_eq!(recent[0].files.len(), 2);
        assert!(history.search("one", 9).is_empty());
        assert_eq!(history.search("", 9).len(), 1);
    }

    #[test]
    fn copying_again_moves_it_to_the_front() {
        let history = history("again");
        for text in ["a", "b", "a"] {
            history.record(text.into());
        }
        let texts: Vec<_> = history.recent().into_iter().map(|item| item.text).collect();
        assert_eq!(texts, ["a", "b"]);
    }

    #[test]
    fn a_history_from_before_files_still_loads() {
        let old = r#"[{"id":"1","text":"x","timestamp":"2026-01-01T00:00:00Z"}]"#;
        let items: VecDeque<ClipboardItem> = serde_json::from_str(old).unwrap();
        assert!(items[0].files.is_empty());
    }
}
