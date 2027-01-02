// A private, per-frame copy shelf. The opt-in root is a trusted disposable
// fixture, not a security boundary against concurrent directory substitution.
use std::{
    ffi::OsString,
    fs, io,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

#[path = "transfer_clipboard.rs"]
mod clipboard;
#[path = "transfer_conflict.rs"]
mod conflict;
use conflict::{Choice, Conflicts};
#[path = "transfer_replay.rs"]
mod replay;
#[cfg(windows)]
pub(crate) use replay::Gate;
#[path = "transfer_tree.rs"]
mod tree;
#[path = "transfer_undo.rs"]
mod undo;

pub(crate) const LIMIT: usize = 4096;
#[cfg(windows)]
pub(crate) use undo::{relocate as relocate_batch, Failure as MoveFailure};

#[cfg(windows)]
pub(crate) fn check_move_tree(path: &Path, remaining: &mut usize) -> io::Result<()> {
    tree::plan(path, remaining, || Ok(())).map(drop)
}

// Freeze the exact keyboard selection before handing it to another UI thread.
// A partial native selection read must never stage a smaller batch.
pub(crate) fn peer_rows(
    paths: &[PathBuf],
    count: usize,
    indices: impl FnOnce() -> Vec<usize>,
) -> Result<Vec<PathBuf>, Stage> {
    if count == 0 {
        return Err(Stage::SelectFiles);
    }
    if count > LIMIT {
        return Err(Stage::TooMany);
    }
    let indices = indices();
    if indices.len() != count {
        return Err(Stage::Failed);
    }
    indices
        .into_iter()
        .map(|i| paths.get(i).cloned().ok_or(Stage::Failed))
        .collect()
}

#[test]
fn keyboard_snapshot_checks_bounds_before_reading_and_refuses_partial_selection() {
    let names = [PathBuf::from("one"), PathBuf::from("two")];
    assert_eq!(
        peer_rows(&names, 0, || unreachable!()),
        Err(Stage::SelectFiles)
    );
    assert_eq!(
        peer_rows(&names, LIMIT + 1, || unreachable!()),
        Err(Stage::TooMany)
    );
    assert_eq!(peer_rows(&names, 2, || vec![1]), Err(Stage::Failed));
    assert_eq!(peer_rows(&names, 1, || vec![2]), Err(Stage::Failed));
    assert_eq!(
        peer_rows(&names, 2, || vec![1, 0]).unwrap(),
        [names[1].clone(), names[0].clone()]
    );
}

// A companion can send only entries from its displayed directory. The
// desktop owns the destination. Never accept an arbitrary path pair.
fn return_sources(base: &Path, source: &Path, rows: &[PathBuf]) -> bool {
    let Ok(relative) = source.strip_prefix(base) else {
        return false;
    };
    !relative.as_os_str().is_empty()
        && relative
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        && (1..=LIMIT).contains(&rows.len())
        && rows
            .iter()
            .all(|p| p.parent() == Some(source) && p.file_name().is_some())
}

// Each chain starts at the direct Personal child. Compare file IDs so
// alternate spellings of the same anchor cannot bypass this check.
fn independent_folders<T: Eq>(from: &[T], to: &[T]) -> bool {
    matches!((from.first(), to.first()), (Some(a), Some(b)) if a != b)
}

#[test]
fn peer_copy_requires_two_distinct_bound_anchors() {
    assert!(independent_folders(&[1, 2], &[3, 4]));
    assert!(!independent_folders(&[1, 2], &[1, 3]));
    assert!(!independent_folders(&[1], &[1, 2]));
    assert!(!independent_folders(&[], &[2]));
    assert!(!independent_folders(&[1], &[]));
}

#[test]
fn return_selection_is_bounded_and_confined_to_one_personal_folder() {
    let base = Path::new("Personal");
    let dir = base.join("Inbox/Nested");
    let file = dir.join("report");
    assert!(return_sources(
        base,
        &dir,
        &[file.clone(), dir.join("folder")]
    ));
    assert!(!return_sources(base, &dir, &[]));
    assert!(!return_sources(
        base,
        &dir,
        &[file.clone(), base.join("other")]
    ));
    assert!(!return_sources(base, &dir, &[dir.join("child/report")]));
    assert!(!return_sources(base, base, &[base.join("report")]));
    for bad in [PathBuf::from("Public"), base.join("../Public")] {
        assert!(!return_sources(base, &bad, &[bad.join("report")]));
    }
    assert!(!return_sources(base, &dir, &vec![file; LIMIT + 1]));
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Report {
    copied: usize,
    skipped: usize,
    failed: usize,
    cancelled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Ready(usize),
    Drag(&'static str),
    Clipboard(&'static str),
    SelectFiles,
    TooMany,
    Running(usize, usize),
    Folder(usize),
    Stopping,
    Recovery(&'static str),
    Done(Report),
    Failed,
}

impl Stage {
    pub fn label(self) -> String {
        match self {
            Self::Drag(message) | Self::Clipboard(message) => message.into(),
            Self::Ready(n) => format!("{n} ready to paste"),
            Self::SelectFiles => "Select items first".into(),
            Self::TooMany => format!("Limit: {LIMIT} items"),
            Self::Running(i, n) => format!("Copying {i}/{n}"),
            Self::Folder(n) => format!("Folder, {n} staged"),
            Self::Recovery(label) => label.into(),
            Self::Stopping => "Stopping copy".into(),
            Self::Done(r) if r.cancelled => format!("Stopped, {} copied", r.copied),
            Self::Done(r) if r.failed > 0 => format!("{} copied, {} failed", r.copied, r.failed),
            Self::Done(r) if r.skipped > 0 => format!("{} copied, {} skipped", r.copied, r.skipped),
            Self::Done(r) => format!("{} copied", r.copied),
            Self::Failed => "Copy failed".into(),
        }
    }
}

#[derive(Default)]
struct Progress {
    // Only companion deliveries collect final top-level names. A later
    // gesture can take the buffer early to suppress automatic selection.
    outputs: std::sync::Mutex<Option<Vec<OsString>>>,
    stop: AtomicBool,
    processed: AtomicUsize,
    children: AtomicUsize,
    #[cfg(windows)]
    waiting: AtomicBool,
    #[cfg(windows)]
    imported: AtomicUsize,
    #[cfg(windows)]
    receipt: std::sync::Mutex<Option<undo::Receipt>>,
}

// Ordinary companion lists are sorted single-root snapshots. Wait for
// every published name, even if the watcher delivers intermediate batches.
pub(crate) fn output_rows(paths: &[PathBuf], names: &[OsString]) -> Option<Vec<usize>> {
    if names.is_empty() || names.len() > paths.len() {
        return None;
    }
    let mut rows = Vec::with_capacity(names.len());
    for name in names {
        rows.push(
            paths
                .binary_search_by(|p| p.file_name().cmp(&Some(name.as_os_str())))
                .ok()?,
        );
    }
    rows.sort_unstable();
    rows.dedup();
    (rows.len() == names.len()).then_some(rows)
}

impl Progress {
    fn collecting() -> Self {
        Self {
            outputs: std::sync::Mutex::new(Some(Vec::new())),
            ..Self::default()
        }
    }

    fn published(&self, path: &Path) {
        if let Some(names) = self.outputs.lock().unwrap().as_mut() {
            if let Some(name) = path.file_name() {
                names.push(name.to_owned());
            }
        }
    }

    fn status(&self, count: usize) -> Stage {
        let children = self.children.load(Ordering::Relaxed);
        if self.stop.load(Ordering::Relaxed) {
            Stage::Stopping
        } else if children > 0 {
            Stage::Folder(children)
        } else {
            Stage::Running(self.processed.load(Ordering::Relaxed), count)
        }
    }
}

#[test]
fn copy_feedback_prioritizes_cancellation_over_folder_and_file_counts() {
    let state = Progress::default();
    state.processed.store(2, Ordering::Relaxed);
    assert_eq!(state.status(5), Stage::Running(2, 5));
    state.children.store(9, Ordering::Relaxed);
    assert_eq!(state.status(5), Stage::Folder(9));
    state.stop.store(true, Ordering::Relaxed);
    assert_eq!(state.status(5), Stage::Stopping);
}

fn ordinary(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        } // FILE_ATTRIBUTE_REPARSE_POINT
    }
    !meta.is_symlink()
}

// Validate each component on the worker, including after a folder was renamed.
// Resolve the root once at startup. Never rebase the shelf on the current visit.
fn inspect(root: &Path, path: &Path) -> io::Result<(PathBuf, bool)> {
    let reject = || io::Error::from(io::ErrorKind::InvalidInput);
    let relative = path.strip_prefix(root).map_err(|_| reject())?;
    let mut current = root.to_owned();
    if !ordinary(&fs::symlink_metadata(root)?) {
        return Err(reject());
    }
    for part in relative.components() {
        let Component::Normal(name) = part else {
            return Err(reject());
        };
        current.push(name);
        if !ordinary(&fs::symlink_metadata(&current)?) {
            return Err(reject());
        }
    }
    let meta = fs::symlink_metadata(&current)?;
    if !(meta.is_dir() || meta.is_file()) || !ordinary(&meta) {
        return Err(reject());
    }
    let resolved = current.canonicalize()?;
    if !resolved.starts_with(root) {
        return Err(reject());
    }
    Ok((resolved, meta.is_dir()))
}

fn checked(root: &Path, path: &Path, directory: bool) -> io::Result<PathBuf> {
    let (resolved, is_dir) = inspect(root, path)?;
    if is_dir != directory {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(resolved)
}

#[cfg(test)]
fn batch(
    root: &Path,
    files: &[PathBuf],
    dest: &Path,
    progress: &Progress,
    copy: impl FnMut(&Path, &Path, &AtomicBool) -> io::Result<()>,
) -> io::Result<Report> {
    paste(root, files, dest, progress, copy, || Choice::Skip)
}

#[cfg(test)]
fn paste(
    root: &Path,
    files: &[PathBuf],
    dest: &Path,
    progress: &Progress,
    copy: impl FnMut(&Path, &Path, &AtomicBool) -> io::Result<()>,
    ask: impl FnMut() -> Choice,
) -> io::Result<Report> {
    paste_from(root, None, files, dest, progress, copy, ask)
}

// Only the explicit fixture grid has a second source. Keep it separate
// from Scope so rename, destination checks and replay stay Personal-only.
struct PublicSource {
    display: PathBuf,
    root: PathBuf,
}

impl PublicSource {
    fn new(base: &Path, writable: &Path, display: &Path) -> Option<Self> {
        let parent = base.parent()?;
        let resolved = parent.canonicalize().ok()?;
        if base != parent.join("Personal")
            || display != parent.join("Public")
            || writable != resolved.join("Personal")
            || !ordinary(&fs::symlink_metadata(base).ok()?)
        {
            return None;
        }
        // Keep the expected path even if Public is currently unavailable.
        // inspect() rejects a missing or redirected root at paste time.
        Some(Self {
            display: display.to_owned(),
            root: resolved.join("Public"),
        })
    }

    fn icon(&self, path: &Path) -> Option<PathBuf> {
        if path.parent()? != self.display {
            return None;
        }
        Some(self.root.join(path.file_name()?))
    }
}

fn paste_from(
    root: &Path,
    public: Option<&Path>,
    files: &[PathBuf],
    dest: &Path,
    progress: &Progress,
    mut copy: impl FnMut(&Path, &Path, &AtomicBool) -> io::Result<()>,
    ask: impl FnMut() -> Choice,
) -> io::Result<Report> {
    let dest = checked(root, dest, true)?;
    let mut remaining = LIMIT
        .checked_sub(files.len())
        .ok_or(io::ErrorKind::InvalidInput)?;
    let mut report = Report::default();
    let mut conflicts = Conflicts::new(files, ask);
    for (i, file) in files.iter().enumerate() {
        if progress.stop.load(Ordering::Relaxed) {
            report.cancelled = true;
            break;
        }
        // Only top-level public icons can be staged. A folder's descendants
        // still go through the tree planner and the shared batch budget.
        let source_root = public.filter(|p| file.parent() == Some(*p)).unwrap_or(root);
        let result = inspect(source_root, file).and_then(|(source, directory)| {
            let name = source.file_name().ok_or(io::ErrorKind::InvalidInput)?;
            let target = dest.join(name);
            if directory {
                if dest.starts_with(&source) {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
                conflicts.before_folder(&target, progress)?;
                tree::copy_folder(
                    &source,
                    &target,
                    &mut remaining,
                    progress,
                    &mut copy,
                    |staged| {
                        #[cfg(windows)]
                        let pending = progress.receipt.lock().unwrap().take();
                        #[cfg(windows)]
                        let mut history = pending.and_then(|batch| {
                            batch.folder(root, source_root, &source, staged, progress)
                        });
                        conflicts.place(&target, true, progress, |candidate| {
                            tree::publish(staged, candidate)?;
                            #[cfg(windows)]
                            if let Some(receipt) = history.take() {
                                *progress.receipt.lock().unwrap() =
                                    Some(receipt.published(candidate));
                            }
                            Ok(())
                        })
                    },
                )
            } else {
                conflicts.place(&target, false, progress, |candidate| {
                    copy(&source, candidate, &progress.stop)
                })
            }
        });
        match result {
            Ok(()) => report.copied += 1,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => report.skipped += 1,
            Err(e)
                if e.kind() == io::ErrorKind::Interrupted
                    && progress.stop.load(Ordering::Relaxed) =>
            {
                report.cancelled = true;
                break;
            }
            Err(_) => report.failed += 1,
        }
        progress.processed.store(i + 1, Ordering::Relaxed);
    }
    Ok(report)
}

#[cfg(windows)]
pub mod native {
    use super::*;
    use crate::{wide, SetTimer, H};
    use std::{path::Prefix, sync::Arc, thread::JoinHandle};

    use crate::rename::{Direction, FileId, Journal};
    use std::sync::OnceLock;

    // Probe-only elapsed microseconds. Publish after I/O so the per-file
    // measurements require no window messages or file logging.
    #[cfg(load_probe)]
    fn publish_copy(frame: H, times: [std::time::Duration; 4]) {
        #[link(name = "user32")]
        extern "system" {
            fn SetPropW(frame: H, name: *const u16, value: H) -> i32;
        }
        for (name, time) in ["Spawn", "CopyFile", "Receipt", "Worker"]
            .into_iter()
            .zip(times)
        {
            unsafe {
                SetPropW(
                    frame,
                    wide(format!("Lacksan.Copy.{name}")).as_ptr(),
                    time.as_micros() as H + 1,
                );
            }
        }
    }

    struct CopyState<'a> {
        stop: &'a AtomicBool,
        destination: Option<&'a OnceLock<FileId>>,
    }
    const TIMER: usize = 4;
    type Callback =
        extern "system" fn(i64, i64, i64, i64, u32, u32, H, H, *const std::ffi::c_void) -> u32;
    #[link(name = "kernel32")]
    extern "system" {
        fn CopyFileExW(
            from: *const u16,
            to: *const u16,
            callback: Callback,
            data: *const std::ffi::c_void,
            cancel: *mut i32,
            flags: u32,
        ) -> i32;
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn KillTimer(hwnd: H, id: usize) -> i32;
        fn MessageBoxW(owner: H, text: *const u16, caption: *const u16, flags: u32) -> i32;
    }

    extern "system" fn progress(
        _: i64,
        _: i64,
        _: i64,
        _: i64,
        _: u32,
        _: u32,
        _: H,
        target: H,
        data: *const std::ffi::c_void,
    ) -> u32 {
        // CopyFileExW calls synchronously. Bind undo to the handle supplied by
        // Windows during this copy, before the destination path can be reused.
        let state = unsafe { &*data.cast::<CopyState<'_>>() };
        if let Some(slot) = state.destination {
            if slot.get().is_none() {
                if let Some(id) = crate::rename::native::file_id(target) {
                    let _ = slot.set(id);
                }
            }
        }
        // PROGRESS_CANCEL asks Windows to remove the incomplete destination.
        state.stop.load(Ordering::Relaxed) as u32
    }

    pub(super) fn copy_new(from: &Path, to: &Path, stop: &AtomicBool) -> io::Result<()> {
        copy_tracking(from, to, stop, None)
    }
    fn copy_tracking(
        from: &Path,
        to: &Path,
        stop: &AtomicBool,
        destination: Option<&OnceLock<FileId>>,
    ) -> io::Result<()> {
        let state = CopyState { stop, destination };
        let ok = unsafe {
            CopyFileExW(
                wide(from).as_ptr(),
                wide(to).as_ptr(),
                progress,
                std::ptr::from_ref(&state).cast(),
                std::ptr::null_mut(),
                1,
            )
        }; // COPY_FILE_FAIL_IF_EXISTS
        if ok != 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        if e.raw_os_error() == Some(1235) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        Err(e)
    }

    fn decision(frame: H) -> Choice {
        let text = wide(concat!(
            "A name already exists in the destination. Keep both copies?\n\n",
            "Choose Yes to number new copies, including folders.\n",
            "Choose No to skip existing names.\n",
            "Choose Cancel to stop the remaining paste.\n\n",
            "This choice applies to every conflict in this paste."
        ));
        // MB_YESNOCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2 (Skip).
        let answer = unsafe {
            MessageBoxW(
                frame,
                text.as_ptr(),
                wide("Lacksan | Copy conflict").as_ptr(),
                0x123,
            )
        };
        match answer {
            6 => Choice::KeepBoth,
            7 => Choice::Skip,
            _ => Choice::Cancel,
        }
    }

    // Only the destination window may answer a companion copy prompt.
    // A separate ticket per request prevents a late Escape reaching the next job.
    enum Reply {
        Pending,
        Recovery(Arc<replay::Gate>),
        Active(std::sync::mpsc::Sender<Choice>),
        Finished(Stage),
    }

    // WM_NULL is only a wake-up. The receiving UI reads its own state.
    pub(crate) fn wake(frame: H) {
        let mut pid = 0;
        unsafe {
            if frame != 0
                && crate::GetWindowThreadProcessId(frame, &mut pid) != 0
                && pid == std::process::id()
            {
                crate::PostMessageW(frame, 0, 0, 0);
            }
        }
    }

    pub(crate) struct Ticket {
        destination: H,
        progress: Arc<Progress>,
        count: usize,
        reply: std::sync::Mutex<Reply>,
    }

    impl Ticket {
        pub(crate) fn new(count: usize, destination: H) -> Arc<Self> {
            // Compare the same worker and controls with both wake-ups
            // suppressed only in the disposable timing probe.
            #[cfg(load_probe)]
            let destination = unsafe {
                #[link(name = "user32")]
                extern "system" {
                    fn GetPropW(frame: H, key: *const u16) -> H;
                }
                if GetPropW(destination, wide("Lacksan.Paste.TimerOnly").as_ptr()) == 1 {
                    0
                } else {
                    destination
                }
            };
            Arc::new(Self {
                destination,
                progress: Arc::new(Progress::collecting()),
                count,
                reply: std::sync::Mutex::new(Reply::Pending),
            })
        }

        // Create the gate before posting. Escape can win even while the
        // desktop is still waiting to receive the command.
        pub(crate) fn recovery(destination: H) -> Arc<Self> {
            let ticket = Self::new(0, destination);
            *ticket.reply.lock().unwrap() = Reply::Recovery(Arc::default());
            ticket
        }

        pub(in crate::transfer) fn recovery_gate(&self) -> Result<Arc<replay::Gate>, &'static str> {
            match &*self.reply.lock().unwrap() {
                Reply::Recovery(gate) => {
                    gate.check()?;
                    Ok(gate.clone())
                }
                _ => Err("Recovery unavailable"),
            }
        }

        pub(crate) fn take_outputs(&self) -> Option<Vec<OsString>> {
            self.progress.outputs.lock().unwrap().take()
        }

        pub(crate) fn finished(&self) -> bool {
            matches!(*self.reply.lock().unwrap(), Reply::Finished(_))
        }

        pub(crate) fn finish(&self, stage: Stage) {
            *self.reply.lock().unwrap() = Reply::Finished(stage);
            wake(self.destination);
        }

        pub(crate) fn cancel(&self) {
            self.progress.stop.store(true, Ordering::Release);
            match &*self.reply.lock().unwrap() {
                Reply::Active(tx) => {
                    let _ = tx.send(Choice::Cancel);
                }
                Reply::Recovery(gate) => gate.cancel(),
                _ => {}
            }
        }

        // Clone the sender before opening a modal dialog. The desktop must
        // remain able to cancel or shut down while that dialog is open.
        pub(crate) fn poll(&self, frame: H) -> (Stage, bool) {
            let tx = match &*self.reply.lock().unwrap() {
                Reply::Finished(stage) => return (*stage, true),
                Reply::Recovery(gate) => return (Stage::Recovery(gate.label()), false),
                Reply::Pending => return (self.progress.status(self.count), false),
                Reply::Active(tx) => tx.clone(),
            };
            if self.progress.waiting.swap(false, Ordering::Acquire)
                && !self.progress.stop.load(Ordering::Acquire)
            {
                let choice = decision(frame);
                let _ = tx.send(choice);
                unsafe {
                    crate::PostMessageW(frame, crate::folder_watch::READY, 0, 0);
                }
            }
            (self.progress.status(self.count), false)
        }
    }

    #[test]
    fn recovery_escape_is_local_and_respects_the_commit_boundary() {
        let early = Ticket::recovery(0);
        early.cancel();
        assert_eq!(early.recovery_gate().err(), Some("Recovery cancelled"));
        let active = Ticket::recovery(0);
        let gate = active.recovery_gate().unwrap();
        active.cancel();
        assert_eq!(gate.commit(), Err("Recovery cancelled"));
        let next = Ticket::recovery(0);
        next.recovery_gate().unwrap().commit().unwrap();
        next.cancel();
        assert_eq!(next.poll(0), (Stage::Recovery("Moving files"), false));
        next.finish(Stage::Recovery("Copy undone"));
        assert_eq!(next.poll(0), (Stage::Recovery("Copy undone"), true));
    }

    #[test]
    fn ticket_cancellation_wakes_only_its_own_prompt_and_preserves_completion() {
        let ticket = Ticket::new(2, 0);
        let next = Ticket::new(1, 0);
        assert!(!ticket.finished());
        let (tx, rx) = std::sync::mpsc::channel();
        *ticket.reply.lock().unwrap() = Reply::Active(tx);
        ticket.cancel();
        assert_eq!(rx.try_recv().unwrap(), Choice::Cancel);
        assert_eq!(ticket.poll(0), (Stage::Stopping, false));
        assert!(!ticket.finished());
        ticket.finish(Stage::Failed);
        assert!(ticket.finished());
        ticket.cancel();
        assert_eq!(ticket.poll(0), (Stage::Failed, true));
        assert_eq!(next.poll(0), (Stage::Running(0, 1), false));
    }

    enum CopyOutcome {
        Export(u32, Vec<u8>),
        Copied(Report, Option<undo::Receipt>),
        Refused(&'static str),
    }
    type CopyResult = io::Result<CopyOutcome>;

    struct DeferredExport {
        sequence: u32,
        bytes: Vec<u8>,
        started: std::time::Instant,
        next: std::time::Instant,
    }

    struct Job {
        deferred: Option<DeferredExport>,
        ticket: Option<Arc<Ticket>>,
        count: usize,
        reply: std::sync::mpsc::Sender<Choice>,
        progress: Arc<Progress>,
        worker: JoinHandle<()>,
        done: std::sync::mpsc::Receiver<CopyResult>,
        track: bool,
    }
    impl Job {
        fn stop(&self) {
            self.progress.stop.store(true, Ordering::Relaxed);
            // Wake even a worker waiting for a dialog during frame teardown.
            let _ = self.reply.send(Choice::Cancel);
        }
    }

    // Workers may validate paths without access to mutable frame state.
    #[derive(Clone)]
    pub(crate) struct Scope {
        pub(crate) base: PathBuf,
        pub(crate) journal: bool,
        pub(super) root: PathBuf,
    }
    #[derive(Debug, PartialEq, Eq)]
    pub(crate) struct DropTarget {
        pub path: PathBuf,
        pub(in crate::transfer) ids: Vec<FileId>,
    }

    #[cfg(test)]
    impl DropTarget {
        pub(crate) fn test_visit() -> Arc<Self> {
            Arc::new(Self {
                path: PathBuf::new(),
                ids: Vec::new(),
            })
        }
    }

    impl Scope {
        // Initial open binds a direct Personal icon. Subsequent visits must
        // share its path prefix and its original on-disk identity.
        pub(crate) fn drop_target(
            &self,
            path: &Path,
            anchor: Option<&DropTarget>,
        ) -> Option<Arc<DropTarget>> {
            match anchor {
                Some(a) if !path.starts_with(&a.path) => return None,
                None if path.parent() != Some(self.base.as_path()) => return None,
                _ => {}
            }
            let relative = path.strip_prefix(&self.base).ok()?;
            // Reject traversal before joining to a verbatim Windows path.
            if relative
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
            {
                return None;
            }
            let ids = undo::Receipt::drop_ids(&self.root, &self.root.join(relative))?;
            if anchor.is_some_and(|a| !ids.starts_with(&a.ids)) {
                return None;
            }
            Some(Arc::new(DropTarget {
                path: path.to_owned(),
                ids,
            }))
        }
        pub(crate) fn move_parts<'a>(&self, folder: &'a Path) -> Option<(&Path, &'a Path)> {
            let rel = folder.strip_prefix(&self.base).ok()?;
            rel.components()
                .all(|p| matches!(p, Component::Normal(_)))
                .then_some((self.root.as_path(), rel))
        }
        pub fn source(&self, path: &Path) -> Option<(PathBuf, bool)> {
            let relative = path.strip_prefix(&self.base).ok()?;
            if relative.as_os_str().is_empty()
                || relative
                    .components()
                    .any(|c| !matches!(c, Component::Normal(_)))
            {
                return None;
            }
            inspect(&self.root, &self.root.join(relative)).ok()
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    pub enum MoveMode {
        Off,
        Single,
        Batch,
        Journal,
    }

    impl MoveMode {
        pub(crate) fn limit(self) -> usize {
            match self {
                Self::Off => 0,
                Self::Single => 1,
                Self::Batch | Self::Journal => 32,
            }
        }
    }

    pub enum Replayed {
        Move {
            paths: Vec<(PathBuf, PathBuf)>,
            selected: Vec<PathBuf>,
        },
        Paste {
            restored: Vec<PathBuf>,
            destination: Option<DropTarget>,
        },
        Rename {
            old: PathBuf,
            new: PathBuf,
            resolved: PathBuf,
        },
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    pub enum ClipboardMode {
        Off,
        Import,
        Exchange,
        Folders,
    }

    enum CopyRoute {
        Export(PathBuf, u32, Vec<PathBuf>),
        Clipboard(PathBuf, u32),
        Paste,
        Drop(Option<Vec<FileId>>),
        FromPeer(Arc<DropTarget>, Option<Arc<DropTarget>>),
    }

    pub struct Shelf {
        pub(crate) moves: MoveMode,
        clipboard: ClipboardMode,
        public: Option<PublicSource>,
        scope: Scope,
        files: Vec<PathBuf>,
        job: Option<Job>,
        recovery: Option<replay::Replay>,
        slot: usize,
        pub(crate) history: Journal<undo::Receipt>,
        stage: Option<Stage>,
    }

    impl Shelf {
        pub fn new(
            base: &Path,
            public: Option<&Path>,
            clipboard: ClipboardMode,
            moves: MoveMode,
        ) -> Option<Self> {
            let Some(Component::Prefix(p)) = base.components().next() else {
                return None;
            };
            let Prefix::Disk(letter) = p.kind() else {
                return None;
            };
            let drive = [letter as u16, 58, 92, 0];
            if unsafe { GetDriveTypeW(drive.as_ptr()) } != 3
                || !base.is_absolute()
                || base.parent().is_none()
            {
                return None;
            }
            let root = base.canonicalize().ok()?;
            if !root.is_dir()
                || root.parent().is_none()
                || !matches!(root.components().next(), Some(Component::Prefix(p)) if p.kind()==Prefix::VerbatimDisk(letter))
            {
                return None;
            }
            let public = match public {
                Some(path) => Some(PublicSource::new(base, &root, path)?),
                None => None,
            };
            Some(Self {
                moves: if public.is_none() && clipboard == ClipboardMode::Off {
                    moves
                } else {
                    MoveMode::Off
                },
                clipboard: if public.is_none() {
                    clipboard
                } else {
                    ClipboardMode::Off
                },
                public,
                scope: Scope {
                    base: base.to_owned(),
                    journal: moves == MoveMode::Journal,
                    root,
                },
                files: vec![],
                job: None,
                recovery: None,
                slot: 0,
                history: Journal::default(),
                stage: None,
            })
        }

        pub(crate) fn scope(&self) -> Option<&Scope> {
            (self.job.is_none() && self.recovery.is_none()).then_some(&self.scope)
        }
        pub(crate) fn clear_staged(&mut self) {
            self.files.clear();
            self.stage = None;
        }
        pub fn renamed(&mut self, old: &Path, new: &Path) {
            for path in &mut self.files {
                crate::navigation::rebase(path, old, new);
            }
        }
        pub fn forget_edits(&mut self) {
            self.history.clear();
            if let Some(recovery) = &mut self.recovery {
                recovery.track = false;
                recovery.gate.cancel();
            }
            if let Some(job) = &mut self.job {
                job.track = false;
            }
        }

        pub fn start_replay(
            &mut self,
            frame: H,
            folder: &Path,
            direction: Direction,
            peer: Option<(&DropTarget, Arc<Ticket>)>,
        ) -> Result<(), &'static str> {
            if self.scope().is_none() {
                return Err("Desktop busy");
            }
            self.history.ensure_available(direction)?;
            if let Some((expected, _)) = &peer {
                let receipt = self
                    .history
                    .top_paste(direction)
                    .ok_or("Use desktop history")?;
                if self.public.is_none()
                    || folder != self.scope.base
                    || receipt.replay_target(&self.scope.root, folder).as_ref() != Some(*expected)
                {
                    return Err("Different destination");
                }
            }
            let relative = folder
                .strip_prefix(&self.scope.base)
                .map_err(|_| "Folder changed")?;
            if unsafe { SetTimer(frame, TIMER, 50, 0) } == 0 {
                return Err("Recovery unavailable");
            }
            self.stage = None;
            match replay::Replay::start(
                frame,
                self.scope.clone(),
                folder.to_owned(),
                self.scope.root.join(relative),
                direction,
                self.slot,
                &mut self.history,
                peer.map(|(_, ticket)| ticket),
            ) {
                Ok(task) => {
                    self.recovery = Some(task);
                    Ok(())
                }
                Err(e) => {
                    unsafe {
                        KillTimer(frame, TIMER);
                    }
                    Err(e)
                }
            }
        }

        pub fn take_replay(
            &mut self,
            frame: H,
        ) -> Option<(Direction, Result<Replayed, &'static str>)> {
            let task = self.recovery.as_mut()?;
            let result = task.take(&mut self.history, &mut self.slot)?;
            unsafe {
                KillTimer(frame, TIMER);
            }
            let finished = self.recovery.take().unwrap();
            if let Some(ticket) = &finished.requester {
                let label = match &result {
                    Err(message) => *message,
                    Ok(_) if finished.direction == Direction::Undo => "Copy undone",
                    Ok(_) => "Copy restored",
                };
                ticket.finish(Stage::Recovery(label));
            }
            // Staged sources survive navigation, even when the old view has gone.
            if let Ok(Replayed::Rename { resolved, new, .. }) = &result {
                self.renamed(resolved, &resolved.with_file_name(new.file_name().unwrap()));
            }
            if let Ok(Replayed::Move { paths, .. }) = &result {
                for (old, new) in paths {
                    self.renamed(old, new);
                }
            }
            finished.track.then_some((finished.direction, result))
        }

        pub fn dismiss(&mut self) {
            if self.job.is_none() {
                self.stage = None;
            }
        }
        pub fn cancel(&mut self) -> bool {
            if let Some(task) = &self.recovery {
                task.gate.cancel();
                return true;
            }
            if let Some(job) = &self.job {
                job.stop();
                self.stage = Some(Stage::Stopping);
                return true;
            }
            false
        }

        pub fn stage(
            &mut self,
            folder: &Path,
            paths: &[PathBuf],
            count: usize,
            indices: impl FnOnce() -> Vec<usize>,
        ) {
            if self.job.is_some() || self.recovery.is_some() {
                return;
            }
            self.files.clear();
            self.stage = Some(if count == 0 {
                Stage::SelectFiles
            } else if count > LIMIT {
                Stage::TooMany
            } else {
                // Reject the entire request if any source lies outside the lab.
                for index in indices() {
                    let Some(path) = paths.get(index) else { break };
                    if let Ok(relative) = path.strip_prefix(&self.scope.base) {
                        self.files.push(self.scope.root.join(relative));
                    } else if let Some(icon) = self
                        .public
                        .as_ref()
                        .filter(|_| folder == self.scope.base)
                        .and_then(|public| public.icon(path))
                    {
                        self.files.push(icon);
                    } else {
                        break;
                    }
                }
                if self.files.len() != count {
                    self.files.clear();
                    Stage::Failed
                } else {
                    Stage::Ready(count)
                }
            });
        }

        pub fn drag_status(&mut self, text: &'static str) {
            self.stage = Some(Stage::Drag(text));
        }

        pub fn drop_icons(
            &mut self,
            frame: H,
            folder: &Path,
            paths: &[PathBuf],
            indices: Vec<usize>,
            dest: &Path,
            delivery: Option<(Arc<DropTarget>, Arc<Ticket>)>,
        ) {
            let (peer, ticket) = delivery.unzip();
            if self.scope().is_none()
                || self.public.is_none()
                || folder != self.scope.base
                || dest.parent() != Some(folder)
                || peer.as_ref().is_some_and(|p| !p.path.starts_with(dest))
                || indices
                    .iter()
                    .any(|&i| paths.get(i).is_none_or(|p| p == dest))
            {
                self.drag_status("Drop cancelled");
                if let Some(t) = ticket {
                    t.finish(Stage::Failed);
                }
                return;
            }
            // A drag has its own source selection. Preserve the Ctrl+C shelf.
            let saved = std::mem::take(&mut self.files);
            self.stage(folder, paths, indices.len(), || indices);
            if matches!(self.stage, Some(Stage::Ready(_))) {
                let target = peer.as_ref().map_or(dest, |p| p.path.as_path());
                self.start_copy(
                    frame,
                    target,
                    CopyRoute::Drop(peer.as_ref().map(|p| p.ids.clone())),
                    ticket.clone(),
                );
            }
            self.finish_dispatch(saved, ticket);
        }

        fn finish_dispatch(&mut self, saved: Vec<PathBuf>, ticket: Option<Arc<Ticket>>) {
            self.files = saved;
            // Staging or worker launch can fail before there is a job to poll.
            if self.job.is_none() {
                if let Some(t) = ticket {
                    t.finish(self.stage.unwrap_or(Stage::Failed));
                }
            }
        }

        pub fn copy_from_peer(
            &mut self,
            frame: H,
            desktop: &Path,
            source: Arc<DropTarget>,
            rows: Vec<PathBuf>,
            delivery: Option<(Arc<DropTarget>, Arc<Ticket>)>,
        ) {
            let (target, ticket) = delivery.unzip();
            if self.scope().is_none()
                || self.public.is_none()
                || desktop != self.scope.base
                || !return_sources(desktop, &source.path, &rows)
                || target
                    .as_ref()
                    .is_some_and(|dest| !independent_folders(&source.ids, &dest.ids))
            {
                self.drag_status("Drop cancelled");
                if let Some(t) = ticket {
                    t.finish(Stage::Failed);
                }
                return;
            }
            let saved = std::mem::take(&mut self.files);
            self.stage(&source.path, &rows, rows.len(), || {
                (0..rows.len()).collect()
            });
            if matches!(self.stage, Some(Stage::Ready(_))) {
                let dest = target.as_ref().map_or(desktop, |d| d.path.as_path());
                self.start_copy(
                    frame,
                    dest,
                    CopyRoute::FromPeer(source, target.clone()),
                    ticket.clone(),
                );
            }
            self.finish_dispatch(saved, ticket);
        }

        pub fn paste(&mut self, frame: H, dest: &Path) {
            self.start_copy(frame, dest, CopyRoute::Paste, None);
        }

        pub fn import_files(&mut self, frame: H, dest: &Path) {
            if self.clipboard != ClipboardMode::Off && self.scope().is_some() {
                let route = CopyRoute::Clipboard(self.scope.base.clone(), clipboard::sequence());
                self.start_copy(frame, dest, route, None);
            }
        }

        pub fn export_files(
            &mut self,
            frame: H,
            folder: &Path,
            paths: &[PathBuf],
            count: usize,
            indices: impl FnOnce() -> Vec<usize>,
        ) {
            if !matches!(
                self.clipboard,
                ClipboardMode::Exchange | ClipboardMode::Folders
            ) || self.scope().is_none()
            {
                return;
            }
            let seq = clipboard::sequence();
            let selected = match peer_rows(paths, count, indices) {
                Ok(rows) if rows.iter().all(|p| p.parent() == Some(folder)) => rows,
                Ok(_) => {
                    self.stage = Some(Stage::Clipboard("Check selection"));
                    return;
                }
                Err(stage) => {
                    self.stage = Some(stage);
                    return;
                }
            };
            let route = CopyRoute::Export(self.scope.base.clone(), seq, selected);
            self.start_copy(frame, folder, route, None);
        }

        fn start_copy(
            &mut self,
            frame: H,
            dest: &Path,
            route: CopyRoute,
            ticket: Option<Arc<Ticket>>,
        ) {
            if self.job.is_some() || self.recovery.is_some() {
                return;
            }
            self.stage = Some(Stage::Failed);
            let folders = self.clipboard == ClipboardMode::Folders;
            let exchanging = matches!(route, CopyRoute::Clipboard(..) | CopyRoute::Export(..));
            if !exchanging && self.files.is_empty() {
                self.stage = Some(Stage::SelectFiles);
                return;
            }
            let Ok(relative) = dest.strip_prefix(&self.scope.base) else {
                return;
            };
            let dest = self.scope.root.join(relative);
            let files = if exchanging {
                Vec::new()
            } else {
                self.files.clone()
            };
            let root = self.scope.root.clone();
            let public = self.public.as_ref().map(|source| source.root.clone());
            let progress = ticket
                .as_ref()
                .map(|t| t.progress.clone())
                .unwrap_or_default();
            let shared = progress.clone();
            // Refuse to start without a way to poll the worker. One fixed-rate
            // timer bounds UI traffic independently of file or chunk count.
            if unsafe { SetTimer(frame, TIMER, 50, 0) } == 0 {
                return;
            }
            let (reply, answers) = std::sync::mpsc::channel();
            let (publish, done) = std::sync::mpsc::channel();
            let destination = ticket.as_ref().map_or(0, |t| t.destination);
            #[cfg(load_probe)]
            let submitted = std::time::Instant::now();
            let run = move || -> CopyResult {
                #[cfg(load_probe)]
                let (started, mut copying, mut verifying) = (
                    std::time::Instant::now(),
                    std::time::Duration::ZERO,
                    std::time::Duration::ZERO,
                );
                #[cfg(load_probe)]
                crate::gate(frame, &dest, true);
                if let CopyRoute::Export(base, seq, paths) = &route {
                    return Ok(
                        match clipboard::prepare(base, &root, paths, &shared.stop, folders) {
                            Some(bytes) => CopyOutcome::Export(*seq, bytes),
                            None => CopyOutcome::Refused(if shared.stop.load(Ordering::Acquire) {
                                "Export cancelled"
                            } else {
                                "Check selected files"
                            }),
                        },
                    );
                }
                let files = if let CopyRoute::Clipboard(base, seq) = &route {
                    match clipboard::read(
                        *seq,
                        base,
                        &root,
                        &shared.stop,
                        folders.then_some(dest.as_path()),
                    ) {
                        Ok(rows) => {
                            shared.imported.store(rows.len(), Ordering::Release);
                            rows
                        }
                        Err(label) => return Ok(CopyOutcome::Refused(label)),
                    }
                } else {
                    files
                };
                // One ordered record for the whole selection. Only this worker
                // touches it. Leave the lock free during I/O and conflict prompts.
                let mut receipt = undo::Receipt::new(files.len());
                // Pin both companion chains through prompts and writes.
                // Undo tracks only the destination, never the source.
                let _pin = match route {
                    CopyRoute::Export(..) => unreachable!("export finishes before copy"),
                    CopyRoute::Paste | CopyRoute::Clipboard(..) => None,
                    CopyRoute::Drop(expected) => Some(
                        undo::Receipt::pin_drop(
                            &root,
                            &dest,
                            receipt.as_mut(),
                            expected.as_deref(),
                        )
                        .ok_or(io::ErrorKind::InvalidInput)?,
                    ),
                    CopyRoute::FromPeer(source, target) => {
                        let parent = files[0].parent().ok_or(io::ErrorKind::InvalidInput)?;
                        #[cfg(load_probe)]
                        if parent.file_name().is_some_and(|n| n == "HeldReturn") {
                            crate::hold_probe(frame, 13);
                        }
                        let mut pins =
                            undo::Receipt::pin_drop(&root, parent, None, Some(&source.ids))
                                .ok_or(io::ErrorKind::InvalidInput)?;
                        if let Some(target) = target {
                            pins.extend(
                                undo::Receipt::pin_drop(
                                    &root,
                                    &dest,
                                    receipt.as_mut(),
                                    Some(&target.ids),
                                )
                                .ok_or(io::ErrorKind::InvalidInput)?,
                            );
                        }
                        Some(pins)
                    }
                };
                *shared.receipt.lock().unwrap() = receipt;
                let probe_copy = |from: &Path, to: &Path, stop: &AtomicBool| {
                    let batch = if to.parent() == Some(dest.as_path()) {
                        shared.receipt.lock().unwrap().take()
                    } else {
                        None // The enclosing folder accounts for staged children.
                    };
                    if let Some(batch) = batch {
                        let id = OnceLock::new();
                        #[cfg(load_probe)]
                        let begin = std::time::Instant::now();
                        let result = copy_tracking(from, to, stop, Some(&id));
                        #[cfg(load_probe)]
                        {
                            copying += begin.elapsed();
                        }
                        if let Err(error) = result {
                            *shared.receipt.lock().unwrap() = Some(batch);
                            return Err(error);
                        }
                        #[cfg(load_probe)]
                        let begin = std::time::Instant::now();
                        let captured = id.get().and_then(|&id| batch.capture(&root, from, to, id));
                        #[cfg(load_probe)]
                        {
                            verifying += begin.elapsed();
                        }
                        *shared.receipt.lock().unwrap() = captured;
                    } else {
                        copy_new(from, to, stop)?;
                    }
                    #[cfg(load_probe)]
                    if from.file_name().is_some_and(|name| name == "HeldLeaf.bin") {
                        crate::gate(frame, from, true);
                    }
                    Ok(())
                };
                let report = paste_from(
                    &root,
                    public.as_deref(),
                    &files,
                    &dest,
                    &shared,
                    probe_copy,
                    || {
                        shared.waiting.store(true, Ordering::Release);
                        // The active UI owns the native prompt.
                        wake(if destination != 0 { destination } else { frame });
                        answers.recv().unwrap_or(Choice::Cancel)
                    },
                )?;
                let receipt = shared.receipt.lock().unwrap().take();
                #[cfg(load_probe)]
                if files.len() == 8 {
                    publish_copy(
                        frame,
                        [
                            started.duration_since(submitted),
                            copying,
                            verifying,
                            started.elapsed(),
                        ],
                    );
                }
                Ok(CopyOutcome::Copied(
                    report,
                    receipt.filter(|batch| batch.complete(files.len(), report)),
                ))
            };
            let worker = std::thread::Builder::new().spawn(move || {
                // Publish before waking. A notification before thread exit can
                // arrive while JoinHandle::is_finished() is still false.
                if publish.send(run()).is_ok() && (destination != 0 || exchanging) {
                    wake(frame);
                }
            });
            match worker {
                Ok(worker) => {
                    if let Some(t) = &ticket {
                        *t.reply.lock().unwrap() = Reply::Active(reply.clone());
                        // Escape can race the worker launch before its sender is published.
                        if progress.stop.load(Ordering::Acquire) {
                            t.cancel();
                        }
                    }
                    self.job = Some(Job {
                        deferred: None,
                        ticket,
                        count: if exchanging { 0 } else { self.files.len() },
                        track: true,
                        progress,
                        worker,
                        done,
                        reply,
                    })
                }
                Err(_) => unsafe {
                    KillTimer(frame, TIMER);
                },
            }
        }

        pub fn poll(&mut self, frame: H) -> Option<Stage> {
            if let Some(task) = &self.recovery {
                return task.track.then(|| Stage::Recovery(task.gate.label()));
            }
            if let Some(job) = &mut self.job {
                if job.ticket.is_none()
                    && job.progress.waiting.swap(false, Ordering::Acquire)
                    && !job.progress.stop.load(Ordering::Relaxed)
                {
                    let choice = decision(frame);
                    let _ = job.reply.send(choice);
                    // The modal loop may have consumed the watcher's wake-up.
                    unsafe {
                        crate::PostMessageW(frame, crate::folder_watch::READY, 0, 0);
                    }
                }
                let mut started = std::time::Instant::now();
                let result = if let Some(retry) = job.deferred.take() {
                    if job.track
                        && !job.progress.stop.load(Ordering::Acquire)
                        && started < retry.next
                    {
                        job.deferred = Some(retry);
                        return Some(Stage::Clipboard("Clipboard busy"));
                    }
                    started = retry.started;
                    Ok(Ok(CopyOutcome::Export(retry.sequence, retry.bytes)))
                } else {
                    match job.done.try_recv() {
                        Err(std::sync::mpsc::TryRecvError::Empty) => {
                            let count = if job.count == 0 {
                                job.progress.imported.load(Ordering::Acquire)
                            } else {
                                job.count
                            };
                            if count == 0 {
                                return Some(Stage::Clipboard("Checking clipboard"));
                            }
                            return Some(job.progress.status(count));
                        }
                        outcome => outcome,
                    }
                };
                let stage = match result {
                    Ok(Ok(CopyOutcome::Export(seq, bytes))) => Stage::Clipboard(
                        if job.progress.stop.load(Ordering::Acquire) || !job.track {
                            "Export cancelled"
                        } else if started.elapsed() >= std::time::Duration::from_secs(1) {
                            "Clipboard unavailable"
                        } else if let Some(label) = clipboard::publish(frame, seq, &bytes) {
                            label
                        } else {
                            // Keep the original sequence and timer. Never sleep on the UI thread.
                            job.deferred = Some(DeferredExport {
                                sequence: seq,
                                bytes,
                                started,
                                next: std::time::Instant::now()
                                    + std::time::Duration::from_millis(20),
                            });
                            return Some(Stage::Clipboard("Clipboard busy"));
                        },
                    ),
                    Ok(Ok(CopyOutcome::Refused(label))) => Stage::Clipboard(label),
                    Ok(Ok(CopyOutcome::Copied(report, receipt))) => {
                        if job.track {
                            self.history.record_copy(report, receipt);
                        }
                        Stage::Done(report)
                    }
                    _ => {
                        self.history.clear();
                        Stage::Failed
                    }
                };
                unsafe {
                    KillTimer(frame, TIMER);
                }
                let job = self.job.take().unwrap();
                if let Some(t) = job.ticket {
                    t.finish(stage);
                }
                self.stage = Some(stage);
            }
            self.stage
        }
    }
    impl Drop for Shelf {
        fn drop(&mut self) {
            if let Some(job) = self.job.take() {
                job.stop();
                let _ = job.worker.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    pub(super) struct Fixture(pub(super) PathBuf);
    impl Fixture {
        pub(super) fn new() -> Self {
            static ID: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "copy-{}-{}-{}",
                std::process::id(),
                ID.fetch_add(1, Ordering::Relaxed),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&dir).unwrap();
            fs::create_dir(dir.join("out")).unwrap();
            Self(dir.canonicalize().unwrap())
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[cfg(windows)]
    use super::native::copy_new;
    #[cfg(not(windows))]
    fn copy_new(src: &Path, dst: &Path, _: &AtomicBool) -> io::Result<()> {
        let mut input = fs::File::open(src)?;
        let mut output = fs::File::create_new(dst)?;
        io::copy(&mut input, &mut output).map(|_| ())
    }
    #[cfg(windows)]
    #[test]
    fn mixed_late_conflict_returns_a_populated_folder_and_file_by_handle() {
        use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
        let f = Fixture::new();
        let dir = folder(&f);
        fs::write(f.0.join("loose"), b"loose").unwrap();
        fs::create_dir(f.0.join("last")).unwrap();
        let mut moves = Vec::new();
        for name in ["Bundle", "loose", "last"] {
            let from = f.0.join(name);
            let handle = fs::OpenOptions::new()
                .access_mode(0x10080)
                .share_mode(3)
                .custom_flags(0x02200000)
                .open(&from)
                .unwrap();
            moves.push((handle, from, f.0.join("out").join(name)));
        }
        let mut calls = 0;
        let result = undo::relocate(
            &moves,
            || panic!("incomplete move"),
            |file, path| {
                if calls == 2 {
                    assert!(f.0.join("out/Bundle/child/empty").is_dir());
                    assert!(f.0.join("out/loose").is_file());
                    fs::write(path, b"competing").unwrap();
                }
                calls += 1;
                crate::rename::native::move_exclusive(file.as_raw_handle() as isize, path)
            },
        );
        drop(moves);
        assert_eq!(result, Err(undo::Failure::Reverted("Name exists")));
        assert_eq!(calls, 5);
        assert!(dir.join("child/empty").is_dir());
        assert_eq!(fs::read(dir.join("child/東京.bin")).unwrap(), b"payload");
        assert_eq!(fs::read(f.0.join("loose")).unwrap(), b"loose");
        assert!(f.0.join("last").is_dir());
        assert_eq!(fs::read(f.0.join("out/last")).unwrap(), b"competing");
        assert_eq!(fs::read_dir(f.0.join("out")).unwrap().count(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn real_handles_roll_back_when_last_target_appears_after_preflight() {
        use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
        let f = Fixture::new();
        let mut moves = Vec::new();
        for name in ["a", "b", "c"] {
            let src = f.0.join(name);
            fs::write(&src, name).unwrap();
            let handle = fs::OpenOptions::new()
                .access_mode(0x80010000)
                .share_mode(1)
                .open(&src)
                .unwrap();
            moves.push((handle, src, f.0.join("out").join(name)));
        }
        let mut completed = 0;
        let result = undo::relocate(
            &moves,
            || true,
            |file, target| {
                if completed == 2 {
                    fs::write(target, b"competing").unwrap();
                }
                completed += 1;
                crate::rename::native::move_exclusive(file.as_raw_handle() as isize, target)
            },
        );
        assert_eq!(result, Err(undo::Failure::Reverted("Name exists")));
        assert_eq!(completed, 5);
        drop(moves);
        for name in ["a", "b", "c"] {
            assert_eq!(fs::read_to_string(f.0.join(name)).unwrap(), name);
        }
        assert_eq!(fs::read_dir(f.0.join("out")).unwrap().count(), 1);
        assert_eq!(fs::read(f.0.join("out/c")).unwrap(), b"competing");
    }

    #[test]
    fn public_icons_are_read_only_and_limited_to_the_fixture() {
        let f = Fixture::new();
        let personal = f.0.join("Personal");
        let public = f.0.join("Public");
        fs::create_dir(&personal).unwrap();
        let source = PublicSource::new(&personal, &personal, &public).unwrap();
        assert!(PublicSource::new(&personal, &personal, &f.0.join("out")).is_none());
        assert!(PublicSource::new(&personal, &public, &public).is_none());
        let branch = public.join("Shared");
        fs::create_dir_all(&branch).unwrap();
        fs::write(branch.join("leaf"), b"nested").unwrap();
        fs::write(public.join("loose"), b"public").unwrap();
        fs::write(personal.join("local"), b"personal").unwrap();
        let dest = personal.join("Dest");
        fs::create_dir(&dest).unwrap();
        let files = [
            personal.join("local"),
            source.icon(&branch).unwrap(),
            source.icon(&public.join("loose")).unwrap(),
        ];
        assert!(source.icon(&branch.join("leaf")).is_none());
        assert!(source.icon(&personal.join("local")).is_none());
        let run = |to: &Path, rows: &[PathBuf]| {
            paste_from(
                &personal,
                Some(&source.root),
                rows,
                to,
                &Progress::default(),
                copy_new,
                || Choice::Skip,
            )
        };
        assert!(run(&public, &files).is_err());
        assert!(run(&branch, &files).is_err());
        assert!(!public.join("local").exists());
        assert_eq!(
            run(&dest, &files).unwrap(),
            Report {
                copied: 3,
                ..Report::default()
            }
        );
        for (name, payload) in [
            ("local", "personal"),
            ("loose", "public"),
            ("Shared/leaf", "nested"),
        ] {
            assert_eq!(fs::read_to_string(dest.join(name)).unwrap(), payload);
        }
        assert_eq!(
            run(&dest, &[branch.join("leaf"), f.0.join("out")])
                .unwrap()
                .failed,
            2
        );
        assert_eq!(fs::read_to_string(branch.join("leaf")).unwrap(), "nested");
    }

    #[cfg(unix)]
    #[test]
    fn public_replacement_link_is_rejected_at_paste() {
        let f = Fixture::new();
        let personal = f.0.join("Personal");
        let public = f.0.join("Public");
        fs::create_dir(&personal).unwrap();
        let source = PublicSource::new(&personal, &personal, &public).unwrap();
        let staged = source.icon(&public.join("file")).unwrap();
        fs::write(f.0.join("out/file"), b"unrelated").unwrap();
        std::os::unix::fs::symlink(f.0.join("out"), &public).unwrap();
        let result = paste_from(
            &personal,
            Some(&source.root),
            &[staged],
            &personal,
            &Progress::default(),
            copy_new,
            || Choice::Skip,
        )
        .unwrap();
        assert_eq!(result.failed, 1);
        assert!(!personal.join("file").exists());
    }

    #[test]
    fn mixed_batch_retains_conflicts_and_continues_after_missing_source() {
        let f = Fixture::new();
        let dest = f.0.join("out");
        let files = ["missing", "out", "conflict", "東京.txt"].map(|s| f.0.join(s));
        fs::write(&files[2], b"input").unwrap();
        fs::write(dest.join("conflict"), b"keep").unwrap();
        fs::write(&files[3], b"hello").unwrap();
        let progress = Progress::default();
        let r = batch(&f.0, &files, &dest, &progress, copy_new).unwrap();
        assert_eq!(
            r,
            Report {
                copied: 1,
                skipped: 1,
                failed: 2,
                cancelled: false
            }
        );
        assert_eq!(progress.processed.load(Ordering::Relaxed), 4);
        assert_eq!(fs::read(dest.join("conflict")).unwrap(), b"keep");
        assert_eq!(fs::read(dest.join("東京.txt")).unwrap(), b"hello");
        assert_eq!(
            batch(&f.0, &files, &dest, &progress, copy_new)
                .unwrap()
                .copied,
            0
        );
    }
    #[test]
    fn concurrent_creator_wins_without_truncation() {
        let f = Fixture::new();
        let src = f.0.join("a");
        fs::write(&src, b"input").unwrap();
        let dest = f.0.join("out");
        let r = batch(
            &f.0,
            &[src],
            &dest,
            &Progress::default(),
            |from, to, stop| {
                fs::write(to, b"winner")?;
                copy_new(from, to, stop)
            },
        )
        .unwrap();
        assert_eq!(r.skipped, 1);
        assert_eq!(fs::read(dest.join("a")).unwrap(), b"winner");
    }
    #[test]
    fn reveal_uses_committed_roots_and_waits_for_all_rows() {
        let f = Fixture::new();
        let dir = folder(&f);
        let to = f.0.join("out");
        let file = f.0.join("東京.bin");
        fs::write(&file, b"new").unwrap();
        fs::write(to.join("東京.bin"), b"old").unwrap();
        let progress = Progress::collecting();
        let report = paste(&f.0, &[file, dir], &to, &progress, copy_new, || {
            Choice::KeepBoth
        })
        .unwrap();
        assert_eq!(report.copied, 2);
        let names = progress.outputs.lock().unwrap().take().unwrap();
        assert_eq!(names, ["東京 (2).bin", "Bundle"].map(OsString::from));
        let mut rows = vec![to.join("Bundle"), to.join("東京.bin")];
        assert_eq!(output_rows(&rows, &names), None);
        rows.push(to.join("東京 (2).bin"));
        rows.sort();
        assert_eq!(output_rows(&rows, &names), Some(vec![0, 1]));
        assert_eq!(output_rows(&rows, &[]), None);
        assert_eq!(
            output_rows(&rows, &["Bundle".into(), "Bundle".into()]),
            None
        );
    }

    #[test]
    fn reveal_ignores_skips_failures_and_later_writes_after_input() {
        let f = Fixture::new();
        let to = f.0.join("out");
        let files = ["missing", "taken", "new"].map(|s| f.0.join(s));
        fs::write(&files[1], b"old").unwrap();
        fs::write(to.join("taken"), b"existing").unwrap();
        fs::write(&files[2], b"new").unwrap();
        let progress = Progress::collecting();
        let r = batch(&f.0, &files, &to, &progress, copy_new).unwrap();
        assert_eq!((r.copied, r.skipped, r.failed), (1, 1, 1));
        assert_eq!(
            progress.outputs.lock().unwrap().take().unwrap(),
            [OsString::from("new")]
        );
        progress.published(&to.join("later"));
        assert!(progress.outputs.lock().unwrap().is_none());
    }

    #[test]
    fn stop_retains_completed_files_and_prevents_next_write() {
        let f = Fixture::new();
        let files = ["a", "b"].map(|s| f.0.join(s));
        for file in &files {
            fs::write(file, b"data").unwrap();
        }
        let dest = f.0.join("out");
        let r = batch(
            &f.0,
            &files,
            &dest,
            &Progress::default(),
            |from, to, stop| {
                copy_new(from, to, stop)?;
                stop.store(true, Ordering::Relaxed);
                Ok(())
            },
        )
        .unwrap();
        assert!(r.cancelled);
        assert_eq!(r.copied, 1);
        assert!(dest.join("a").exists() && !dest.join("b").exists());
    }
    #[test]
    fn reject_parent_components_and_other_trees() {
        let f = Fixture::new();
        let other = Fixture::new();
        assert!(checked(&f.0, &other.0, true).is_err());
        let mut parent = f.0.join("out").into_os_string();
        parent.push(std::path::MAIN_SEPARATOR_STR);
        parent.push("..");
        assert!(checked(&f.0, Path::new(&parent), true).is_err());
        assert!(checked(&f.0, &f.0, false).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn reject_nested_link_even_if_target_inside() {
        let f = Fixture::new();
        let link = f.0.join("redirect");
        std::os::unix::fs::symlink(f.0.join("out"), &link).unwrap();
        assert!(checked(&f.0, &link, true).is_err());
    }

    fn folder(f: &Fixture) -> PathBuf {
        let dir = f.0.join("Bundle");
        fs::create_dir_all(dir.join("child/empty")).unwrap();
        fs::write(dir.join("child/東京.bin"), b"payload").unwrap();
        dir
    }

    #[test]
    fn tree_keeps_empty_directories_and_skips_an_existing_tree_as_a_unit() {
        let f = Fixture::new();
        let source = folder(&f);
        let dest = f.0.join("out");
        let inputs = [source.clone()];
        let run = || batch(&f.0, &inputs, &dest, &Progress::default(), copy_new).unwrap();
        assert_eq!(
            run(),
            Report {
                copied: 1,
                ..Report::default()
            }
        );
        assert!(dest.join("Bundle/child/empty").is_dir());
        assert_eq!(
            fs::read(dest.join("Bundle/child/東京.bin")).unwrap(),
            b"payload"
        );
        fs::write(source.join("later"), b"new").unwrap();
        assert_eq!(
            run(),
            Report {
                skipped: 1,
                ..Report::default()
            }
        );
        assert!(!dest.join("Bundle/later").exists());
        assert_eq!(dest.read_dir().unwrap().count(), 1);
    }

    #[test]
    fn tree_cannot_be_copied_into_itself_or_a_child() {
        let f = Fixture::new();
        let source = folder(&f);
        for dest in [&source, &source.join("child")] {
            let r = batch(
                &f.0,
                std::slice::from_ref(&source),
                dest,
                &Progress::default(),
                copy_new,
            )
            .unwrap();
            assert_eq!(r.failed, 1);
            assert!(!dest.join("Bundle").exists());
        }
    }

    #[test]
    fn late_tree_conflict_preserves_the_winner() {
        let f = Fixture::new();
        let dest = f.0.join("out");
        let winner = dest.join("Bundle");
        let r = batch(
            &f.0,
            &[folder(&f)],
            &dest,
            &Progress::default(),
            |from, to, stop| {
                copy_new(from, to, stop)?;
                fs::create_dir(&winner)?;
                fs::write(winner.join("keep"), b"winner")
            },
        )
        .unwrap();
        assert_eq!(r.skipped, 1);
        assert_eq!(dest.read_dir().unwrap().count(), 1);
        assert_eq!(fs::read(winner.join("keep")).unwrap(), b"winner");
        assert!(!winner.join("child").exists());
    }

    #[test]
    fn cancel_after_a_child_rolls_back_only_the_incomplete_tree() {
        let f = Fixture::new();
        let dest = f.0.join("out");
        let first = f.0.join("first");
        fs::write(&first, b"complete").unwrap();
        let r = batch(
            &f.0,
            &[first.clone(), folder(&f)],
            &dest,
            &Progress::default(),
            |from, to, stop| {
                copy_new(from, to, stop)?;
                if from != first {
                    stop.store(true, Ordering::Relaxed);
                }
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            r,
            Report {
                copied: 1,
                cancelled: true,
                ..Report::default()
            }
        );
        assert_eq!(dest.read_dir().unwrap().count(), 1);
        assert_eq!(fs::read(dest.join("first")).unwrap(), b"complete");
    }

    #[test]
    fn nested_read_failure_rolls_back_and_the_next_item_runs() {
        let f = Fixture::new();
        let dest = f.0.join("out");
        let last = f.0.join("last");
        fs::write(&last, b"ok").unwrap();
        let r = batch(
            &f.0,
            &[folder(&f), last.clone()],
            &dest,
            &Progress::default(),
            |from, to, stop| {
                if from == last {
                    copy_new(from, to, stop)
                } else {
                    Err(io::ErrorKind::PermissionDenied.into())
                }
            },
        )
        .unwrap();
        assert_eq!(
            r,
            Report {
                copied: 1,
                failed: 1,
                ..Report::default()
            }
        );
        assert_eq!(dest.read_dir().unwrap().count(), 1);
        assert_eq!(fs::read(dest.join("last")).unwrap(), b"ok");
    }

    #[test]
    fn traversal_budget_exhaustion_leaves_no_staging_folder() {
        let f = Fixture::new();
        let dest = f.0.join("out");
        let mut remaining = 2;
        let err = tree::copy_folder(
            &folder(&f),
            &dest.join("Bundle"),
            &mut remaining,
            &Progress::default(),
            &mut copy_new,
            |_| panic!("over-budget tree published"),
        )
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(remaining, 0);
        assert_eq!(dest.read_dir().unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn reject_link_within_a_source_tree_before_copy() {
        let f = Fixture::new();
        let source = folder(&f);
        std::os::unix::fs::symlink(&f.0, source.join("child/link")).unwrap();
        let dest = f.0.join("out");
        let r = batch(&f.0, &[source], &dest, &Progress::default(), |_, _, _| {
            panic!("unexpected write")
        })
        .unwrap();
        assert_eq!(r.failed, 1);
        assert_eq!(dest.read_dir().unwrap().count(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn native_cancel_callback_discards_partial_file() {
        let f = Fixture::new();
        let src = f.0.join("large.bin");
        let dest = f.0.join("out/large.bin");
        fs::write(&src, vec![37u8; 8 * 1024 * 1024]).unwrap();
        let err = copy_new(&src, &dest, &AtomicBool::new(true)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);
        assert!(!dest.exists());
        assert_eq!(src.metadata().unwrap().len(), 8 * 1024 * 1024);
    }

    #[test]
    fn number_files_without_taking_other_selected_names() {
        let f = Fixture::new();
        let dest = f.0.join("out");
        let paths = ["東京.tar.gz", "東京.tar (2).gz", ".env", "plain"].map(|n| f.0.join(n));
        for (i, p) in paths.iter().enumerate() {
            fs::write(p, [i as u8]).unwrap();
        }
        for name in ["東京.tar.gz", ".env", "plain"] {
            fs::write(dest.join(name), b"old").unwrap();
        }
        let mut asks = 0;
        let result = paste(&f.0, &paths, &dest, &Progress::default(), copy_new, || {
            asks += 1;
            Choice::KeepBoth
        })
        .unwrap();
        assert_eq!(asks, 1);
        assert_eq!(
            result,
            Report {
                copied: 4,
                ..Report::default()
            }
        );
        for (i, name) in [
            "東京.tar (3).gz",
            "東京.tar (2).gz",
            ".env (2)",
            "plain (2)",
        ]
        .iter()
        .enumerate()
        {
            assert_eq!(fs::read(dest.join(name)).unwrap(), [i as u8]);
        }
        assert_eq!(fs::read(dest.join("東京.tar.gz")).unwrap(), b"old");
    }

    #[test]
    fn cancel_at_first_conflict_retains_completed_and_stops_the_batch() {
        let f = Fixture::new();
        let dest = f.0.join("out");
        let paths = ["first", "existing", "last"].map(|n| f.0.join(n));
        for p in &paths {
            fs::write(p, b"new").unwrap();
        }
        fs::write(dest.join("existing"), b"old").unwrap();
        let r = paste(&f.0, &paths, &dest, &Progress::default(), copy_new, || {
            Choice::Cancel
        })
        .unwrap();
        assert_eq!(
            r,
            Report {
                copied: 1,
                cancelled: true,
                ..Report::default()
            }
        );
        assert_eq!(fs::read(dest.join("existing")).unwrap(), b"old");
        assert_eq!(fs::read(dest.join("first")).unwrap(), b"new");
        assert!(!dest.join("last").exists());
    }

    #[test]
    fn race_retries_exclusive_create_without_overwriting_either_winner() {
        let f = Fixture::new();
        let dest = f.0.join("out");
        let from = f.0.join("test.txt");
        fs::write(&from, b"source").unwrap();
        let mut attempts = 0;
        let r = paste(
            &f.0,
            &[from],
            &dest,
            &Progress::default(),
            |src, to, stop| {
                attempts += 1;
                if attempts < 3 {
                    fs::write(to, [attempts])?;
                }
                copy_new(src, to, stop)
            },
            || Choice::KeepBoth,
        )
        .unwrap();
        assert_eq!(r.copied, 1);
        assert_eq!(fs::read(dest.join("test.txt")).unwrap(), [1]);
        assert_eq!(fs::read(dest.join("test (2).txt")).unwrap(), [2]);
        assert_eq!(fs::read(dest.join("test (3).txt")).unwrap(), b"source");
    }

    #[test]
    fn late_folder_conflict_reuses_staged_tree_and_preserves_dotted_name() {
        let f = Fixture::new();
        let dest = f.0.join("out");
        let src = f.0.join("data.v1");
        fs::rename(folder(&f), &src).unwrap();
        let mut writes = 0;
        let r = paste(
            &f.0,
            &[src],
            &dest,
            &Progress::default(),
            |from, to, stop| {
                writes += 1;
                copy_new(from, to, stop)?;
                fs::create_dir(dest.join("data.v1"))
            },
            || Choice::KeepBoth,
        )
        .unwrap();
        assert_eq!(writes, 1);
        assert_eq!(r.copied, 1);
        assert_eq!(dest.join("data.v1").read_dir().unwrap().count(), 0);
        assert_eq!(
            fs::read(dest.join("data.v1 (2)/child/東京.bin")).unwrap(),
            b"payload"
        );
        assert!(dest.join("data.v1 (2)/child/empty").is_dir());
        assert_eq!(dest.read_dir().unwrap().count(), 2);
    }

    #[test]
    fn skip_is_per_paste_and_keeps_copying_nonconflicting_items() {
        let f = Fixture::new();
        let dest = f.0.join("out");
        let paths = ["a", "b", "c"].map(|n| f.0.join(n));
        for p in &paths {
            fs::write(p, b"new").unwrap();
        }
        for name in ["a", "b"] {
            fs::write(dest.join(name), b"old").unwrap();
        }
        let mut asks = 0;
        let r = paste(&f.0, &paths, &dest, &Progress::default(), copy_new, || {
            asks += 1;
            Choice::Skip
        })
        .unwrap();
        assert_eq!(asks, 1);
        assert_eq!((r.copied, r.skipped), (1, 2));
        let r = paste(&f.0, &paths, &dest, &Progress::default(), copy_new, || {
            asks += 1;
            Choice::KeepBoth
        })
        .unwrap();
        assert_eq!(asks, 2);
        assert_eq!(r.copied, 3);
        assert_eq!(fs::read(dest.join("a")).unwrap(), b"old");
    }
}
