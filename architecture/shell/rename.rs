// Rename accepts one component. It never passes edit text to navigation.
fn valid(name: &str) -> bool {
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name.encode_utf16().count() > 255
        || name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*'])
        || name.chars().any(char::is_control)
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "NUL" | "AUX" | "CONIN$" | "CONOUT$"
    ) {
        return false;
    }
    !matches!(
        stem.strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT")),
        Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
    )
}

fn highlight(name: &str, directory: bool) -> usize {
    let stem = if directory {
        name
    } else {
        name.rsplit_once('.')
            .filter(|(base, _)| !base.is_empty())
            .map_or(name, |(base, _)| base)
    };
    stem.encode_utf16().count()
}

use std::path::{Path, PathBuf};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FileId {
    volume: u64,
    id: [u8; 16],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Identity {
    file: FileId,
    created: u64,
}

#[path = "private_move.rs"]
mod moves;
#[cfg(windows)]
pub(crate) use moves::recovery::{journal_absent, recover};

struct Change {
    before: PathBuf,
    after: PathBuf,
    identity: Identity,
}

// Keep one chronological sequence. A paste owns its snapshot, while a
// rename needs only the two paths and the identity of the renamed item.
enum Edit<T> {
    Rename(Change),
    Move(moves::Movement),
    Paste(T),
}

#[derive(Default)]
pub(crate) struct Journal<T> {
    done: Vec<Edit<T>>,
    undone: Vec<Edit<T>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Undo,
    Redo,
}

pub fn shortcut(ctrl: bool, key: usize) -> Option<Direction> {
    match (ctrl, key) {
        (true, 0x5a) => Some(Direction::Undo),
        (true, 0x59) => Some(Direction::Redo),
        _ => None,
    }
}

impl<T> Journal<T> {
    const LIMIT: usize = 32;
    pub(crate) const PASTES: usize = 8;

    pub(crate) fn clear(&mut self) {
        self.done.clear();
        self.undone.clear();
    }

    fn push(&mut self, edit: Edit<T>) {
        self.undone.clear();
        if self.done.len() == Self::LIMIT {
            self.done.remove(0);
        }
        self.done.push(edit);
    }

    pub(crate) fn paste(&mut self, receipt: T) {
        // Evict through the oldest paste so undo can never jump across
        // a dropped edit. Retain all more recent renames and pastes.
        let mut pastes = self
            .done
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, edit)| matches!(edit, Edit::Paste(_)));
        if let Some((index, _)) = pastes.nth(Self::PASTES - 1) {
            self.done.drain(..=index);
        }
        self.push(Edit::Paste(receipt));
    }

    fn source(&mut self, direction: Direction) -> &mut Vec<Edit<T>> {
        match direction {
            Direction::Undo => &mut self.done,
            Direction::Redo => &mut self.undone,
        }
    }

    pub(crate) fn ensure_available(&mut self, direction: Direction) -> Result<(), &'static str> {
        if self.source(direction).is_empty() {
            return Err(match direction {
                Direction::Undo => "Nothing to undo",
                Direction::Redo => "Nothing to redo",
            });
        }
        Ok(())
    }

    // Check the next edit without consuming it or skipping a rename.
    pub(crate) fn top_paste(&self, direction: Direction) -> Option<&T> {
        let stack = match direction {
            Direction::Undo => &self.done,
            Direction::Redo => &self.undone,
        };
        match stack.last()? {
            Edit::Paste(record) => Some(record),
            Edit::Rename(_) | Edit::Move(_) => None,
        }
    }

    // Only one worker can borrow a paste. Other commands are gated by Shelf.
    pub(crate) fn take_paste(&mut self, direction: Direction) -> Option<T> {
        self.top_paste(direction)?;
        match self.source(direction).pop() {
            Some(Edit::Paste(record)) => Some(record),
            _ => unreachable!(),
        }
    }

    pub(crate) fn finish_paste(&mut self, direction: Direction, success: bool, item: T) {
        let stack = match (direction, success) {
            (Direction::Undo, true) | (Direction::Redo, false) => &mut self.undone,
            (Direction::Redo, true) | (Direction::Undo, false) => &mut self.done,
        };
        stack.push(Edit::Paste(item));
    }

    fn record(&mut self, before: &Path, after: &Path, identity: Option<Identity>) {
        if before == after {
            return;
        }
        let Some(identity) = identity else {
            self.clear();
            return;
        };
        self.push(Edit::Rename(Change {
            before: before.to_owned(),
            after: after.to_owned(),
            identity,
        }));
    }

    fn replay(
        &mut self,
        direction: Direction,
        folder: &Path,
        apply: impl FnOnce(&Path, &str, Identity) -> Result<PathBuf, &'static str>,
    ) -> Result<(PathBuf, PathBuf), &'static str> {
        self.ensure_available(direction)?;
        let (source, target) = match direction {
            Direction::Undo => (&mut self.done, &mut self.undone),
            Direction::Redo => (&mut self.undone, &mut self.done),
        };
        let Some(Edit::Rename(entry)) = source.last() else {
            return Err("Paste pending");
        };
        let (from, to) = match direction {
            Direction::Undo => (&entry.after, &entry.before),
            Direction::Redo => (&entry.before, &entry.after),
        };
        if from.parent() != Some(folder) || to.parent() != Some(folder) {
            return Err("Folder changed");
        }
        let name = to
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("Invalid name")?;
        // Only a successful, identity-checked rename advances history.
        let new = apply(from, name, entry.identity)?;
        let old = from.clone();
        target.push(source.pop().unwrap());
        Ok((old, new))
    }
}

#[cfg(any(windows, test))]
#[path = "rename_worker.rs"]
mod worker;

#[cfg(windows)]
pub mod native {
    use super::*;
    use crate::{
        address,
        transfer::native::{MoveMode, Replayed, Scope, Shelf},
        wide, SendMessageW, SetFocus, SetWindowTextW, H,
    };
    use std::{
        fs::{File, OpenOptions},
        io,
        mem::size_of,
        os::windows::{
            fs::{MetadataExt, OpenOptionsExt},
            io::AsRawHandle,
        },
    };
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandleEx(file: H, class: u32, info: *mut FileId, size: u32) -> i32;
        fn GetFinalPathNameByHandleW(file: H, buf: *mut u16, len: u32, flags: u32) -> u32;
        pub(super) fn SetFileInformationByHandle(
            file: H,
            class: u32,
            info: *const u8,
            size: u32,
        ) -> i32;
    }

    // FILE_RENAME_INFO with a variable-length UTF-16 tail.
    #[repr(C)]
    struct Info {
        replace: u32,
        root: H,
        bytes: u32,
        name: [u16; 1],
    }

    pub(crate) fn file_id(handle: H) -> Option<FileId> {
        let mut file = FileId::default();
        let ok = unsafe {
            GetFileInformationByHandleEx(
                handle,
                18, // FileIdInfo
                &mut file,
                size_of::<FileId>() as u32,
            )
        };
        if ok == 0 || file.id == [0; 16] {
            return None;
        }
        Some(file)
    }
    pub(crate) fn matches_path(handle: H, path: &Path) -> bool {
        let expected = wide(path);
        let mut buf = vec![0u16; expected.len()];
        let n = unsafe { GetFinalPathNameByHandleW(handle, buf.as_mut_ptr(), buf.len() as u32, 0) };
        n as usize + 1 == expected.len() && buf == expected
    }
    pub(crate) fn move_exclusive(handle: H, target: &Path) -> Result<(), &'static str> {
        move_when_ready(handle, target, || Ok(()))
    }
    pub(super) fn move_when_ready(
        handle: H,
        target: &Path,
        commit: impl FnOnce() -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        if target.symlink_metadata().is_ok() {
            return Err("Name exists");
        }
        let units = wide(target);
        let bytes = (units.len() - 1) * 2;
        // Aligned, zeroed allocation leaves ReplaceIfExists false and
        // RootDirectory null. Include room for the UTF-16 terminator.
        let size = size_of::<Info>() + units.len() * 2;
        let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
        let info = storage.as_mut_ptr().cast::<Info>();
        commit()?;
        let ok = unsafe {
            (*info).bytes = bytes as u32;
            std::ptr::copy_nonoverlapping(
                units.as_ptr(),
                std::ptr::addr_of_mut!((*info).name).cast::<u16>(),
                units.len(),
            );
            SetFileInformationByHandle(handle, 3, info.cast(), size as u32)
        };
        if ok == 0 {
            return Err(
                if io::Error::last_os_error().kind() == io::ErrorKind::AlreadyExists {
                    "Name exists"
                } else {
                    "Move failed"
                },
            );
        }
        Ok(())
    }

    struct Draft {
        file: File,
        original: PathBuf,
        resolved: PathBuf,
        directory: bool,
    }

    impl Draft {
        fn open(scope: &Scope, path: &Path) -> Option<Self> {
            let (resolved, directory) = scope.source(path)?;
            path.file_name()?.to_str()?;
            // DELETE | FILE_READ_ATTRIBUTES, shared read/write/delete. Open the
            // reparse point itself and allow a directory handle.
            let file = OpenOptions::new()
                .access_mode(0x10080)
                .share_mode(7)
                .custom_flags(0x02200000)
                .open(&resolved)
                .ok()?;
            let draft = Self {
                file,
                original: path.to_owned(),
                resolved,
                directory,
            };
            draft.matches().then_some(draft)
        }
        // Query the exact handle being renamed. Avoid holding DELETE access
        // across commands, which could block readers of the new path.
        fn identity(&self) -> Option<Identity> {
            let file = file_id(self.file.as_raw_handle() as H)?;
            Some(Identity {
                file,
                created: self.file.metadata().ok()?.creation_time(),
            })
        }
        fn matches(&self) -> bool {
            matches_path(self.file.as_raw_handle() as H, &self.resolved)
        }
        fn apply(
            &self,
            scope: &Scope,
            name: &str,
            commit: impl FnOnce() -> Result<(), &'static str>,
        ) -> Result<PathBuf, &'static str> {
            if !valid(name) {
                return Err("Invalid name");
            }
            if !self.matches()
                || !scope
                    .source(&self.original)
                    .is_some_and(|(p, d)| p == self.resolved && d == self.directory)
            {
                return Err("Source changed");
            }
            let next = self.original.with_file_name(name);
            if next == self.original {
                return Ok(next);
            }
            let target = self.resolved.with_file_name(name);
            move_when_ready(self.file.as_raw_handle() as H, &target, commit)?;
            Ok(next)
        }
    }

    pub(crate) fn replay<T>(
        history: &mut Journal<T>,
        scope: &Scope,
        folder: &Path,
        direction: Direction,
        verified: impl FnOnce(),
        commit: impl FnOnce() -> Result<(), &'static str>,
    ) -> Result<Replayed, &'static str> {
        if matches!(history.source(direction).last(), Some(Edit::Move(_))) {
            return moves::native::replay(history, scope, folder, direction, commit);
        }
        let mut resolved = None;
        let (old, new) = history.replay(direction, folder, |from, name, expected| {
            let draft = Draft::open(scope, from).ok_or("Rename unavailable")?;
            if draft.identity() != Some(expected) {
                return Err("Source changed");
            }
            verified();
            let next = draft.apply(scope, name, commit)?;
            resolved = Some(draft.resolved);
            Ok(next)
        })?;
        Ok(Replayed::Rename {
            old,
            new,
            resolved: resolved.unwrap(),
        })
    }

    use crate::transfer::Gate;
    use std::{
        sync::{
            mpsc::{self, Receiver, TryRecvError},
            Arc,
        },
        thread::JoinHandle,
    };
    const EDIT_TIMER: usize = 5;
    const EM_SETREADONLY: u32 = 0x00cf;
    #[link(name = "user32")]
    extern "system" {
        fn KillTimer(frame: H, id: usize) -> i32;
    }

    pub enum ChangeView {
        Rename(PathBuf, PathBuf),
        Move(Vec<PathBuf>),
    }

    enum Update {
        Cut(moves::Cut),
        Moved(moves::Movement),
        Opened(Draft),
        Applied(Arc<Draft>, PathBuf, Option<Identity>),
    }
    type Outcome = Result<Update, &'static str>;

    struct Completion {
        outcome: Outcome,
        #[cfg(load_probe)]
        times: [std::time::Instant; 3],
    }

    #[cfg(load_probe)]
    #[link(name = "user32")]
    extern "system" {
        fn GetPropW(h: H, name: *const u16) -> H;
        fn SetPropW(h: H, name: *const u16, value: H) -> i32;
    }

    #[cfg(load_probe)]
    impl Completion {
        unsafe fn report(&self, frame: H, fresh: bool) {
            let [sent, start, end] = self.times;
            let received = std::time::Instant::now();
            for (phase, interval) in [
                ("Dispatch", start - sent),
                ("Work", end - start),
                ("Delivery", received - end),
            ] {
                let key = wide(format!("Lacksan.Edit.{phase}"));
                SetPropW(frame, key.as_ptr(), interval.as_micros() as H + 1);
            }
            SetPropW(
                frame,
                wide("Lacksan.Edit.Observed").as_ptr(),
                if fresh { 1 } else { 2 },
            );
        }
    }

    struct Pending {
        gate: Arc<Gate>,
        done: Receiver<Completion>,
        worker: Option<JoinHandle<()>>,
        visible: bool,
        transfer: bool,
        track: bool,
    }

    impl Drop for Pending {
        fn drop(&mut self) {
            self.gate.cancel();
            // On shutdown let a move that already won the gate finish.
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }

    #[derive(Default)]
    pub struct Editor {
        cut: Option<moves::Cut>,
        draft: Option<Arc<Draft>>,
        // Field order ensures cancellation precedes joining the resident thread.
        work: Option<Pending>,
        dispatcher: worker::Dispatcher,
        pub notice: Option<&'static str>,
    }

    impl Editor {
        pub fn busy(&self) -> bool {
            self.work.is_some()
        }

        pub fn active(&self) -> bool {
            self.draft.is_some()
        }

        pub fn opening(&self) -> bool {
            !self.active() && self.work.as_ref().is_some_and(|w| w.visible && !w.transfer)
        }

        pub fn forget(&mut self) {
            if let Some(work) = &mut self.work {
                work.track = false;
                work.visible = false;
                work.gate.cancel();
            }
            self.notice = None;
        }

        fn start(&mut self, frame: H, run: impl FnOnce(&Gate) -> Outcome + Send + 'static) -> bool {
            let gate = Arc::new(Gate::default());
            let check = gate.clone();
            let (tx, done) = mpsc::channel();
            self.notice = Some("Rename unavailable");
            if unsafe { crate::SetTimer(frame, EDIT_TIMER, 50, 0) } == 0 {
                return false;
            }
            #[cfg(load_probe)]
            let reuse = unsafe { GetPropW(frame, wide("Lacksan.Edit.Strategy").as_ptr()) != 1 };
            #[cfg(not(load_probe))]
            let reuse = true;
            #[cfg(load_probe)]
            let sent = std::time::Instant::now();
            let Ok(worker) = self.dispatcher.submit(reuse, move || {
                #[cfg(load_probe)]
                let start = std::time::Instant::now();
                let outcome = check.check().and_then(|_| run(&check));
                let done = Completion {
                    outcome,
                    #[cfg(load_probe)]
                    times: [sent, start, std::time::Instant::now()],
                };
                if tx.send(done).is_ok() {
                    unsafe {
                        crate::PostMessageW(frame, 0, 0, 0);
                    }
                }
            }) else {
                unsafe {
                    KillTimer(frame, EDIT_TIMER);
                }
                return false;
            };
            self.work = Some(Pending {
                gate,
                done,
                worker,
                visible: true,
                transfer: false,
                track: true,
            });
            self.notice = Some("Checking rename");
            true
        }

        pub fn clear_cut(&mut self) {
            self.cut = None;
        }
        pub fn cancel_cut(&mut self) -> bool {
            if let Some(work) = &self.work {
                if !work.transfer {
                    return false;
                }
                work.gate.cancel();
                if work.gate.check().is_ok() {
                    self.notice = Some("Finishing move");
                    return true;
                }
            } else if self.cut.is_none() {
                return false;
            }
            self.clear_cut();
            self.notice = Some("Cut cancelled");
            true
        }

        fn transfer(
            &mut self,
            frame: H,
            label: &'static str,
            run: impl FnOnce(&Gate) -> Outcome + Send + 'static,
        ) {
            if self.start(frame, run) {
                self.work.as_mut().unwrap().transfer = true;
                self.notice = Some(label);
            } else {
                self.notice = Some("Move unavailable");
            }
        }

        pub fn cut(&mut self, frame: H, shelf: &mut Shelf, paths: Vec<PathBuf>) {
            if shelf.moves == MoveMode::Off || self.busy() || self.active() {
                return;
            }
            let Some(scope) = shelf.scope().cloned() else {
                return;
            };
            shelf.clear_staged();
            self.clear_cut();
            let batch = matches!(shelf.moves, MoveMode::Batch | MoveMode::Journal);
            if paths.is_empty() || paths.len() > shelf.moves.limit() {
                self.notice = Some(if batch {
                    "Select 1 to 32 items"
                } else {
                    "Select one file"
                });
                return;
            }
            self.transfer(frame, "Checking selection", move |gate| {
                let cut = moves::native::capture(&scope, paths, batch)?;
                gate.check()?;
                Ok(Update::Cut(cut))
            });
        }

        pub fn paste_cut(&mut self, frame: H, shelf: &Shelf, folder: &Path) -> bool {
            let Some(cut) = self.cut.clone() else {
                return false;
            };
            if self.busy() || self.active() || shelf.moves == MoveMode::Off {
                return true;
            }
            let Some(scope) = shelf.scope().cloned() else {
                return true;
            };
            let folder = folder.to_owned();
            self.transfer(frame, "Moving selection", move |gate| {
                moves::native::paste(
                    &scope,
                    cut,
                    &folder,
                    || {
                        #[cfg(load_probe)]
                        if folder.ends_with("HoldMove") {
                            crate::hold_probe(frame, 21);
                        }
                        gate.commit()
                    },
                    || {
                        #[cfg(load_probe)]
                        if folder.ends_with("RaceMove") {
                            crate::hold_probe(frame, 22);
                        }
                        #[cfg(load_probe)]
                        if folder.ends_with("CrashMove") {
                            crate::hold_probe(frame, 24);
                        }
                        #[cfg(load_probe)]
                        if folder.ends_with("SplitMove") {
                            crate::hold_probe(frame, 23);
                        }
                    },
                )
                .map(Update::Moved)
            });
            true
        }

        pub fn begin(&mut self, frame: H, shelf: &Shelf, path: Option<&PathBuf>) {
            if self.busy() {
                return;
            }
            let Some(path) = path.cloned() else {
                self.notice = Some("Select one item");
                return;
            };
            let Some(scope) = shelf.scope().cloned() else {
                self.notice = Some("Rename unavailable");
                return;
            };
            self.start(frame, move |_| {
                #[cfg(load_probe)]
                if path.ends_with("DelayOpen") {
                    crate::hold_probe(frame, 13);
                }
                Draft::open(&scope, &path)
                    .map(Update::Opened)
                    .ok_or("Rename unavailable")
            });
        }

        pub unsafe fn commit(&mut self, frame: H, shelf: &Shelf, field: H) {
            if self.busy() {
                return;
            }
            let (Some(draft), Some(scope)) = (self.draft.clone(), shelf.scope().cloned()) else {
                self.notice = Some("Rename unavailable");
                return;
            };
            let name = address::read(field);
            if !valid(&name) {
                self.notice = Some("Invalid name");
                address::select(field);
                return;
            }
            if self.start(frame, move |gate| {
                #[cfg(load_probe)]
                if draft.original.ends_with("DelayApply") {
                    crate::hold_probe(frame, 14);
                }
                let next = draft.apply(&scope, &name, || gate.commit())?;
                let identity = draft.identity();
                Ok(Update::Applied(draft, next, identity))
            }) {
                // Freeze the submitted text while still accepting Escape and Tab.
                SendMessageW(field, EM_SETREADONLY, 1, 0);
            }
        }

        pub unsafe fn poll(
            &mut self,
            frame: H,
            shelf: &mut Shelf,
            label: H,
            field: H,
            folder: &Path,
        ) -> Option<(ChangeView, bool)> {
            let result = match self.work.as_ref()?.done.try_recv() {
                Ok(result) => {
                    #[cfg(load_probe)]
                    if matches!(result.outcome, Ok(Update::Applied(..))) {
                        result.report(frame, self.work.as_ref()?.worker.is_some());
                    }
                    result.outcome
                }
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => Err("Rename unavailable"),
            };
            KillTimer(frame, EDIT_TIMER);
            let work = self.work.take()?;
            #[cfg(load_probe)]
            {
                SetPropW(frame, wide("Lacksan.Edit.Complete").as_ptr(), 1);
            }
            match result {
                Ok(Update::Cut(cut)) if work.visible && work.gate.check().is_ok() => {
                    self.notice = Some(if cut.single_file() {
                        "1 ready to move"
                    } else {
                        "Selection ready to move"
                    });
                    self.cut = Some(cut);
                }
                Ok(Update::Moved(movement)) => {
                    self.clear_cut();
                    if work.track {
                        let rows = movement.selected();
                        self.notice = Some(if movement.cut.single_file() {
                            "File moved"
                        } else {
                            "Selection moved"
                        });
                        shelf.history.push(Edit::Move(movement));
                        return Some((ChangeView::Move(rows), work.visible));
                    }
                }
                Err(moves::SPLIT) => {
                    self.clear_cut();
                    shelf.history.clear();
                    self.notice = Some(moves::SPLIT);
                }
                Err(_) if work.transfer && work.visible && work.gate.check().is_err() => {
                    self.notice = Some("Cut cancelled");
                }
                Ok(Update::Opened(draft))
                    if work.visible && draft.original.parent() == Some(folder) =>
                {
                    let name = draft.original.file_name()?.to_str()?;
                    SetWindowTextW(label, wide("&Rename").as_ptr());
                    SetWindowTextW(field, wide(name).as_ptr());
                    SetFocus(field);
                    SendMessageW(field, 0xb1, 0, highlight(name, draft.directory) as H);
                    self.draft = Some(Arc::new(draft));
                    self.notice = Some("Enter to rename");
                }
                Ok(Update::Applied(draft, next, identity)) => {
                    // A late Escape can dismiss the editor after the atomic move.
                    // Always rebase staged paths, even after navigation.
                    shelf.renamed(
                        &draft.resolved,
                        &draft.resolved.with_file_name(next.file_name()?),
                    );
                    if work.track {
                        shelf.history.record(&draft.original, &next, identity);
                    }
                    if work.visible {
                        self.close(label, field, folder);
                    }
                    if work.track {
                        return Some((
                            ChangeView::Rename(draft.original.clone(), next),
                            work.visible,
                        ));
                    }
                }
                Err(message) if work.visible => {
                    self.notice = Some(message);
                    if self.active() {
                        SendMessageW(field, EM_SETREADONLY, 0, 0);
                        address::select(field);
                    }
                }
                _ => (),
            }
            None
        }

        pub unsafe fn close(&mut self, label: H, field: H, folder: &Path) {
            if let Some(work) = &mut self.work {
                work.visible = false;
                work.gate.cancel();
            }
            if self.draft.take().is_some() {
                SendMessageW(field, EM_SETREADONLY, 0, 0);
                SetWindowTextW(label, wide("&Address").as_ptr());
                address::set(field, folder);
            }
            self.notice = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: Identity = Identity {
        file: FileId {
            volume: 7,
            id: [42; 16],
        },
        created: 1,
    };

    fn simulate(from: &Path, name: &str, id: Identity) -> Result<PathBuf, &'static str> {
        assert_eq!(id, ID);
        Ok(from.with_file_name(name))
    }

    #[test]
    fn ctrl_shortcuts_leave_plain_keys_alone() {
        assert_eq!(shortcut(true, 0x5a), Some(Direction::Undo));
        assert_eq!(shortcut(true, 0x59), Some(Direction::Redo));
        assert_eq!(shortcut(false, 0x5a), None);
        assert_eq!(shortcut(true, 0x56), None);
    }

    #[test]
    fn replay_requires_same_folder_and_commits_only_on_success() {
        use Direction::*;
        let mut log = Journal::<usize>::default();
        let dir = Path::new("dir");
        let a = dir.join("a");
        let b = dir.join("b");
        let c = dir.join("c");
        log.record(&a, &b, Some(ID));
        log.record(&b, &c, Some(ID));
        assert_eq!(
            log.replay(Undo, Path::new("elsewhere"), simulate),
            Err("Folder changed")
        );
        assert_eq!(
            log.replay(Undo, dir, |_, _, _| Err("Name exists")),
            Err("Name exists")
        );
        assert_eq!(
            log.replay(Undo, dir, simulate).unwrap(),
            (c.clone(), b.clone())
        );
        assert_eq!(
            log.replay(Undo, dir, simulate).unwrap(),
            (b.clone(), a.clone())
        );
        log.record(&a, &a, None);
        assert_eq!(
            log.replay(Redo, dir, simulate).unwrap(),
            (a.clone(), b.clone())
        );
        log.record(&b, &a, Some(ID));
        assert_eq!(log.replay(Redo, dir, simulate), Err("Nothing to redo"));
        assert_eq!(log.replay(Undo, dir, simulate).unwrap(), (a, b));
    }

    #[test]
    fn bounded_history_and_missing_identity_breaks_chain() {
        use Direction::*;
        let mut log = Journal::<usize>::default();
        let dir = Path::new("dir");
        for i in 0..40 {
            log.record(
                &dir.join(i.to_string()),
                &dir.join((i + 1).to_string()),
                Some(ID),
            );
        }
        for i in (8..40).rev() {
            assert_eq!(
                log.replay(Undo, dir, simulate).unwrap().1,
                dir.join(i.to_string())
            );
        }
        assert_eq!(log.replay(Undo, dir, simulate), Err("Nothing to undo"));
        log.replay(Redo, dir, simulate).unwrap();
        log.record(&dir.join("9"), &dir.join("new"), None);
        assert_eq!(log.replay(Redo, dir, simulate), Err("Nothing to redo"));
        assert_eq!(log.replay(Undo, dir, simulate), Err("Nothing to undo"));
    }
    #[test]
    fn inspecting_a_destination_never_advances_or_skips_history() {
        use Direction::*;
        let mut log = Journal::default();
        log.paste(1);
        log.record(Path::new("a"), Path::new("b"), Some(ID));
        log.paste(2);
        assert_eq!(log.top_paste(Undo), Some(&2));
        assert_eq!(log.top_paste(Redo), None);
        let item = log.take_paste(Undo).unwrap();
        log.finish_paste(Undo, true, item);
        assert_eq!(log.top_paste(Undo), None);
        assert_eq!(log.top_paste(Redo), Some(&2));
        assert_eq!(log.take_paste(Redo), Some(2));
    }

    #[test]
    fn alternating_edits_never_skip_a_failed_step() {
        use Direction::*;
        let mut log = Journal::default();
        let dir = Path::new("dir");
        let a = dir.join("a");
        let b = dir.join("b");
        log.paste(1);
        log.record(&a, &b, Some(ID));
        log.paste(2);
        assert_eq!(log.replay(Undo, dir, simulate), Err("Paste pending"));
        let item = log.take_paste(Undo).unwrap();
        assert_eq!(item, 2);
        log.finish_paste(Undo, false, item);
        assert_eq!(log.take_paste(Undo), Some(2));
        log.finish_paste(Undo, true, item);
        assert_eq!(
            log.replay(Undo, dir, |_, _, _| Err("Name exists")),
            Err("Name exists")
        );
        assert_eq!(log.take_paste(Undo), None);
        assert_eq!(
            log.replay(Undo, dir, simulate).unwrap(),
            (b.clone(), a.clone())
        );
        assert_eq!(log.take_paste(Undo), Some(1));
        log.finish_paste(Undo, true, 1);
        assert_eq!(log.take_paste(Redo), Some(1));
        log.finish_paste(Redo, true, 1);
        assert_eq!(log.take_paste(Redo), None);
        assert_eq!(log.replay(Redo, dir, simulate).unwrap(), (a, b));
        assert_eq!(log.take_paste(Redo), Some(2));
    }

    #[test]
    fn new_edits_discard_the_other_kinds_redo_and_untracked_edits_clear_both() {
        use Direction::*;
        let mut log = Journal::default();
        let dir = Path::new("dir");
        let a = dir.join("a");
        let b = dir.join("b");
        log.paste(1);
        let item = log.take_paste(Undo).unwrap();
        log.finish_paste(Undo, true, item);
        log.record(&a, &b, Some(ID));
        assert_eq!(log.take_paste(Redo), None);
        log.replay(Undo, dir, simulate).unwrap();
        log.paste(2);
        assert_eq!(log.replay(Redo, dir, simulate), Err("Nothing to redo"));
        log.record(&a, &b, Some(ID));
        log.replay(Undo, dir, simulate).unwrap();
        log.record(&a, &b, None);
        assert_eq!(log.take_paste(Undo), None);
        assert_eq!(log.replay(Redo, dir, simulate), Err("Nothing to redo"));
    }

    #[test]
    fn ninth_paste_discards_prefix_through_first_paste_only() {
        use Direction::*;
        let mut log = Journal::default();
        let dir = Path::new("dir");
        log.record(&dir.join("a"), &dir.join("b"), Some(ID));
        log.paste(0);
        log.record(&dir.join("b"), &dir.join("c"), Some(ID));
        for i in 1..=8 {
            log.paste(i);
        }
        for i in (1..=8).rev() {
            assert_eq!(log.take_paste(Undo), Some(i));
            log.finish_paste(Undo, true, i);
        }
        assert_eq!(log.replay(Undo, dir, simulate).unwrap().1, dir.join("b"));
        assert_eq!(log.replay(Undo, dir, simulate), Err("Nothing to undo"));
    }

    #[test]
    fn one_component_only() {
        for bad in [
            "",
            ".",
            "..",
            "x.",
            "a ",
            "a/b",
            "a\\b",
            "x:y",
            "D:\\path",
            "a\0b",
            "*",
            "a?",
            "a\nb",
            "Nul.txt",
            "CoN .log",
            "lpt².txt",
            "COM9",
            "conout$",
        ] {
            assert!(!valid(bad), "{bad:?}");
        }
        for good in ["東京 1.txt", ".env", "a.b.c", "COM10", "auxiliary"] {
            assert!(valid(good));
        }
        assert!(valid(&"a".repeat(255)));
        assert!(!valid(&"🌲".repeat(128)));
    }
    #[test]
    fn stem_selection_uses_utf16_units_and_preserves_folder_dots() {
        assert_eq!(highlight("🌲.tar.gz", false), 6);
        assert_eq!(highlight(".env", false), 4);
        assert_eq!(highlight("v1.2", true), 4);
    }
}
