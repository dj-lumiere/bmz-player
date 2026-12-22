//! Live reload of the skins in use: a background thread polls the folders of the
//! configured skins and reports the folders whose files changed, after a burst of
//! writes has settled.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

use crate::ui::SkinReloadRequest;

/// How often the watched folders are scanned.
pub(crate) const POLL_INTERVAL: Duration = Duration::from_millis(500);
/// A change is reported once no further change was seen for this long.
pub(crate) const QUIET_PERIOD: Duration = Duration::from_millis(400);
/// Files that keep changing still reload after this long.
pub(crate) const MAX_WAIT: Duration = Duration::from_secs(3);
/// A folder with more files than this is only partly watched.
const MAX_FILES_PER_ROOT: usize = 20_000;

/// Collects changed skin folders and releases them once the writes have settled.
#[derive(Debug, Default)]
pub(crate) struct ChangeDebouncer {
    pending: BTreeSet<PathBuf>,
    first_change: Option<Instant>,
    last_change: Option<Instant>,
}

impl ChangeDebouncer {
    pub(crate) fn note(&mut self, roots: impl IntoIterator<Item = PathBuf>, now: Instant) {
        let before = self.pending.len();
        self.pending.extend(roots);
        if self.pending.len() == before && self.first_change.is_none() {
            return;
        }
        self.first_change.get_or_insert(now);
        self.last_change = Some(now);
    }

    pub(crate) fn take_ready(&mut self, now: Instant) -> Option<BTreeSet<PathBuf>> {
        let (first, last) = (self.first_change?, self.last_change?);
        let quiet = now.saturating_duration_since(last) >= QUIET_PERIOD;
        let overdue = now.saturating_duration_since(first) >= MAX_WAIT;
        if !quiet && !overdue {
            return None;
        }
        self.first_change = None;
        self.last_change = None;
        Some(std::mem::take(&mut self.pending))
    }

    #[cfg(test)]
    fn is_idle(&self) -> bool {
        self.pending.is_empty() && self.first_change.is_none()
    }
}

/// The folder that holds a whole skin: the first folder below a skin library, or
/// the folder of the file when it lies outside every library.
pub(crate) fn skin_root_for(path: &Path, library_roots: &[PathBuf]) -> PathBuf {
    for library in library_roots {
        if let Ok(relative) = path.strip_prefix(library) {
            let mut components = relative.components();
            if let (Some(first), Some(_)) = (components.next(), components.next()) {
                return library.join(first);
            }
        }
    }
    path.parent().map_or_else(|| path.to_path_buf(), Path::to_path_buf)
}

/// Editor backups and lock files never trigger a reload.
fn is_ignored_file(name: &str) -> bool {
    name.starts_with('.')
        || name.starts_with('~')
        || name.ends_with('~')
        || [".swp", ".swx", ".tmp", ".bak", ".crdownload", ".part"]
            .iter()
            .any(|suffix| name.to_ascii_lowercase().ends_with(suffix))
}

type FileStamps = HashMap<PathBuf, (Option<SystemTime>, u64)>;

fn scan_root(root: &Path) -> FileStamps {
    let mut stamps = FileStamps::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            if stamps.len() >= MAX_FILES_PER_ROOT {
                return stamps;
            }
            let name = entry.file_name();
            if is_ignored_file(&name.to_string_lossy()) {
                continue;
            }
            // DirEntry metadata needs no extra system call on Windows.
            let Ok(metadata) = entry.metadata() else { continue };
            if metadata.is_dir() {
                stack.push(entry.path());
            } else {
                stamps.insert(entry.path(), (metadata.modified().ok(), metadata.len()));
            }
        }
    }
    stamps
}

/// Scans the watched folders and tells which ones changed since the last scan.
#[derive(Default)]
pub(crate) struct FolderScanner {
    roots: HashMap<PathBuf, FileStamps>,
}

impl FolderScanner {
    pub(crate) fn set_roots(&mut self, roots: &[PathBuf]) {
        self.roots.retain(|root, _| roots.contains(root));
        for root in roots {
            // A new folder starts from its current files and reports nothing.
            self.roots.entry(root.clone()).or_insert_with(|| scan_root(root));
        }
    }

    pub(crate) fn scan(&mut self) -> Vec<PathBuf> {
        let mut changed = Vec::new();
        for (root, stamps) in &mut self.roots {
            let fresh = scan_root(root);
            if fresh != *stamps {
                changed.push(root.clone());
                *stamps = fresh;
            }
        }
        changed.sort();
        changed
    }
}

/// The background thread that polls the folders of the skins in use.
pub(crate) struct SkinFolderWatcher {
    roots_tx: mpsc::Sender<Vec<PathBuf>>,
    changes_rx: mpsc::Receiver<BTreeSet<PathBuf>>,
    watched: Vec<PathBuf>,
}

impl SkinFolderWatcher {
    /// `wake` runs on the watcher thread after it queued a change.
    pub(crate) fn spawn(wake: impl Fn() + Send + 'static) -> Option<Self> {
        let (roots_tx, roots_rx) = mpsc::channel::<Vec<PathBuf>>();
        let (changes_tx, changes_rx) = mpsc::channel();
        let spawned =
            std::thread::Builder::new().name("bmz-skin-watch".to_string()).spawn(move || {
                let mut scanner = FolderScanner::default();
                let mut debouncer = ChangeDebouncer::default();
                loop {
                    let mut latest = None;
                    loop {
                        match roots_rx.try_recv() {
                            Ok(roots) => latest = Some(roots),
                            Err(mpsc::TryRecvError::Empty) => break,
                            Err(mpsc::TryRecvError::Disconnected) => return,
                        }
                    }
                    if let Some(roots) = latest {
                        scanner.set_roots(&roots);
                    }
                    let changed = scanner.scan();
                    let now = Instant::now();
                    if !changed.is_empty() {
                        tracing::debug!(?changed, "skin files changed");
                        debouncer.note(changed, now);
                    }
                    if let Some(ready) = debouncer.take_ready(now) {
                        if changes_tx.send(ready).is_err() {
                            return;
                        }
                        wake();
                    }
                    std::thread::sleep(POLL_INTERVAL);
                }
            });
        match spawned {
            Ok(_) => Some(Self { roots_tx, changes_rx, watched: Vec::new() }),
            Err(error) => {
                tracing::warn!(%error, "could not start the skin folder watcher");
                None
            }
        }
    }

    pub(crate) fn set_roots(&mut self, mut roots: Vec<PathBuf>) {
        roots.sort();
        roots.dedup();
        if roots != self.watched {
            tracing::debug!(?roots, "watching skin folders");
            self.watched.clone_from(&roots);
            let _ = self.roots_tx.send(roots);
        }
    }

    pub(crate) fn take_changes(&self) -> Option<BTreeSet<PathBuf>> {
        let mut changed: Option<BTreeSet<PathBuf>> = None;
        while let Ok(roots) = self.changes_rx.try_recv() {
            changed.get_or_insert_default().extend(roots);
        }
        changed
    }
}

/// One configured skin: its folder and the reload flag it sets.
#[derive(Debug, Clone)]
pub(crate) struct WatchedSkin {
    pub(crate) root: PathBuf,
    pub(crate) reload: SkinReloadRequest,
}

/// The reload that covers every configured skin whose folder changed.
pub(crate) fn reload_request_for_changes(
    skins: &[WatchedSkin],
    changed: &BTreeSet<PathBuf>,
) -> SkinReloadRequest {
    let mut request = SkinReloadRequest::default();
    for skin in skins.iter().filter(|skin| changed.contains(&skin.root)) {
        request.union(skin.reload);
    }
    request
}

/// What the current screen allows of a skin reload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HotReloadScene {
    /// Select, Result and the other screens reload right away.
    Idle,
    /// The Play skin is loading for the coming play: only the Play part waits.
    Decide,
    /// Nothing reloads while a play runs.
    Play,
}

/// Splits a reload into the part to apply now and the part that waits.
pub(crate) fn split_hot_reload(
    scene: HotReloadScene,
    request: SkinReloadRequest,
) -> (SkinReloadRequest, SkinReloadRequest) {
    match scene {
        HotReloadScene::Idle => (request, SkinReloadRequest::default()),
        HotReloadScene::Play => (SkinReloadRequest::default(), request),
        HotReloadScene::Decide => {
            let now = SkinReloadRequest {
                select: request.select,
                decide: request.decide,
                result: request.result,
                course_result: request.course_result,
                ..Default::default()
            };
            let later = SkinReloadRequest {
                select: false,
                decide: false,
                result: false,
                course_result: false,
                ..request
            };
            (now, later)
        }
    }
}

/// The app side state of live skin reload.
#[derive(Default)]
pub(crate) struct SkinHotReload {
    pub(crate) watcher: Option<SkinFolderWatcher>,
    /// Slot paths the watched folders were computed from.
    pub(crate) watched_paths: Vec<String>,
    pub(crate) skins: Vec<WatchedSkin>,
    /// Reload parts that wait for the play to end.
    pub(crate) deferred: SkinReloadRequest,
    /// Screens whose next installed skin came from a file change, for the toast.
    pub(crate) awaiting_result: Vec<crate::skin_loader::SkinKind>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn a_burst_of_writes_reloads_once_after_it_settles() {
        let start = Instant::now();
        let mut debouncer = ChangeDebouncer::default();
        debouncer.note([PathBuf::from("skins/a")], start);
        assert_eq!(debouncer.take_ready(at(start, 100)), None);
        debouncer.note([PathBuf::from("skins/a")], at(start, 200));
        debouncer.note([PathBuf::from("skins/b")], at(start, 300));
        assert_eq!(debouncer.take_ready(at(start, 600)), None);
        let ready = debouncer.take_ready(at(start, 700)).unwrap();
        assert_eq!(ready, BTreeSet::from([PathBuf::from("skins/a"), PathBuf::from("skins/b")]));
        assert!(debouncer.is_idle());
        assert_eq!(debouncer.take_ready(at(start, 2000)), None);
    }

    #[test]
    fn files_that_keep_changing_still_reload_after_the_longest_wait() {
        let start = Instant::now();
        let mut debouncer = ChangeDebouncer::default();
        debouncer.note([PathBuf::from("skins/a")], start);
        let mut now = 0;
        while now < 2900 {
            now += 250;
            debouncer.note([PathBuf::from("skins/a")], at(start, now));
            if now < 3000 {
                assert_eq!(debouncer.take_ready(at(start, now)), None, "{now}");
            }
        }
        debouncer.note([PathBuf::from("skins/a")], at(start, 3000));
        assert!(debouncer.take_ready(at(start, 3000)).is_some());
    }

    #[test]
    fn no_change_never_reloads() {
        let start = Instant::now();
        let mut debouncer = ChangeDebouncer::default();
        debouncer.note(std::iter::empty(), start);
        debouncer.note(std::iter::empty(), at(start, 10));
        assert_eq!(debouncer.take_ready(at(start, 10_000)), None);
    }

    #[test]
    fn the_skin_folder_is_the_first_folder_below_a_library() {
        let libraries = [PathBuf::from("/data/skins"), PathBuf::from("/res/skins")];
        assert_eq!(
            skin_root_for(Path::new("/data/skins/Social Dark/lua/select.luaskin"), &libraries),
            PathBuf::from("/data/skins/Social Dark")
        );
        assert_eq!(
            skin_root_for(Path::new("/res/skins/default/play7.json"), &libraries),
            PathBuf::from("/res/skins/default")
        );
        assert_eq!(
            skin_root_for(Path::new("/elsewhere/mine/select.json"), &libraries),
            PathBuf::from("/elsewhere/mine")
        );
    }

    #[test]
    fn only_skins_in_changed_folders_reload() {
        let skins = [
            WatchedSkin {
                root: "skins/a".into(),
                reload: SkinReloadRequest { select: true, ..Default::default() },
            },
            WatchedSkin {
                root: "skins/b".into(),
                reload: SkinReloadRequest { play7: true, ..Default::default() },
            },
            WatchedSkin {
                root: "skins/a".into(),
                reload: SkinReloadRequest { result: true, ..Default::default() },
            },
        ];
        let request = reload_request_for_changes(&skins, &BTreeSet::from(["skins/a".into()]));
        assert_eq!(request, SkinReloadRequest { select: true, result: true, ..Default::default() });
        let none = reload_request_for_changes(&skins, &BTreeSet::from(["skins/c".into()]));
        assert!(!none.any());
    }

    #[test]
    fn a_play_waits_and_decide_holds_back_only_the_play_skin() {
        let request = SkinReloadRequest { select: true, play7: true, ..Default::default() };
        assert_eq!(
            split_hot_reload(HotReloadScene::Idle, request),
            (request, SkinReloadRequest::default())
        );
        assert_eq!(
            split_hot_reload(HotReloadScene::Play, request),
            (SkinReloadRequest::default(), request)
        );
        assert_eq!(
            split_hot_reload(HotReloadScene::Decide, request),
            (
                SkinReloadRequest { select: true, ..Default::default() },
                SkinReloadRequest { play7: true, ..Default::default() }
            )
        );
    }

    #[test]
    fn the_scanner_reports_edited_added_and_removed_files_but_not_editor_backups() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("skin");
        std::fs::create_dir_all(root.join("lua")).unwrap();
        std::fs::write(root.join("lua/select.luaskin"), "a").unwrap();
        let mut scanner = FolderScanner::default();
        scanner.set_roots(std::slice::from_ref(&root));
        assert!(scanner.scan().is_empty());
        std::fs::write(root.join("lua/.select.luaskin.swp"), "x").unwrap();
        std::fs::write(root.join("lua/select.luaskin~"), "x").unwrap();
        assert!(scanner.scan().is_empty());
        std::fs::write(root.join("lua/select.luaskin"), "longer").unwrap();
        assert_eq!(scanner.scan(), vec![root.clone()]);
        std::fs::write(root.join("new.png"), "p").unwrap();
        assert_eq!(scanner.scan(), vec![root.clone()]);
        std::fs::remove_file(root.join("new.png")).unwrap();
        assert_eq!(scanner.scan(), vec![root.clone()]);
        assert!(scanner.scan().is_empty());
    }
}
