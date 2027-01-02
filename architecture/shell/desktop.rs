#![cfg_attr(not(test), windows_subsystem = "windows")]
mod address;
mod appearance;
mod directory_events;
mod display;
mod drop_window;
mod folder_items;
mod folder_load;
mod folder_watch;
mod geometry;
mod grid_drag;
mod icon_grid;
mod ime;
mod keyboard;
mod live_status;
use live_status::Status;
const LOAD_READY: u32 = 0x8000 + 45;
use std::{
    ffi::OsStr,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::null,
};
mod navigation;
mod notification_ui;
mod notifications;
use navigation::{Action, History};
use notifications::Notice;
mod placement;
mod program_watch;
mod programs;
mod rename;
mod resume;
mod search_ui;
mod settings;
mod task_events;
mod tasks;
mod topology;
mod transfer;
use transfer::native::{ClipboardMode, MoveMode, Replayed, Shelf};
mod virtual_list;
use std::rc::Rc;
use tasks::{Task, SLOTS};
type H = isize;
#[link(name = "user32")]
extern "system" {
    fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: H,
        menu: H,
        instance: H,
        data: *const u8,
    ) -> H;
    fn SendMessageW(h: H, msg: u32, w: usize, l: H) -> H;
    fn PostMessageW(h: H, m: u32, w: usize, l: H) -> i32;
    fn GetMessageW(msg: *mut usize, h: H, a: u32, b: u32) -> i32;
    fn TranslateMessage(msg: *const usize) -> i32;
    fn DispatchMessageW(msg: *const usize) -> H;
    fn DestroyWindow(h: H) -> i32;
    fn IsWindow(h: H) -> i32;
    fn IsWindowVisible(h: H) -> i32;
    fn GetWindowTextW(h: H, s: *mut u16, n: i32) -> i32;
    fn EnumWindows(f: extern "system" fn(H, H) -> i32, l: H) -> i32;
    fn SetForegroundWindow(h: H) -> i32;
    fn GetWindowThreadProcessId(h: H, pid: *mut u32) -> u32;
    fn GetKeyState(key: i32) -> i16;
    fn GetCapture() -> H;
    fn EnableWindow(h: H, enable: i32) -> i32;
    fn GetDlgCtrlID(h: H) -> i32;
    fn ShowWindow(h: H, cmd: i32) -> i32;
    fn ShowWindowAsync(h: H, cmd: i32) -> i32;
    fn IsIconic(h: H) -> i32;
    fn SetWindowTextW(h: H, s: *const u16) -> i32;
    fn UpdateWindow(h: H) -> i32;
    fn InvalidateRect(h: H, rect: *const u8, erase: i32) -> i32;
    fn SetTimer(h: H, id: usize, ms: u32, f: H) -> usize;
    fn SetFocus(h: H) -> H;
    fn GetFocus() -> H;
}
#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteW(
        h: H,
        op: *const u16,
        file: *const u16,
        args: *const u16,
        dir: *const u16,
        show: i32,
    ) -> H;
}
fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}
fn files(p: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut v = p
        .read_dir()?
        .map(|x| x.map(|i| i.path()))
        .collect::<Result<Vec<_>, _>>()?;
    v.sort_unstable();
    Ok(v)
}
fn shortcuts(p: &Path, v: &mut Vec<PathBuf>, depth: u8) {
    if depth == 0 {
        return;
    }
    if let Ok(entries) = files(p) {
        for f in entries {
            if f.is_symlink() {
                continue;
            }
            if f.is_dir() {
                shortcuts(&f, v, depth - 1)
            } else if f.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
                v.push(f)
            }
        }
    }
}
extern "system" fn collect(h: H, data: H) -> i32 {
    // EnumWindows calls synchronously with our live local vector.
    unsafe {
        // Skip every sibling frame before GetWindowTextW, which could
        // otherwise send synchronous cross-thread messages within this process.
        let mut pid = 0;
        if IsWindowVisible(h) != 0
            && GetWindowThreadProcessId(h, &mut pid) != 0
            && pid != std::process::id()
        {
            let mut buf = [0u16; 512];
            let n = GetWindowTextW(h, buf.as_mut_ptr(), 512);
            if n > 0 {
                let title = String::from_utf16_lossy(&buf[..n as usize]);
                #[cfg(scope_probe)]
                if !title.starts_with("ScopeLab-") {
                    return 1;
                }
                (*(data as *mut Vec<Task>)).push(Task {
                    hwnd: h,
                    pid,
                    title,
                });
            }
        }
    }
    1
}
fn activate_slot(frame: H, scoped: bool, bar: &[Task], index: usize) {
    if let Some(task) = bar.get(index) {
        // A location event can still be queued when the button is pressed.
        let here = if scoped { display::monitor(frame) } else { 0 };
        if here == 0 || display::monitor(task.hwnd) == here {
            activate(task);
        }
    }
}
fn activate(t: &Task) {
    // A window can disappear or its handle can be recycled between refreshes.
    unsafe {
        let mut pid = 0;
        if IsWindowVisible(t.hwnd) == 0
            || GetWindowThreadProcessId(t.hwnd, &mut pid) == 0
            || pid != t.pid
        {
            return;
        }
        if IsIconic(t.hwnd) != 0 {
            ShowWindowAsync(t.hwnd, 9);
        }
        SetForegroundWindow(t.hwnd);
    }
}
// Separate CI build only. Simulate a synchronous read which cannot return until
// the test releases it. No user input hooks, disk markers or process settings.
#[cfg(load_probe)]
fn gate(frame: H, path: &Path, copying: bool) {
    let id = match path.file_name().and_then(|s| s.to_str()) {
        Some("SlowEscape") => 1,
        Some("SlowReplace") => 2,
        Some("SlowStartup") => 3,
        Some("HeldCopy") if copying => 5,
        Some("HeldLeaf.bin") if copying => 6,
        _ => return,
    };
    hold_probe(frame, id);
}

#[cfg(load_probe)]
unsafe fn report_refresh(frame: H, start: &mut Option<std::time::Instant>, mode: H) {
    #[link(name = "user32")]
    extern "system" {
        fn SetPropW(h: H, key: *const u16, value: H) -> i32;
    }
    if let Some(start) = start.take() {
        let micros = start.elapsed().as_micros() as H;
        SetPropW(frame, wide("Lacksan.Edit.ViewUs").as_ptr(), micros + 1);
        SetPropW(frame, wide("Lacksan.Edit.ViewMode").as_ptr(), mode);
    }
}

#[cfg(load_probe)]
fn hold_probe(frame: H, id: H) {
    #[link(name = "user32")]
    extern "system" {
        fn SetPropW(h: H, key: *const u16, value: H) -> i32;
        fn GetPropW(h: H, key: *const u16) -> H;
    }
    let flag = wide("Lacksan.Probe.State");
    let release = wide("Lacksan.Probe.Release");
    unsafe {
        SetPropW(frame, flag.as_ptr(), id);
        let started = std::time::Instant::now();
        while GetPropW(frame, release.as_ptr()) != id {
            if started.elapsed().as_secs() >= 12 {
                SetPropW(frame, flag.as_ptr(), 99);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        SetPropW(frame, flag.as_ptr(), id + 10);
    }
}
fn folder_status(
    waiting: bool,
    unavailable: bool,
    failed: bool,
    public_unavailable: bool,
) -> &'static str {
    if unavailable {
        " (unavailable)"
    } else if failed {
        " (destination unavailable)"
    } else if waiting {
        " (loading)"
    } else if public_unavailable {
        " (Public Desktop unavailable)"
    } else {
        ""
    }
}

fn main() {
    let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
    let mut args = std::env::args_os().skip(1).peekable();
    // Explicit recovery is headless and accepts only one absolute local fixture.
    if args.next_if(|s| s == "--recover-batch").is_some() {
        let result = (|| {
            let path = PathBuf::from(args.next().ok_or(3)?);
            if !path.is_absolute() || args.next().is_some() {
                return Err(3);
            }
            let base = std::path::absolute(path).map_err(|_| 3)?;
            let shelf = Shelf::new(&base, None, ClipboardMode::Off, MoveMode::Journal).ok_or(3)?;
            rename::recover(shelf.scope().ok_or(3)?)
        })();
        std::process::exit(result.err().unwrap_or(0));
    }
    let profile = if args.peek().is_some_and(|s| s == "--profile") {
        args.next();
        Some(PathBuf::from(args.next().unwrap_or_default()))
    } else {
        None
    };
    let prefs = settings::Settings::load(profile);
    let per_monitor = args.peek().is_some_and(|s| s == "--per-monitor");
    if per_monitor {
        args.next();
    }
    // Writing is opt-in, single-frame and requires an explicit fixture.
    let copying = !per_monitor && args.peek().is_some_and(|s| s == "--copy-lab");
    if copying {
        args.next();
    }
    let path = args.next().map(PathBuf::from);
    let fixture_grid = copying && args.next_if(|s| s == "--fixture-grid").is_some();
    let moves = if !copying || fixture_grid {
        MoveMode::Off
    } else if args.next_if(|s| s == "--private-move").is_some() {
        MoveMode::Single
    } else if args.next_if(|s| s == "--private-batch").is_some() {
        MoveMode::Batch
    } else if args.next_if(|s| s == "--journal-batch").is_some() {
        MoveMode::Journal
    } else {
        MoveMode::Off
    };
    let clipboard = if !copying || fixture_grid || moves != MoveMode::Off {
        ClipboardMode::Off
    } else if args.next_if(|s| s == "--clipboard-folders").is_some() {
        ClipboardMode::Folders
    } else if args.next_if(|s| s == "--clipboard-exchange").is_some() {
        ClipboardMode::Exchange
    } else if args.next_if(|s| s == "--clipboard-import").is_some() {
        ClipboardMode::Import
    } else {
        ClipboardMode::Off
    };
    if copying && (path.as_ref().is_none_or(|p| !p.is_absolute()) || args.peek().is_some()) {
        return;
    }
    let start = if per_monitor && path.is_none() {
        folder_items::DESKTOP
            .get_or_init(|| icon_grid::roots(&home))
            .personal
            .clone()
    } else {
        let path = path.unwrap_or_else(|| home.clone());
        let start = std::path::absolute(&path).unwrap_or(path);
        if fixture_grid {
            // Only Personal becomes the shelf base. Never resolve system desktops.
            let personal = start.join("Personal");
            let _ = folder_items::DESKTOP.set(folder_items::Desktop {
                personal: personal.clone(),
                public: Some(start.join("Public")),
            });
            personal
        } else {
            if per_monitor || args.next().is_some_and(|s| s == "--desktop") {
                // Preview roots stay process-local and are shared read-only.
                let public = args.next().map(PathBuf::from).filter(|p| p.is_absolute());
                let _ = folder_items::DESKTOP.set(folder_items::Desktop {
                    personal: start.clone(),
                    public,
                });
            }
            start
        }
    };
    if per_monitor {
        unsafe {
            display::enable();
        }
        let areas = unsafe { display::screens() };
        if !areas.is_empty() && topology::run(&home, &start, areas, &prefs) {
            return;
        }
    }
    let shelf = if copying {
        let Some(shelf) = Shelf::new(&start, folder_items::shared(&start), clipboard, moves) else {
            return;
        };
        if moves == MoveMode::Journal && !shelf.scope().is_some_and(rename::journal_absent) {
            std::process::exit(3);
        }
        Some(shelf)
    } else {
        None
    };
    run_frame(
        &home,
        History::new(start),
        None,
        None,
        None,
        &prefs,
        shelf,
        None,
    );
}

fn run_frame(
    home: &Path,
    mut history: History,
    area: Option<geometry::BoxPx>,
    mut ready: Option<std::sync::mpsc::Sender<()>>,
    session: Option<topology::Session>,
    prefs: &settings::Settings,
    mut shelf: Option<Shelf>,
    mut receiver: Option<drop_window::Receiver>,
) {
    unsafe {
        let scoped = area.is_some();
        let mut peers = Vec::<drop_window::Peer>::new();
        let companion_keys = drop_window::Keys::default();
        let mut pending = None;
        let mut renaming = rename::native::Editor::default();
        let mut restored_selection: Option<Vec<PathBuf>> = None;
        let create = |class: &str, label: &str, style: u32, x, y, w, h, parent, id| {
            CreateWindowExW(
                0,
                wide(class).as_ptr(),
                wide(label).as_ptr(),
                style,
                x,
                y,
                w,
                h,
                parent,
                id,
                0,
                null(),
            )
        };
        display::enable();
        let frame = create(
            "STATIC",
            "Lacksan Shell",
            0x12cf0000,
            area.map_or(receiver.as_ref().map_or(60, |r| 260 + r.slot * 32), |a| {
                a.x + 10
            }),
            area.map_or(receiver.as_ref().map_or(60, |r| 60 + r.slot * 32), |a| {
                a.y + 10
            }),
            area.map_or(860, |a| a.w.min(860)),
            area.map_or(580, |a| a.h.min(580)),
            0,
            0,
        );
        assert_ne!(frame, 0);
        if let Some(control) = &session {
            control.register(frame);
        }
        // Keep the established control IDs for automation and keyboard handling.
        let mut toolbar = [0; 8];
        for (i, (id, label)) in [
            (6, "Back"),
            (7, "Forward"),
            (4, "Up"),
            (1, "Desktop"),
            (2, "Programs"),
            (3, "Windows"),
            (5, "Refresh"),
        ]
        .iter()
        .enumerate()
        {
            toolbar[*id] = create(
                "BUTTON",
                label,
                0x50010000,
                12 + 118 * i as i32,
                10,
                112,
                38,
                frame,
                *id as H,
            );
            assert_ne!(toolbar[*id], 0);
        }
        // LBS_EXTENDEDSEL is fixed at creation. Keep commands single-select.
        let files = create("LISTBOX", "", 0x50a10901, 12, 58, 820, 424, frame, 15);
        let commands = create("LISTBOX", "", 0x40a10101, 12, 58, 820, 424, frame, 9);
        assert!(files != 0 && commands != 0);
        let mut list = files;
        let mut view = virtual_list::View::new();
        let edit = create(
            "EDIT",
            "",
            0x40810080,
            12,
            58,
            820,
            30,
            frame,
            search_ui::EDIT_ID,
        );
        assert_ne!(edit, 0);
        search_ui::init(frame, edit);
        let label = create("STATIC", "&Address", 0x40000200, 12, 58, 88, 30, frame, 11);
        let address = create("EDIT", "", 0x40810080, 100, 58, 732, 30, frame, 12);
        assert!(label != 0 && address != 0);
        address::init(address);
        ime::attach(frame, edit, address);
        // SS_RIGHT | SS_CENTERIMAGE | SS_NOPREFIX. Optional, never a Tab stop.
        let status_label = create("STATIC", "", 0x50000282, 0, 0, 1, 1, frame, 36);
        // A report can fill every row. Give the folder its own bordered
        // SS_NOTIFY target so filenames and scrollbars never accept a drop.
        let strip = if receiver.is_some() {
            create(
                "STATIC",
                "Drop here to copy into this folder",
                0x40800301,
                0,
                0,
                1,
                1,
                frame,
                37,
            )
        } else {
            0
        };
        let mut region = live_status::Region::default();
        let mut results = 0;
        let mut address_request: Option<String> = None;
        let mut layout_mode = 0;
        let mut catalog = programs::Programs::default();
        let mut program_watch: Option<program_watch::Watch> = None;
        let mut query = String::new();
        let mut searching = false;
        let slots: [H; SLOTS] = std::array::from_fn(|i| {
            // BS_NOPREFIX is unavailable for buttons. Escape ampersands at render time.
            let button = create(
                "BUTTON",
                "",
                0x58010000,
                12 + 167 * i as i32,
                490,
                162,
                38,
                frame,
                20 + i as H,
            );
            assert_ne!(button, 0);
            button
        });
        let more = create("BUTTON", "All", 0x50010000, 680, 490, 152, 38, frame, 24);
        assert_ne!(more, 0);
        let mut alerts = notification_ui::Panel::new(
            frame,
            session.as_ref(),
            prefs,
            |class, label, style, id| {
                let h = create(class, label, style, 0, 0, 1, 1, frame, id);
                assert_ne!(h, 0);
                h
            },
        );
        alerts.sync();
        let mut display = display::Display::init(frame, area);
        view.scale_icons(geometry::px(32, display.dpi));
        let mut mode = 1;
        let mut dirty = true;
        let mut paths: Rc<Vec<PathBuf>> = Rc::default();
        let mut directory_hints = std::collections::HashSet::new();
        let folders = folder_watch::Watch::start(frame);
        let notify = move || {
            PostMessageW(frame, LOAD_READY, 0, 0);
        };
        let mut loader = if let Some(r) = &receiver {
            let scope = r.scope.clone();
            let anchor = r.anchor.clone();
            folder_load::Loader::with_reader(notify, move |path, cancel| {
                #[cfg(load_probe)]
                gate(frame, path, false);
                let target = scope.drop_target(path, Some(&anchor));
                let mut rows = folder_load::scan(path, cancel)?;
                rows.drop_target = target;
                Ok(rows)
            })
        } else {
            #[cfg(not(load_probe))]
            let loader = folder_load::Loader::start(notify);
            #[cfg(load_probe)]
            let loader = folder_load::Loader::with_reader(notify, move |path, cancel| {
                gate(frame, path, false);
                folder_load::scan(path, cancel)
            });
            loader
        };
        let mut submitted: Option<String> = None;
        let mut following = false;
        let mut folder_ready = false;
        let mut drag = grid_drag::Drag::default();
        #[cfg(load_probe)]
        let mut view_start: Option<std::time::Instant> = None;
        // An empty placeholder has no selection to commit to history.
        let mut awaiting_first = false;
        let mut unavailable = false;
        let mut public_unavailable = false;
        let mut shadowed = false;
        let mut destination_failed = false;
        let mut windows: Vec<Task> = vec![];
        let mut bar: Vec<Task> = Vec::new();
        let mut refresh_bar = true;
        let mut refresh_tasks = true;
        let mut msg = [0usize; 8];
        let watch = task_events::Watch::new(frame, scoped);
        #[cfg(task_metrics)]
        let mut scans = 0isize;
        while IsWindow(frame) != 0 {
            if let Some(control) = &session {
                if !control.apply(frame) {
                    // Save only committed navigation. Ignore drafts, in-flight
                    // destinations, temporary empty rows and non-folder views.
                    if mode == 1 && !dirty && !awaiting_first && !unavailable {
                        history.remember_rows(&paths, &view.indices(list, paths.len()));
                    }
                    control.save(history);
                    DestroyWindow(frame);
                    break;
                }
            }
            let mut renamed_row = None;
            if let Some(s) = &mut shelf {
                use rename::native::ChangeView;
                if let Some((change, visible)) =
                    renaming.poll(frame, s, label, address, history.current())
                {
                    let refresh = visible
                        && mode == 1
                        && !dirty
                        && pending.is_none()
                        && address_request.is_none()
                        && !loader.as_ref().is_some_and(|w| w.busy());
                    match change {
                        ChangeView::Rename(old, new) => {
                            if visible {
                                SetFocus(list);
                            }
                            if old != new {
                                history.renamed(&old, &new);
                                if refresh {
                                    renamed_row = Some((old, new));
                                }
                            }
                        }
                        ChangeView::Move(rows) => {
                            if refresh
                                && GetFocus() != address
                                && GetCapture() == 0
                                && address::read(address) == history.current().to_string_lossy()
                            {
                                pending = Some(Action::Open(history.current().to_owned()));
                                restored_selection = Some(rows);
                            }
                        }
                    }
                }
            }
            // A late replay must never replace a newer navigation request or draft.
            if let Some((direction, result)) = shelf.as_mut().and_then(|s| s.take_replay(frame)) {
                if let Ok(Replayed::Rename { old, new, .. }) = &result {
                    history.renamed(old, new);
                }
                if mode == 1
                    && !dirty
                    && pending.is_none()
                    && address_request.is_none()
                    && !loader.as_ref().is_some_and(|worker| worker.busy())
                {
                    let redo = direction == rename::Direction::Redo;
                    let refresh = GetFocus() != address
                        && GetCapture() == 0
                        && address::read(address) == history.current().to_string_lossy();
                    renaming.notice = Some(match result {
                        Ok(Replayed::Move { selected, .. }) => {
                            if refresh {
                                pending = Some(Action::Open(history.current().to_owned()));
                                restored_selection = Some(if redo { selected } else { vec![] });
                            }
                            if redo {
                                "Move redone"
                            } else {
                                "Move undone"
                            }
                        }
                        Ok(Replayed::Paste {
                            restored,
                            destination,
                        }) => {
                            let message = if redo { "Copy restored" } else { "Copy undone" };
                            if let Some(target) = destination {
                                for peer in &peers {
                                    peer.replayed(&target, message);
                                }
                            }
                            if refresh {
                                pending = Some(Action::Open(history.current().to_owned()));
                                if redo {
                                    restored_selection = Some(restored);
                                }
                            }
                            message
                        }
                        Ok(Replayed::Rename { old, new, .. }) => {
                            if refresh {
                                renamed_row = Some((old, new));
                            }
                            if redo {
                                "Rename redone"
                            } else {
                                "Rename undone"
                            }
                        }
                        Err(message) => message,
                    });
                }
            }
            if let Some((old, new)) = renamed_row {
                #[cfg(load_probe)]
                let allow_row = {
                    #[link(name = "user32")]
                    extern "system" {
                        fn GetPropW(h: H, key: *const u16) -> H;
                    }
                    let policy = GetPropW(frame, wide("Lacksan.Edit.Refresh").as_ptr());
                    view_start = (policy > 0).then(std::time::Instant::now);
                    policy != 1
                };
                #[cfg(not(load_probe))]
                let allow_row = true;
                let updated = allow_row
                    && !awaiting_first
                    && !unavailable
                    && !destination_failed
                    && GetCapture() == 0
                    && !public_unavailable
                    && !shadowed
                    && (list == files || view.active)
                    && folders.as_ref().is_some_and(|watch| {
                        if !view.rename_row(
                            list,
                            &mut paths,
                            &mut directory_hints,
                            history.current(),
                            &old,
                            &new,
                        ) {
                            return false;
                        }
                        // Retire queued pre-rename snapshots and reconcile concurrent
                        // external changes with a fresh background enumeration.
                        watch.follow(Some(history.current()));
                        true
                    });
                if updated {
                    history.remember(Some(&new));
                    folder_ready = false;
                    #[cfg(load_probe)]
                    report_refresh(frame, &mut view_start, 2);
                } else {
                    restored_selection = Some(vec![new]);
                    pending = Some(Action::Open(history.current().to_owned()));
                }
            }
            alerts.sync();
            let mut loaded = None;
            let request = address_request.take();
            let action = match &request {
                Some(input) => Some(address::resolve(history.current(), input).map(Action::Open)),
                None => pending.take().map(Ok),
            };
            // Capture before leaving a folder or cloning history into a request.
            // Avoid enumerating the selection on every UI message.
            if layout_mode == 1
                && !awaiting_first
                && !unavailable
                && (action.is_some() || (dirty && mode != 1))
            {
                // Rename and redo select new paths that the previous rows cannot express.
                if let Some(selection) = restored_selection.take() {
                    history.remember_paths(selection);
                } else {
                    history.remember_rows(&paths, &view.indices(list, paths.len()));
                }
            }
            let mut outcome = None;
            if dirty {
                // Leaving folder view also invalidates reads already completed in the queue.
                if let Some(worker) = &mut loader {
                    worker.cancel();
                }
                submitted = None;
            }
            if let Some(action) = action {
                submitted = request;
                match (action, &mut loader) {
                    (Ok(a), Some(worker)) => {
                        worker.submit(&history, a);
                        SetWindowTextW(
                            frame,
                            wide(format!(
                                "Lacksan | {} (loading)",
                                history.current().display()
                            ))
                            .as_ptr(),
                        );
                    }
                    (Ok(a), None) => {
                        let mut next = history.clone();
                        outcome = Some(
                            next.navigate(a, |p| folder_items::read(p, || Ok(())))
                                .map(|rows| rows.map(|v| (next, v))),
                        );
                    }
                    (Err(e), worker) => {
                        if let Some(worker) = worker {
                            worker.cancel();
                        }
                        outcome = Some(Err(e));
                    }
                }
            }
            if outcome.is_none() && GetCapture() == 0 {
                outcome = loader.as_mut().and_then(|w| w.take());
            }
            if let Some(result) = outcome {
                let typed = submitted.take();
                // A draft edited after Enter takes priority over the old destination.
                let changed = typed.as_ref().is_some_and(|s| {
                    ime::owns_key(address, edit, address) || address::read(address) != *s
                });
                match result {
                    Ok(Some((next, mut entries))) if !changed => {
                        // Discard cancelled or superseded visits along with their
                        // target. Watcher refreshes never rebind a replaced folder.
                        if let Some(r) = &mut receiver {
                            r.current = entries.drop_target.take();
                        }
                        if next.current() != history.current() {
                            if let Some(s) = &mut shelf {
                                s.forget_edits();
                            }
                            renaming.close(label, address, history.current());
                            renaming.forget();
                        }
                        history = next;
                        loaded = Some(entries);
                        mode = 1;
                        dirty = true;
                    }
                    Err(_) if !changed => {
                        alerts.push(Notice::Destination);
                        destination_failed = true;
                        if typed.is_some() {
                            address::select(address);
                        }
                        SetWindowTextW(
                            frame,
                            wide(format!(
                                "Lacksan | {} (destination unavailable)",
                                history.current().display()
                            ))
                            .as_ptr(),
                        );
                    }
                    _ => {
                        SetWindowTextW(
                            frame,
                            wide(format!(
                                "Lacksan | {}{}",
                                history.current().display(),
                                folder_status(
                                    awaiting_first,
                                    unavailable,
                                    destination_failed,
                                    public_unavailable
                                )
                            ))
                            .as_ptr(),
                        );
                    }
                }
            }
            let loading = loader.as_ref().is_some_and(|w| w.busy());
            let mut live = false;
            let mut anchor = None;
            if (folder_ready || awaiting_first)
                && !loading
                && !dirty
                && mode == 1
                && GetCapture() == 0
            {
                folder_ready = false;
                if let Some(snapshot) = folders.as_ref().and_then(|w| w.take()) {
                    let failed = snapshot.is_err();
                    let entries = snapshot.unwrap_or_default();
                    // Hidden siblings can change without changing any displayed row.
                    shadowed = entries.shadowed;
                    if awaiting_first
                        || failed != unavailable
                        || entries.public_unavailable != public_unavailable
                        || entries.paths != *paths
                        || entries.folders != directory_hints
                    {
                        if !awaiting_first {
                            // Recheck the selection after a drag completes.
                            history.remember_rows(&paths, &view.indices(list, paths.len()));
                            anchor = paths.get(view.top(list)).cloned();
                        }
                        if failed != unavailable {
                            alerts.push(if failed {
                                Notice::FolderLost
                            } else {
                                Notice::FolderRecovered
                            });
                        }
                        if !failed && entries.public_unavailable != public_unavailable {
                            alerts.push(if entries.public_unavailable {
                                Notice::PublicLost
                            } else {
                                Notice::PublicRecovered
                            });
                        }
                        awaiting_first = false;
                        loaded = Some(entries);
                        live = true;
                        dirty = true;
                        unavailable = failed;
                    }
                }
            }
            let mut restore = None;
            if refresh_tasks && GetCapture() == 0 {
                refresh_tasks = false;
                let mut snapshot: Vec<Task> = vec![];
                if EnumWindows(collect, &mut snapshot as *mut _ as H) != 0 {
                    #[cfg(task_metrics)]
                    {
                        #[link(name = "user32")]
                        extern "system" {
                            fn SetPropW(h: H, key: *const u16, value: H) -> i32;
                        }
                        if scans == 0 {
                            SetPropW(frame, wide("Lacksan.Test.Mode").as_ptr(), watch.mode());
                        }
                        scans += 1;
                        SetPropW(frame, wide("Lacksan.Test.Scans").as_ptr(), scans);
                    }
                    refresh_bar = true;
                    let next = tasks::reconcile(&windows, snapshot);
                    if next != windows {
                        if mode == 3 && !dirty {
                            // A task update must preserve keyboard focus on other controls.
                            live = true;
                            restore = tasks::selection(
                                &windows,
                                SendMessageW(list, 0x188, 0, 0) as usize,
                                &next,
                            );
                            dirty = true;
                        }
                        SetWindowTextW(more, wide(format!("All ({})", next.len())).as_ptr());
                        windows = next;
                    }
                }
            }
            if refresh_bar && GetCapture() == 0 {
                refresh_bar = false;
                let here = if scoped { display::monitor(frame) } else { 0 };
                let next = tasks::bar(&windows, |h| here == 0 || display::monitor(h) == here);
                keyboard::native::set_targets(&next);
                let focused = GetFocus();
                if let Some(i) = slots.iter().position(|&h| h == focused) {
                    // Follow the same window through compaction. Avoid transferring
                    // keyboard activation to the new occupant of a vacated slot.
                    let target = tasks::selection(&bar, i, &next).map_or(more, |j| slots[j]);
                    if target != focused {
                        SetFocus(target);
                    }
                }
                for (i, button) in slots.iter().enumerate() {
                    if next.get(i) == bar.get(i) {
                        continue;
                    }
                    let label = next
                        .get(i)
                        .map(|t| t.label(i).replace("&", "&&"))
                        .unwrap_or_default();
                    SetWindowTextW(*button, wide(label).as_ptr());
                    EnableWindow(*button, i32::from(i < next.len()));
                }
                bar = next;
            }
            if dirty {
                if !live {
                    folder_ready = false;
                    awaiting_first = false;
                    unavailable = false;
                    destination_failed = false;
                    if mode == 1 || following {
                        following = mode == 1;
                        if let Some(w) = &folders {
                            w.follow(following.then(|| history.current()));
                        }
                    }
                }
                if mode == 1 && !live {
                    address::set(address, history.current());
                }
                if mode != 1 && layout_mode == 1 {
                    if let Some(s) = &mut shelf {
                        s.forget_edits();
                    }
                    renaming.close(label, address, history.current());
                    renaming.forget();
                }
                let old_list = list;
                let had_focus = GetFocus() == old_list;
                let plain = if mode == 1 { files } else { commands };
                list = plain;
                let changed_mode = layout_mode != mode;
                if changed_mode {
                    let hidden = if mode == 1 { commands } else { files };
                    ShowWindow(hidden, 0);
                    SendMessageW(hidden, 0x184, 0, 0);
                    layout_mode = mode;
                    search_ui::show_inputs(edit, label, address, mode == 2, mode == 1);
                    if searching && mode != 2 {
                        query.clear();
                        SetWindowTextW(edit, wide("").as_ptr());
                    }
                    searching = mode == 2;
                }
                if !searching {
                    // Batch list updates. Repaint only after restoring selection.
                    SendMessageW(list, 0x000b, 0, 0); // WM_SETREDRAW
                    SendMessageW(list, 0x184, 0, 0);
                }
                paths = Rc::default();
                directory_hints.clear();
                shadowed = false;
                public_unavailable = false;

                let mut title = String::from("Lacksan | ");
                match mode {
                    2 => {
                        title += "Programs";
                        if program_watch.is_none() {
                            program_watch = program_watch::Watch::start(frame);
                            if program_watch.is_none() {
                                catalog = program_watch::scan();
                            }
                        }
                        results = search_ui::render(list, &catalog, &query);
                    }
                    3 => {
                        title += "Windows";
                    }
                    _ => {
                        title += &history.current().to_string_lossy();
                        match folder_watch::initial(
                            loaded,
                            folders.is_some() && !cfg!(sync_start),
                            || folder_items::read(history.current(), || Ok(())),
                        ) {
                            Some(Ok(v)) => {
                                paths = Rc::new(v.paths);
                                directory_hints = v.folders;
                                shadowed = v.shadowed;
                                public_unavailable = v.public_unavailable;
                                if public_unavailable && !live {
                                    alerts.push(Notice::PublicLost);
                                }
                            }
                            Some(Err(_)) => {
                                unavailable = true;
                                alerts.push(Notice::FolderLost);
                            }
                            None => awaiting_first = true,
                        }
                        title += folder_status(
                            awaiting_first,
                            unavailable,
                            destination_failed,
                            public_unavailable,
                        );
                    }
                }
                let marks = if mode == 1 {
                    history.selected_rows(&paths)
                } else {
                    vec![]
                };
                let selected = marks.first().copied();
                let top = anchor.and_then(|p| {
                    if folder_items::shared(history.current()).is_some() {
                        paths.iter().position(|entry| *entry == p)
                    } else {
                        paths.binary_search(&p).ok()
                    }
                });
                let grid = mode == 1
                    && !awaiting_first
                    && !unavailable
                    && icon_grid::eligible(history.current(), paths.len());
                list = view.set(
                    frame,
                    plain,
                    &paths,
                    selected,
                    top,
                    grid.then_some(&directory_hints),
                );
                let show_strip = strip != 0
                    && mode == 1
                    && view.active
                    && list == view.handle
                    && receiver.as_ref().is_some_and(|r| r.current.is_some())
                    && !unavailable
                    && !destination_failed;
                let strip_changed = strip != 0 && (IsWindowVisible(strip) != 0) != show_strip;
                if strip_changed {
                    ShowWindow(strip, if show_strip { 5 } else { 0 });
                }
                if changed_mode || list != old_list || strip_changed {
                    display.apply(frame, &mut view, None);
                }
                if !view.active && mode == 1 && !paths.is_empty() {
                    // LB_INITSTORAGE accepts a capacity hint, including UTF-16 strings.
                    SendMessageW(
                        list,
                        0x1a8,
                        paths.len(),
                        (paths.len().min(100_000) * 64) as H,
                    );
                    for path in paths.iter() {
                        assert!(
                            SendMessageW(
                                list,
                                0x180,
                                0,
                                wide(path.file_name().unwrap()).as_ptr() as H
                            ) >= 0
                        );
                    }
                }
                EnableWindow(toolbar[6], i32::from(mode == 1 && history.can_back()));
                EnableWindow(toolbar[7], i32::from(mode == 1 && history.can_forward()));
                EnableWindow(
                    toolbar[4],
                    i32::from(mode == 1 && history.current().parent().is_some()),
                );
                if mode == 1 {
                    view.restore(list, &marks, paths.len());
                }
                if mode == 1 && !view.active {
                    if let Some(i) = top {
                        SendMessageW(list, 0x197, i, 0); // LB_SETTOPINDEX
                    }
                }
                if mode == 3 {
                    for t in &windows {
                        assert!(SendMessageW(list, 0x180, 0, wide(&t.title).as_ptr() as H) >= 0);
                    }
                    if let Some(i) = restore {
                        SendMessageW(list, 0x186, i, 0);
                    }
                }
                if !searching {
                    if !view.active {
                        SendMessageW(list, 0x000b, 1, 0);
                    }
                    InvalidateRect(list, null(), 1);
                }
                if changed_mode && !view.active {
                    ShowWindow(list, 5);
                }
                if !live || (had_focus && list != old_list) {
                    SetFocus(if searching { edit } else { list });
                }
                UpdateWindow(list);
                SetWindowTextW(frame, wide(title).as_ptr());
                #[cfg(load_probe)]
                if !live && !awaiting_first && mode == 1 {
                    report_refresh(frame, &mut view_start, 1);
                }
                if !awaiting_first {
                    if let Some(tx) = ready.take() {
                        let _ = tx.send(());
                    }
                }
                dirty = false;
            }
            let status = match mode {
                2 => Status::Results(results),
                3 => Status::Windows(windows.len()),
                _ => Status::folder(
                    paths.len(),
                    loading || awaiting_first,
                    unavailable,
                    destination_failed,
                    public_unavailable,
                )
                .with_selection(view.count(list)),
            };
            let refresh_companion = |path: &Path| {
                // Only the disposable probe can select the original policy.
                #[cfg(load_probe)]
                {
                    #[link(name = "user32")]
                    extern "system" {
                        fn GetPropW(h: H, key: *const u16) -> H;
                    }
                    if GetPropW(frame, wide("Lacksan.Reveal.NotifyOnly").as_ptr()) == 1 {
                        return;
                    }
                }
                if let Some(watch) = &folders {
                    watch.refresh_current(path);
                }
            };
            let transfer = shelf.as_mut().and_then(|s| s.poll(frame)).or_else(|| {
                let r = receiver.as_mut()?;
                let stage = r.status(frame);
                r.replay_update(refresh_companion).or(stage)
            });
            let status = match (status, transfer) {
                (Status::Items(_) | Status::Selected(_), Some(stage)) => Status::Transfer(stage),
                _ => status,
            };
            let status = renaming.notice.map(Status::Rename).unwrap_or(status);
            region.update(frame, status_label, status);
            let companion_view = receiver.is_some()
                && mode == 1
                && (list == files || (view.active && list == view.handle))
                && !loading
                && !awaiting_first
                && !unavailable
                && !destination_failed
                && pending.is_none()
                && address_request.is_none()
                && GetFocus() != address;
            if let Some(r) = &mut receiver {
                if companion_view && GetCapture() == 0 {
                    r.reveal_outputs(list, &view, &paths, live, refresh_companion);
                }
                r.publish(
                    frame,
                    list,
                    history.current(),
                    companion_view,
                    view.active.then_some(strip),
                );
            }
            if GetMessageW(msg.as_mut_ptr(), 0, 0, 0) <= 0 {
                break;
            }
            let h = msg[0] as H;
            let event = msg[1] as u32;
            // Exercise the normal selection and copy handlers without global
            // key injection. Only the disposable probe accepts this message.
            #[cfg(load_probe)]
            let probe_key = event == 0x8085
                && h == list
                && (shelf.is_some()
                    || (receiver.is_some() && matches!(msg[2], 0x41 | 0x43 | 0x56 | 0x5a | 0x59)))
                && matches!(msg[2], 0x41 | 0x43 | 0x56 | 0x58 | 0x5a | 0x59 | 13);
            #[cfg(load_probe)]
            let event = if probe_key { 0x100 } else { event };
            if let Some(r) = &mut receiver {
                if matches!(
                    event,
                    0x100 | 0x104 | 0x201 | 0x203 | 0x204 | 0x20a | 0xa1 | keyboard::native::CLICK
                ) {
                    r.user_input();
                }
                if matches!(
                    event,
                    0x100 | 0x104 | 0x201 | 0x203 | keyboard::native::CLICK
                ) {
                    r.notice = None;
                }
                if r.drag_out(
                    frame,
                    companion_view,
                    list,
                    &view,
                    &paths,
                    h,
                    event,
                    msg[2],
                    msg[3],
                ) {
                    continue;
                }
                if h == list && mode == 1 && event == 0x100 && msg[2] == 27 && r.cancel_paste() {
                    continue;
                }
                // Native edits and their IME own all text shortcuts. A paste
                // keeps the list published until the desktop checks its visit.
                if h == list
                    && mode == 1
                    && event == 0x100
                    && matches!(msg[2], 0x43 | 0x56 | 0x5a | 0x59)
                {
                    let ctrl =
                        GetKeyState(0x11) < 0 && GetKeyState(0x12) >= 0 && GetKeyState(0x10) >= 0;
                    #[cfg(load_probe)]
                    let ctrl = ctrl || probe_key;
                    if ctrl {
                        if msg[3] & (1 << 30) == 0 {
                            r.notice =
                                Some(r.command(frame, msg[2], companion_view, list, &view, &paths));
                        }
                        continue;
                    }
                }
                if matches!(
                    event,
                    0x100 | 0x104 | 0x201 | 0x203 | keyboard::native::CLICK | 0x10
                ) {
                    r.clear();
                }
            }
            if h == frame && event == 0x113 && region.timer(frame, status_label, msg[2]) {
                continue;
            }
            if h == frame && event == topology::RESCAN {
                if let Some(control) = &session {
                    control.changed();
                }
                continue;
            }
            if matches!(event, 0x100 | 0x104 | 0x201 | 0x203) {
                if let Some(s) = &mut shelf {
                    s.dismiss();
                }
            }
            // Give both edits first refusal, before global shortcuts, query
            // synchronization, history navigation or task activation.
            if matches!(event, 0x100 | 0x104) && ime::owns_key(h, edit, address) {
                TranslateMessage(msg.as_ptr());
                DispatchMessageW(msg.as_ptr());
                continue;
            }
            if let Some(s) = &mut shelf {
                // An input arriving during F2 preparation supersedes that request.
                if renaming.opening()
                    && (matches!(event, 0x100 | 0x104 | 0x201 | 0x203 | 0x204 | 0x301 | 0x302)
                        || (h == frame && event == keyboard::native::CLICK))
                {
                    renaming.close(label, address, history.current());
                    if event == 0x100 && msg[2] == 27 {
                        continue;
                    }
                }
                if renaming.active() {
                    if h == address && event == 0x100 {
                        match msg[2] {
                            13 => {
                                if msg[3] & (1 << 30) == 0 {
                                    renaming.commit(frame, s, address);
                                }
                            }
                            9 | 27 => {
                                renaming.close(label, address, history.current());
                                SetFocus(list);
                            }
                            _ => {
                                TranslateMessage(msg.as_ptr());
                                DispatchMessageW(msg.as_ptr());
                            }
                        }
                        continue;
                    }
                    if (h != address
                        && matches!(event, 0x100 | 0x201 | 0x203 | 0x204 | 0x301 | 0x302))
                        || event == 0x104
                        || (h == frame && event == keyboard::native::CLICK)
                    {
                        renaming.close(label, address, history.current());
                    }
                } else if matches!(event, 0x100 | 0x201 | 0x203 | 0x301 | 0x302) {
                    renaming.notice = None;
                }
                if mode == 1
                    && h == list
                    && event == 0x100
                    && msg[2] == 0x71
                    && !loading
                    && !awaiting_first
                    && !unavailable
                    && !destination_failed
                    && GetKeyState(0x11) >= 0
                    && GetKeyState(0x12) >= 0
                    && GetKeyState(0x10) >= 0
                {
                    if msg[3] & (1 << 30) == 0 {
                        let path = if view.count(list) == 1 {
                            paths.get(view.selected(list, true))
                        } else {
                            None
                        };
                        renaming.clear_cut();
                        renaming.begin(frame, s, path);
                    }
                    continue;
                }
            }
            if let Some(s) = &mut shelf {
                let ready = mode == 1
                    && !loading
                    && !awaiting_first
                    && !unavailable
                    && !destination_failed
                    && !renaming.active()
                    && !renaming.busy()
                    && s.scope().is_some()
                    && folder_items::desktop(history.current()).is_some();
                if h == frame && event == drop_window::RETURN {
                    if ready && GetCapture() == 0 {
                        renaming.notice = None;
                    }
                    for p in &peers {
                        p.receive(
                            &peers,
                            frame,
                            list,
                            history.current(),
                            s,
                            ready && GetCapture() == 0,
                        );
                    }
                    continue;
                }
                if drag.handle(
                    frame,
                    list,
                    h,
                    event,
                    msg[2],
                    msg[3],
                    ready,
                    &view,
                    history.current(),
                    &paths,
                    &directory_hints,
                    &peers,
                    s,
                ) {
                    continue;
                }
                let chord = h == list
                    && event == 0x100
                    && msg[2] == 13
                    && GetKeyState(0x11) < 0
                    && GetKeyState(0x12) >= 0
                    && GetKeyState(0x10) >= 0;
                #[cfg(load_probe)]
                let chord = chord || (probe_key && msg[2] == 13);
                if chord && folder_items::desktop(history.current()).is_some() {
                    if ready && GetCapture() == 0 && msg[3] & (1 << 30) == 0 {
                        let selected = paths.get(view.selected(list, true)).filter(|p| {
                            view.count(list) == 1
                                && p.parent() == Some(history.current())
                                && directory_hints.contains(*p)
                        });
                        peers.retain(drop_window::Peer::running);
                        if let (Some(folder), Some(scope)) = (selected, s.scope()) {
                            let status = drop_window::Peer::open(
                                &mut peers,
                                frame,
                                home,
                                folder,
                                scope.clone(),
                                companion_keys.clone(),
                            );
                            s.drag_status(status);
                        } else {
                            s.drag_status("Choose a personal folder");
                        }
                    }
                    continue;
                }
            }
            if event == 0x100
                && keyboard::native::navigate(frame, h, list, msg[2], msg[3] & (1 << 30) != 0)
            {
                continue;
            }
            // Keep F9 available to native text input and IME conversion.
            if h != edit
                && h != address
                && alerts.handle(h, event, msg[2], msg[3] & (1 << 30) != 0, list, display.dpi)
            {
                continue;
            }
            // F8 / Shift+F8 in the preview only. Keep conversion keys in both edits.
            if event == 0x100
                && msg[2] == 0x77
                && h != edit
                && h != address
                && GetKeyState(0x11) >= 0
            {
                if msg[3] & (1 << 30) == 0 {
                    display.cycle(frame, GetKeyState(0x10) < 0);
                }
                continue;
            }
            if h == frame && event == display::CHANGED {
                display.apply(frame, &mut view, None);
                continue;
            }
            #[cfg(load_probe)]
            if h == frame && event == 0x807c && matches!(msg[2], 96 | 120 | 144 | 192) {
                display.apply(frame, &mut view, Some(msg[2] as u32));
                display::report(frame);
                continue;
            }
            // CI-only handshake measures arrival in the UI loop independently of row count.
            #[cfg(startup_probe)]
            if h == frame && event == 0x8000 + 123 {
                #[link(name = "user32")]
                extern "system" {
                    fn SetPropW(h: H, key: *const u16, value: H) -> i32;
                }
                SetPropW(frame, wide("Lacksan.Probe.Pumped").as_ptr(), 1);
                continue;
            }
            if mode == 1 {
                if h == list && !loading && !awaiting_first && !unavailable {
                    if let Some(s) = &mut shelf {
                        if event == 0x100 && msg[2] == 27 && (s.cancel() || renaming.cancel_cut()) {
                            continue;
                        }
                        let exchange = event == 0x100
                            && matches!(msg[2], 0x43 | 0x56)
                            && GetKeyState(0x11) < 0
                            && GetKeyState(0x10) < 0
                            && GetKeyState(0x12) >= 0;
                        #[cfg(load_probe)]
                        let exchange = exchange || matches!(event, 0x8087 | 0x8088);
                        if exchange {
                            if !destination_failed
                                && !renaming.active()
                                && !renaming.busy()
                                && msg[3] & (1 << 30) == 0
                            {
                                let export = msg[2] == 0x43;
                                #[cfg(load_probe)]
                                let export = export || event == 0x8088;
                                if export {
                                    s.export_files(
                                        frame,
                                        history.current(),
                                        &paths,
                                        view.count(list),
                                        || view.indices(list, paths.len()),
                                    );
                                } else {
                                    s.import_files(frame, history.current());
                                }
                            }
                            continue;
                        }
                        let ctrl = event == 0x100
                            && GetKeyState(0x11) < 0
                            && GetKeyState(0x12) >= 0
                            && GetKeyState(0x10) >= 0;
                        // The probe posts a Ctrl chord to this list only.
                        #[cfg(load_probe)]
                        let ctrl = ctrl || event == 0x8085 || probe_key;
                        if s.moves != MoveMode::Off && ctrl && msg[2] == 0x58 {
                            if !destination_failed && msg[3] & (1 << 30) == 0 {
                                let count = view.count(list);
                                let rows = (count <= s.moves.limit())
                                    .then(|| {
                                        transfer::peer_rows(&paths, count, || {
                                            view.indices(list, paths.len())
                                        })
                                        .ok()
                                    })
                                    .flatten()
                                    .filter(|rows| {
                                        rows.iter().all(|p| p.parent() == Some(history.current()))
                                    })
                                    .unwrap_or_default();
                                renaming.cut(frame, s, rows);
                            }
                            continue;
                        }
                        if let Some(direction) = rename::shortcut(ctrl, msg[2]) {
                            if !destination_failed
                                && !renaming.active()
                                && !renaming.busy()
                                && msg[3] & (1 << 30) == 0
                            {
                                renaming.clear_cut();
                                renaming.notice = s
                                    .start_replay(frame, history.current(), direction, None)
                                    .err();
                            }
                            continue;
                        }
                        let command = match (event, msg[2]) {
                            (0x100, 0x43) if ctrl => Some(true),
                            (0x100, 0x56) if ctrl => Some(false),
                            // CI posts WM_COPY and WM_PASTE without injecting keyboard input.
                            #[cfg(load_probe)]
                            (0x301, _) => Some(true),
                            #[cfg(load_probe)]
                            (0x302, _) => Some(false),
                            _ => None,
                        };
                        if let Some(copy) = command {
                            if !renaming.busy() && msg[3] & (1 << 30) == 0 {
                                if copy {
                                    renaming.clear_cut();
                                    s.stage(history.current(), &paths, view.count(list), || {
                                        view.indices(list, paths.len())
                                    });
                                } else if !destination_failed
                                    && !renaming.paste_cut(frame, s, history.current())
                                {
                                    s.paste(frame, history.current());
                                }
                            }
                            continue;
                        }
                    }
                }
                if h == list && event == 0x100 && !loading && !awaiting_first {
                    let select_all =
                        msg[2] == 0x41 && GetKeyState(0x11) < 0 && GetKeyState(0x12) >= 0;
                    #[cfg(load_probe)]
                    let select_all = select_all || (probe_key && msg[2] == 0x41);
                    if select_all {
                        view.mark_all(list, true);
                        continue;
                    }
                    if msg[2] == 27 && view.count(list) > 1 {
                        view.mark_all(list, false);
                        continue;
                    }
                }
                let alt = event == 0x104 && msg[3] & (1 << 29) != 0;
                if loading && event == 0x100 && (msg[2] == 27 || (h == address && msg[2] == 9)) {
                    if let Some(worker) = &mut loader {
                        worker.cancel();
                    }
                    submitted = None;
                    destination_failed = false;
                    address::set(address, history.current());
                    let suffix =
                        folder_status(awaiting_first, unavailable, false, public_unavailable);
                    SetWindowTextW(
                        frame,
                        wide(format!("Lacksan | {}{suffix}", history.current().display())).as_ptr(),
                    );
                    SetFocus(list);
                    continue;
                }
                if (event == 0x100 && msg[2] == 0x4c && GetKeyState(0x11) < 0)
                    || (alt && msg[2] == 0x44)
                    || (event == 0x100 && h == list && msg[2] == 9)
                {
                    address::select(address);
                    continue;
                }
                if h == address && event == 0x100 {
                    match msg[2] {
                        13 => {
                            address_request = Some(address::read(address));
                            continue;
                        }
                        9 | 27 => {
                            address::set(address, history.current());
                            if destination_failed {
                                destination_failed = false;
                                let suffix = folder_status(
                                    awaiting_first,
                                    unavailable,
                                    false,
                                    public_unavailable,
                                );
                                SetWindowTextW(
                                    frame,
                                    wide(format!(
                                        "Lacksan | {}{suffix}",
                                        history.current().display()
                                    ))
                                    .as_ptr(),
                                );
                            }
                            SetFocus(list);
                            continue;
                        }
                        _ => {}
                    }
                }
                // WM_SYSKEYDOWN with the Alt context bit. Leave IME and text editing alone.
                if alt {
                    pending = match msg[2] {
                        0x25 => Some(Action::Back),
                        0x27 => Some(Action::Forward),
                        0x26 => Some(Action::Up),
                        _ => None,
                    };
                    if pending.is_some() {
                        continue;
                    }
                }
                if event == 0x100 && msg[2] == 0x74 {
                    pending = Some(Action::Open(history.current().to_owned()));
                    continue;
                }
            }
            if h == frame && event == LOAD_READY {
                continue;
            }
            if h == frame && event == folder_watch::READY {
                folder_ready = mode == 1;
                continue;
            }
            if h == frame && event == program_watch::READY {
                if let Some(next) = program_watch.as_ref().and_then(|w| w.take()) {
                    if searching && catalog != next {
                        let selected = SendMessageW(list, 0x188, 0, 0) as usize;
                        let keep = catalog.selection_after(&query, selected, &next);
                        results = search_ui::render_selected(list, &next, &query, keep);
                        SetWindowTextW(frame, wide("Lacksan | Programs").as_ptr());
                    }
                    catalog = next;
                }
                continue;
            }
            if searching
                && !ime::pending_search()
                && (event == search_ui::CHANGED || event == 0x100 || event == 0x203)
            {
                // Check synchronously before activation even if EN_CHANGE is still queued.
                let current = search_ui::query(edit);
                if query != current {
                    query = current;
                    results = search_ui::render(list, &catalog, &query);
                }
            }
            if event == search_ui::CHANGED {
                continue;
            }
            if let Some(update) = watch.refresh(h, event, msg[2]) {
                match update {
                    task_events::Refresh::All => refresh_tasks = true,
                    task_events::Refresh::Slots => refresh_bar = true,
                }
                continue;
            }
            if event == 0x100 && GetKeyState(0x11) < 0 {
                match msg[2] {
                    0x46 => {
                        if searching {
                            SetFocus(edit);
                            SendMessageW(edit, 0xb1, 0, -1);
                        } else {
                            mode = 2;
                            dirty = true;
                        }
                        continue;
                    }
                    0x30 => {
                        mode = 3;
                        dirty = true;
                        refresh_tasks = true;
                        continue;
                    }
                    0x31..=0x34 => {
                        activate_slot(frame, scoped, &bar, msg[2] - 0x31);
                        continue;
                    }
                    _ => {}
                }
            }
            if searching && event == 0x100 && (h == edit || h == list) {
                match msg[2] {
                    27 => {
                        if query.is_empty() {
                            mode = 1;
                            dirty = true;
                        } else {
                            SetWindowTextW(edit, wide("").as_ptr());
                            SetFocus(edit);
                        }
                        continue;
                    }
                    9 => {
                        SetFocus(if h == edit { list } else { edit });
                        continue;
                    }
                    38 | 40 if h == edit => {
                        let count = SendMessageW(list, 0x18b, 0, 0);
                        if count > 0 {
                            let i = SendMessageW(list, 0x188, 0, 0);
                            let delta = if msg[2] == 40 { 1 } else { -1 };
                            SendMessageW(list, 0x186, (i + delta).clamp(0, count - 1) as usize, 0);
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            let enter = event == 0x100 && msg[2] == 13;
            // Clicks include native Space and accessibility activation. A raw
            // mouse release outside a button must never invoke it.
            let clicked = h == frame && event == keyboard::native::CLICK;
            if clicked || (enter && h != list && h != edit) {
                let id = if clicked {
                    msg[2] as i32
                } else {
                    GetDlgCtrlID(h)
                };
                match id {
                    1 => {
                        let roots = folder_items::DESKTOP.get_or_init(|| icon_grid::roots(home));
                        pending = Some(Action::Open(roots.personal.clone()));
                    }
                    2 => {
                        mode = 2;
                        dirty = true
                    }
                    20..=23 => {
                        let index = (id - 20) as usize;
                        if !clicked || bar.get(index).is_some_and(|task| task.hwnd == msg[3] as H) {
                            activate_slot(frame, scoped, &bar, index);
                        }
                    }
                    3 | 24 => {
                        refresh_tasks = true;
                        mode = 3;
                        dirty = true
                    }
                    4 if mode == 1 => pending = Some(Action::Up),
                    6 if mode == 1 => pending = Some(Action::Back),
                    7 if mode == 1 => pending = Some(Action::Forward),
                    5 => {
                        if mode == 2 {
                            if let Some(worker) = &program_watch {
                                worker.refresh();
                                continue;
                            }
                        }
                        refresh_tasks = true;
                        if mode == 1 {
                            pending = Some(Action::Open(history.current().to_owned()));
                        } else {
                            dirty = true;
                        }
                    }
                    _ => {}
                }
                continue;
            }
            let edit_enter = searching && h == edit && enter;
            if !edit_enter {
                TranslateMessage(msg.as_ptr());
                DispatchMessageW(msg.as_ptr());
            }
            if edit_enter || (h == list && (event == 0x203 || enter)) {
                // A range must never launch an arbitrary member or a batch.
                if mode == 1 && view.count(list) != 1 {
                    continue;
                }
                let i = view.selected(list, mode == 1);
                if event == 0x203 && !view.hit_selected(list, msg[3], i) {
                    continue;
                }
                if mode == 3 {
                    if let Some(task) = windows.get(i) {
                        activate(task);
                    }
                } else if let Some(p) = if searching {
                    catalog.matches(&query).get(i).map(|entry| &entry.path)
                } else {
                    paths.get(i)
                } {
                    if searching && !p.is_file() {
                        alerts.push(Notice::Shortcut);
                        SetWindowTextW(
                            frame,
                            wide("Lacksan | Missing shortcut. Use Refresh.").as_ptr(),
                        );
                        continue;
                    }
                    if p.is_dir() {
                        history.remember(Some(p));
                        pending = Some(Action::Open(p.clone()));
                    } else if ShellExecuteW(frame, null(), wide(p).as_ptr(), null(), null(), 1)
                        <= 32
                    {
                        alerts.push(Notice::OpenFailed);
                        SetWindowTextW(frame, wide("Lacksan | Open failed").as_ptr());
                    }
                }
            }
        }
    }
}
