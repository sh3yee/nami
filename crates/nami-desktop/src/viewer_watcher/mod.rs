//! Lightweight background workspace directory watcher powered by `lume-backend::fs`.
//!
//! Uses a single sleeping worker thread that blocks indefinitely when no workspace
//! is open, and wakes the main UI thread via callback only when the workspace file
//! tree or file stamps actually change.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use lume_backend::fs::{self, Kind, Stamp};

use super::viewer_storage::is_supported_file;

const POLL_INTERVAL: Duration = Duration::from_millis(850);
const MAX_SCAN_ENTRIES: usize = 600;
const MAX_SCAN_DEPTH: usize = 8;

type EntryStamp = (PathBuf, bool, u64, Option<Stamp>);

enum WatcherCommand {
    Watch(Option<PathBuf>),
    Stop,
}

/// Handle to the background workspace file watcher thread.
pub(crate) struct WorkspaceWatcher {
    tx: Option<mpsc::Sender<WatcherCommand>>,
}

impl WorkspaceWatcher {
    /// Spawns the watcher thread; `on_change` is invoked whenever watched entries change.
    pub fn new(on_change: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel::<WatcherCommand>();
        let spawned = thread::Builder::new()
            .name("lume-workspace-watcher".into())
            .spawn(move || watcher_loop(rx, on_change));
        Self {
            tx: spawned.ok().map(|_| tx),
        }
    }

    /// Updates the watched workspace directory (`None` pauses watching with zero wakeups).
    pub fn watch(&self, root: Option<PathBuf>) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(WatcherCommand::Watch(root));
        }
    }
}

impl Drop for WorkspaceWatcher {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(WatcherCommand::Stop);
        }
    }
}

fn watcher_loop(rx: mpsc::Receiver<WatcherCommand>, on_change: impl Fn()) {
    let mut current_root: Option<PathBuf> = None;
    let mut baseline: Vec<EntryStamp> = Vec::new();

    loop {
        let cmd = match &current_root {
            None => match rx.recv() {
                Ok(cmd) => Some(cmd),
                Err(_) => break,
            },
            Some(_) => match rx.recv_timeout(POLL_INTERVAL) {
                Ok(cmd) => Some(cmd),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            },
        };

        if let Some(command) = cmd {
            match command {
                WatcherCommand::Stop => break,
                WatcherCommand::Watch(next_root) => {
                    if next_root != current_root {
                        current_root = next_root;
                        baseline = current_root
                            .as_deref()
                            .map(scan_workspace_snapshot)
                            .unwrap_or_default();
                    }
                    continue;
                }
            }
        }

        if let Some(root) = current_root.as_deref() {
            let latest = scan_workspace_snapshot(root);
            if latest != baseline {
                baseline = latest;
                on_change();
            }
        }
    }
}

fn scan_workspace_snapshot(root: &Path) -> Vec<EntryStamp> {
    let mut out = Vec::new();
    let mut budget = MAX_SCAN_ENTRIES;
    walk_snapshot(root, 0, &mut budget, &mut out);
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn walk_snapshot(dir: &Path, depth: usize, budget: &mut usize, out: &mut Vec<EntryStamp>) {
    if *budget == 0 || depth > MAX_SCAN_DEPTH {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        if *budget == 0 {
            break;
        }
        let name = entry.name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        match entry.kind {
            Kind::Dir => {
                if matches!(name.as_ref(), "target" | "node_modules" | "dist" | "build") {
                    continue;
                }
                *budget -= 1;
                out.push((path.clone(), true, 0, None));
                subdirs.push(path);
            }
            Kind::File if is_supported_file(&path) => {
                *budget -= 1;
                let (len, modified) = fs::metadata(&path)
                    .ok()
                    .map_or((0, None), |m| (m.len, m.modified));
                out.push((path, false, len, modified));
            }
            _ => {}
        }
    }
    for sub in subdirs {
        walk_snapshot(&sub, depth + 1, budget, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watcher_notifies_on_file_creation_and_deletion_without_spurious_events() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (tx, rx) = mpsc::channel::<()>();
        let watcher = WorkspaceWatcher::new(move || {
            let _ = tx.send(());
        });
        watcher.watch(Some(dir.path().to_path_buf()));

        // Baseline scan should not trigger a change notification while directory is idle.
        assert!(rx.recv_timeout(Duration::from_millis(250)).is_err());

        // Creating a supported Markdown file triggers a notification.
        let file = dir.path().join("auto_detected.md");
        std::fs::write(&file, "# Watch Test\n").expect("write");
        assert!(rx.recv_timeout(Duration::from_secs(3)).is_ok());

        // Deleting the file triggers another notification.
        std::fs::remove_file(&file).expect("remove");
        assert!(rx.recv_timeout(Duration::from_secs(3)).is_ok());
    }
}
