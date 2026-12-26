//! The shelf: files dropped on the notch wait there until they are dragged
//! into another app. It remembers where a file is and never moves or changes
//! it. Only what sits in a temporary folder, which may be gone in a minute (a
//! screenshot's thumbnail, say), is copied to Samlu's own folder first.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// More than this is a folder's job.
const CAPACITY: usize = 30;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShelfItem {
    pub id: String,
    pub path: PathBuf,
}

/// An item as the page shows it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShelfView {
    id: String,
    name: String,
    /// For its picture.
    path: String,
    folder: bool,
}

pub struct Shelf {
    list: PathBuf,
    /// Copies of temporary files.
    kept: PathBuf,
    items: Mutex<Vec<ShelfItem>>,
}

fn is_gone(path: &Path) -> bool {
    // A folder Samlu may not look into is not a missing file.
    matches!(path.symlink_metadata(), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
}

fn is_temporary(path: &Path) -> bool {
    let places = [std::env::temp_dir(), "/tmp".into(), "/var/folders".into()];
    places.iter().any(|place| {
        path.starts_with(place)
            || place
                .canonicalize()
                .is_ok_and(|place| path.starts_with(place))
    })
}

fn new_id() -> String {
    format!("{:016x}", rand::random::<u64>())
}

impl Shelf {
    pub fn load(app_data_dir: &Path) -> Self {
        let list = app_data_dir.join("shelf.json");
        let items: Vec<ShelfItem> = std::fs::read_to_string(&list)
            .ok()
            .and_then(|contents| serde_json::from_str(&contents).ok())
            .unwrap_or_default();
        let shelf = Self {
            list,
            kept: app_data_dir.join("shelf"),
            items: Mutex::new(items),
        };
        shelf.sweep();
        shelf
    }

    /// Deletes copies nothing on the shelf refers to. Done only at launch: an
    /// app that was just given one may still be reading it.
    fn sweep(&self) {
        let items = self.lock().clone();
        for entry in std::fs::read_dir(&self.kept)
            .into_iter()
            .flatten()
            .flatten()
        {
            let folder = entry.path();
            if !items.iter().any(|item| item.path.starts_with(&folder)) {
                let _ = std::fs::remove_dir_all(folder);
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<ShelfItem>> {
        self.items.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Puts files on the shelf. One already there is not added twice. Returns
    /// how many didn't fit or couldn't be kept.
    pub fn add(&self, paths: Vec<PathBuf>) -> usize {
        let mut left_out = 0;
        for path in paths {
            if self.lock().iter().any(|item| item.path == path) {
                continue;
            }
            if self.lock().len() >= CAPACITY {
                left_out += 1;
                continue;
            }
            match self.keep(path) {
                Some(item) => self.lock().push(item),
                None => left_out += 1,
            }
        }
        self.save();
        left_out
    }

    fn keep(&self, path: PathBuf) -> Option<ShelfItem> {
        let id = new_id();
        // Samlu's own copy, coming back.
        if path.starts_with(&self.kept) || !path.is_file() || !is_temporary(&path) {
            return (!is_gone(&path)).then_some(ShelfItem { id, path });
        }
        let folder = self.kept.join(&id);
        std::fs::create_dir_all(&folder).ok()?;
        let copy = folder.join(path.file_name()?);
        std::fs::copy(&path, &copy).ok()?;
        Some(ShelfItem { id, path: copy })
    }

    /// What is on the shelf now; files deleted meanwhile drop off.
    pub fn items(&self) -> Vec<ShelfItem> {
        let mut items = self.lock();
        let before = items.len();
        items.retain(|item| !is_gone(&item.path));
        let now = items.clone();
        drop(items);
        if now.len() != before {
            self.save();
        }
        now
    }

    pub fn views(&self) -> Vec<ShelfView> {
        self.items()
            .into_iter()
            .map(|item| ShelfView {
                name: item
                    .path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                folder: item.path.is_dir(),
                path: item.path.to_string_lossy().into_owned(),
                id: item.id,
            })
            .collect()
    }

    /// The files behind `ids`, in the shelf's order.
    pub fn paths(&self, ids: &[String]) -> Vec<PathBuf> {
        self.items()
            .into_iter()
            .filter(|item| ids.contains(&item.id))
            .map(|item| item.path)
            .collect()
    }

    /// Takes items off the shelf. The files themselves are left alone.
    pub fn remove(&self, ids: &[String]) {
        self.lock().retain(|item| !ids.contains(&item.id));
        self.save();
    }

    fn save(&self) {
        let json = serde_json::to_string_pretty(&*self.lock());
        if let (Ok(json), Some(parent)) = (json, self.list.parent()) {
            let _ = std::fs::create_dir_all(parent);
            if let Err(error) = std::fs::write(&self.list, json) {
                log::warn!("couldn't save the shelf: {error}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Under the build folder, because the temporary one is treated apart.
    fn folder(name: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/shelf-tests")
            .join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn file(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, name).unwrap();
        path
    }

    #[test]
    fn files_stay_until_taken_and_survive_a_restart() {
        let dir = folder("stay");
        let (one, two) = (file(&dir, "one.txt"), file(&dir, "two.txt"));
        let shelf = Shelf::load(&dir);
        assert_eq!(shelf.add(vec![one.clone(), two.clone(), one.clone()]), 0);
        let again = Shelf::load(&dir);
        let items = again.items();
        assert_eq!(items.len(), 2);
        again.remove(&[items[0].id.clone()]);
        assert_eq!(again.items()[0].path, two);
        // Taken off the shelf, not deleted.
        assert!(one.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_deleted_file_drops_off() {
        let dir = folder("gone");
        let one = file(&dir, "one.txt");
        let shelf = Shelf::load(&dir);
        shelf.add(vec![one.clone()]);
        std::fs::remove_file(one).unwrap();
        assert!(shelf.items().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_temporary_file_is_copied_and_its_copy_swept_later() {
        let dir = folder("temporary");
        let shot = std::env::temp_dir().join(format!("samlu-shot-{}.png", std::process::id()));
        std::fs::write(&shot, "shot").unwrap();
        let shelf = Shelf::load(&dir);
        shelf.add(vec![shot.clone()]);
        std::fs::remove_file(&shot).unwrap();
        let item = shelf.items().remove(0);
        assert_eq!(std::fs::read_to_string(&item.path).unwrap(), "shot");
        shelf.remove(&[item.id]);
        assert!(item.path.exists(), "whoever took it may still be reading");
        Shelf::load(&dir);
        assert!(!item.path.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_full_shelf_says_what_it_left_out() {
        let dir = folder("full");
        let files = (0..CAPACITY + 2).map(|n| file(&dir, &format!("{n}.txt")));
        assert_eq!(Shelf::load(&dir).add(files.collect()), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
