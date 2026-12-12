//! One lock per game folder for MCP tools that write inside it.
//!
//! The server answers long tool calls on worker threads, so a model naturally issues `check`, `test` and
//! `screenshot` together. Those tools write `dist/`, `tests/snapshots/` and `screenshots/`: without a lock two
//! writers corrupt each other's output. Read-only tools never wait, and neither does a call on another game.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};
use std::time::Duration;

use crate::util::ChildBudget;

/// Tools that only read the game folder. Everything else with a `path` argument takes that folder's lock.
const READ_ONLY: &[&str] = &["spark_api", "spark_guide", "spark_inspect", "spark_diagnose"];

struct Entry {
    busy: bool,
}

/// One lock slot: the busy flag and the condvar its waiters sleep on.
type SlotState = (Mutex<Entry>, Condvar);
type Slot = Arc<SlotState>;

/// The per-folder lock table, one slot per game folder.
type Table = Mutex<HashMap<PathBuf, Weak<SlotState>>>;

/// The per-folder lock table. A slot is created on first use and reused after that.
#[derive(Default)]
pub struct KeyedLocks {
    table: Table,
}

impl KeyedLocks {
    fn slot(&self, key: &Path) -> Slot {
        let mut table = self.table.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(slot) = table.get(key).and_then(Weak::upgrade) {
            return slot;
        }
        table.retain(|_, slot| slot.strong_count() > 0);
        let slot = Arc::new((Mutex::new(Entry { busy: false }), Condvar::new()));
        table.insert(key.to_path_buf(), Arc::downgrade(&slot));
        slot
    }

    /// Waits until nobody else holds `key`, then takes it.
    fn hold(&self, key: PathBuf, budget: Option<&ChildBudget>) -> Option<Held> {
        let slot = self.slot(&key);
        let mut entry = slot.0.lock().unwrap_or_else(|e| e.into_inner());
        while entry.busy {
            if budget.is_some_and(ChildBudget::interrupted) {
                return None;
            }
            if let Some(budget) = budget {
                let delay = budget.remaining().min(Duration::from_millis(50));
                let (next, _) = slot.1.wait_timeout(entry, delay).unwrap_or_else(|e| e.into_inner());
                entry = next;
            } else {
                entry = slot.1.wait(entry).unwrap_or_else(|e| e.into_inner());
            }
        }
        entry.busy = true;
        drop(entry);
        Some(Held(slot))
    }
}

/// A held folder lock, released on drop.
pub struct Held(Arc<(Mutex<Entry>, Condvar)>);

impl Drop for Held {
    fn drop(&mut self) {
        let (lock, wake) = &*self.0;
        let mut entry = lock.lock().unwrap_or_else(|e| e.into_inner());
        entry.busy = false;
        drop(entry);
        wake.notify_one();
    }
}

fn registry() -> &'static KeyedLocks {
    static REGISTRY: OnceLock<KeyedLocks> = OnceLock::new();
    REGISTRY.get_or_init(KeyedLocks::default)
}

/// The folder a tool will write into, or `None` when the tool has nothing to protect.
fn key(name: &str, args: &serde_json::Value) -> Option<PathBuf> {
    if READ_ONLY.contains(&name) {
        return None;
    }
    // Canonicalize what exists so `./game` and `game` share one lock; `spark new` targets a folder that does not
    // exist yet, and that path is still a key.
    let given = PathBuf::from(args.get("path")?.as_str()?);
    Some(given.canonicalize().unwrap_or(given))
}

/// Take the folder lock for a mutating tool call, if the call has one.
pub fn hold(name: &str, args: &serde_json::Value, budget: Option<&ChildBudget>) -> Option<Held> {
    key(name, args).and_then(|k| registry().hold(k, budget))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn interrupted_waiters_do_not_take_the_folder_lock() {
        let locks = KeyedLocks::default();
        let path = PathBuf::from("game");
        let first = locks.hold(path.clone(), None).unwrap();
        let cancelled = ChildBudget::new(Duration::from_secs(300));
        cancelled.cancel();
        assert!(locks.hold(path.clone(), Some(&cancelled)).is_none());
        assert!(locks.hold(path.clone(), Some(&ChildBudget::new(Duration::ZERO))).is_none());
        drop(first);
        assert!(locks.hold(path, None).is_some());
    }

    #[test]
    fn two_writers_of_one_folder_are_serialized() {
        let locks = Arc::new(KeyedLocks::default());
        let first = locks.hold(PathBuf::from("game"), None).unwrap();
        let other = Arc::clone(&locks);
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let _held = other.hold(PathBuf::from("game"), None).unwrap();
            tx.send(()).unwrap();
        });
        assert!(rx.recv_timeout(Duration::from_millis(120)).is_err(), "a second writer must wait for the first one to finish");
        drop(first);
        rx.recv_timeout(Duration::from_secs(5)).expect("the released lock must wake the waiter");
        worker.join().unwrap();
    }

    #[test]
    fn read_only_tools_and_other_folders_do_not_take_the_lock() {
        assert!(key("spark_api", &serde_json::json!({ "path": "game" })).is_none());
        assert!(key("spark_guide", &serde_json::json!({})).is_none());
        assert!(key("spark_test", &serde_json::json!({ "path": "game" })).is_some());
        assert!(key("spark_test", &serde_json::json!({ "filter": "x" })).is_none(), "no path, nothing to protect");

        let locks = Arc::new(KeyedLocks::default());
        let _one = locks.hold(PathBuf::from("game"), None).unwrap();
        // A different folder is a different key, so this returns without waiting.
        let _two = locks.hold(PathBuf::from("other"), None).unwrap();
    }
}
