// Two companions per writable fixture grid. Only the grid writes.
// The UI threads exchange a target snapshot, never paths from messages.
use crate::{
    rename::{self, Direction},
    transfer::{
        native::{DropTarget, Scope, Ticket},
        Stage,
    },
    virtual_list::View,
    History, SendMessageW, H,
};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread::{Builder, JoinHandle},
};

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}

#[link(name = "user32")]
extern "system" {
    fn ClientToScreen(hwnd: H, pt: *mut Point) -> i32;
    fn ScreenToClient(hwnd: H, pt: *mut Point) -> i32;
    fn WindowFromPoint(pt: Point) -> H;
    fn GetClientRect(hwnd: H, rect: *mut i32) -> i32;
}

#[derive(Clone)]
struct Surface {
    frame: H,
    list: H,
    // A plain list accepts only blank space. A report exposes a separate strip.
    blank_top: Option<i32>,
    target: Arc<DropTarget>,
}
// Both input paths reserve the same destination. Keep the visit check and
// reservation atomic with respect to navigation and window teardown.
type Delivery = (Arc<DropTarget>, Arc<Ticket>);
#[derive(Default)]
struct State {
    surface: Option<Surface>,
    delivery: Option<Delivery>,
    replay: Option<(Arc<DropTarget>, &'static str)>,
}
type Link = Arc<Mutex<State>>;

impl State {
    fn drag_surface(&self) -> Option<&Surface> {
        self.surface.as_ref().filter(|v| v.blank_top.is_some())
    }

    // Match the complete folder identity at dispatch. Bind the hint to
    // this exact visit so a queued wake cannot cross navigation.
    fn queue_replay(&mut self, dest: &DropTarget, label: &'static str) -> Option<H> {
        let surface = self
            .surface
            .as_ref()
            .filter(|s| s.target.as_ref() == dest)?;
        self.replay = Some((surface.target.clone(), label));
        Some(surface.frame)
    }

    fn take_replay(&mut self, current: Option<&Arc<DropTarget>>) -> Option<&'static str> {
        if self.delivery.is_some() {
            return None;
        }
        let (visit, label) = self.replay.take()?;
        Arc::ptr_eq(current?, &visit).then_some(label)
    }

    fn reserve(&mut self, dest: &Arc<DropTarget>, ticket: &Arc<Ticket>) -> bool {
        if self
            .delivery
            .as_ref()
            .is_some_and(|(_, active)| !active.finished())
        {
            return false;
        }
        self.replay = None;
        self.delivery = Some((dest.clone(), ticket.clone()));
        true
    }

    fn release(&mut self, ticket: &Arc<Ticket>) {
        if self
            .delivery
            .as_ref()
            .is_some_and(|(_, active)| Arc::ptr_eq(active, ticket))
        {
            self.delivery = None;
        }
    }
}

#[test]
fn replay_is_coalesced_scoped_to_a_visit_and_superseded_by_new_copies() {
    let dest = DropTarget::test_visit();
    let mut state = State::default();
    assert_eq!(state.queue_replay(&dest, "undo"), None);
    state.surface = Some(Surface {
        frame: 7,
        list: 8,
        blank_top: Some(0),
        target: dest.clone(),
    });
    let same_path = DropTarget::test_visit();
    assert_eq!(state.queue_replay(&dest, "undo"), Some(7));
    assert_eq!(state.take_replay(Some(&same_path)), None);
    state.queue_replay(&dest, "undo");
    state.queue_replay(&dest, "redo");
    assert_eq!(state.take_replay(Some(&dest)), Some("redo"));
    assert_eq!(state.take_replay(Some(&dest)), None);
    state.queue_replay(&dest, "undo");
    let ticket = Ticket::new(1, 0);
    assert!(state.reserve(&dest, &ticket));
    state.release(&ticket);
    assert_eq!(state.take_replay(Some(&dest)), None);
}

#[test]
fn switching_to_a_report_keeps_the_visit_but_revokes_pointer_access() {
    let visit = DropTarget::test_visit();
    let mut state = State::default();
    state.surface = Some(Surface {
        frame: 7,
        list: 15,
        blank_top: Some(100),
        target: visit.clone(),
    });
    assert!(state.drag_surface().is_some());
    state.surface = Some(Surface {
        frame: 7,
        list: 13,
        blank_top: None,
        target: visit.clone(),
    });
    assert!(state.drag_surface().is_none());
    assert_eq!(state.queue_replay(&visit, "undo"), Some(7));
    assert_eq!(state.take_replay(Some(&visit)), Some("undo"));
}

#[test]
fn late_completion_cannot_displace_a_new_drop() {
    let mut state = State::default();
    let dest = DropTarget::test_visit();
    let first = Ticket::new(1, 0);
    let next = Ticket::new(2, 0);
    assert!(state.reserve(&dest, &first));
    first.cancel();
    assert!(!state.reserve(&dest, &next));
    first.finish(Stage::Failed);
    assert!(state.reserve(&dest, &next));
    state.release(&first);
    assert!(Arc::ptr_eq(&state.delivery.as_ref().unwrap().1, &next));
    state.release(&next);
    assert!(state.delivery.is_none());
}

// This private selection is shared only by a single grid's companions.
// The source visit stays bound across selection changes, never across navigation.
struct Selection {
    source: Arc<DropTarget>,
    rows: Vec<PathBuf>,
}

#[derive(Clone, Default)]
pub struct Keys(Arc<Mutex<Option<Arc<Selection>>>>);

struct Reveal {
    visit: Arc<DropTarget>,
    names: Vec<std::ffi::OsString>,
    since: std::time::Instant,
    attempted: bool,
}

impl Reveal {
    fn resolve(
        &mut self,
        paths: &[PathBuf],
        live: bool,
        refresh: impl FnOnce(&Path),
    ) -> Option<Vec<usize>> {
        if self.attempted && !live {
            return None;
        }
        let rows = crate::transfer::output_rows(paths, &self.names);
        // One request per batch, even if unrelated changes keep producing
        // partial snapshots. A listing that arrived first needs no extra I/O.
        if !self.attempted && rows.is_none() {
            refresh(&self.visit.path);
        }
        self.attempted = true;
        rows
    }
}

#[test]
fn reveal_requests_one_refresh_only_when_the_listing_lags() {
    let new = || Reveal {
        visit: DropTarget::test_visit(),
        names: vec!["a".into(), "b".into()],
        since: std::time::Instant::now(),
        attempted: false,
    };
    let full = [PathBuf::from("a"), PathBuf::from("b"), PathBuf::from("c")];
    let mut pending = new();
    let mut requests = 0;
    assert_eq!(pending.resolve(&full[..1], false, |_| requests += 1), None);
    assert_eq!(pending.resolve(&full[..1], true, |_| requests += 1), None);
    assert_eq!(pending.resolve(&full, false, |_| requests += 1), None);
    assert_eq!(
        pending.resolve(&full, true, |_| requests += 1),
        Some(vec![0, 1])
    );
    assert_eq!(
        new().resolve(&full, false, |_| requests += 1),
        Some(vec![0, 1])
    );
    assert_eq!(requests, 1);
}

pub struct Receiver {
    reveal: Option<Reveal>,
    pub slot: i32,
    keys: Keys,
    pub notice: Option<Stage>,
    timer: bool,
    pub anchor: Arc<DropTarget>,
    outbound: Outbound,
    pub scope: Scope,
    pub current: Option<Arc<DropTarget>>,
    link: Link,
}

const PASTE_TIMER: usize = 7;

impl Receiver {
    fn delivery(&self) -> Option<Delivery> {
        self.link.lock().ok()?.delivery.clone()
    }

    pub fn user_input(&mut self) {
        self.reveal = None;
        if let Some((_, ticket)) = self.delivery() {
            ticket.take_outputs();
        }
    }

    // Worker completion and directory notification may arrive in either
    // order. Retry only on a fresh listing, never from a polling timer.
    pub unsafe fn reveal_outputs(
        &mut self,
        list: H,
        view: &View,
        paths: &[PathBuf],
        live: bool,
        refresh: impl FnOnce(&Path),
    ) {
        let Some(pending) = &mut self.reveal else {
            return;
        };
        if !self
            .current
            .as_ref()
            .is_some_and(|now| Arc::ptr_eq(now, &pending.visit))
            || pending.since.elapsed().as_secs() >= 5
        {
            self.reveal = None;
            return;
        }
        let Some(rows) = pending.resolve(paths, live, refresh) else {
            return;
        };
        self.reveal = None;
        view.reveal(list, &rows, paths.len());
    }

    pub fn replay_update(&mut self, refresh: impl FnOnce(&Path)) -> Option<Stage> {
        let label = self.link.lock().ok()?.take_replay(self.current.as_ref())?;
        self.reveal = None;
        refresh(&self.current.as_ref()?.path);
        self.notice = Some(Stage::Recovery(label));
        self.notice
    }

    pub fn cancel_paste(&self) -> bool {
        if let Some((_, ticket)) = self.delivery() {
            ticket.cancel();
            return true;
        }
        false
    }

    pub unsafe fn status(&mut self, frame: H) -> Option<Stage> {
        let Some((dest, ticket)) = self.delivery() else {
            return self.notice;
        };
        self.reveal = None;
        let same_visit = self
            .current
            .as_ref()
            .is_some_and(|now| Arc::ptr_eq(now, &dest));
        if !same_visit {
            ticket.cancel();
        }
        // A drop arrives from the desktop thread. Only this UI thread
        // installs timers and opens prompts. Keep locks out of modal loops.
        if !self.timer && !ticket.finished() {
            self.timer = crate::SetTimer(frame, PASTE_TIMER, 50, 0) != 0;
            if !self.timer {
                ticket.cancel();
            }
        }
        let (stage, finished) = ticket.poll(frame);
        if finished {
            #[link(name = "user32")]
            extern "system" {
                fn KillTimer(frame: H, id: usize) -> i32;
            }
            if self.timer {
                KillTimer(frame, PASTE_TIMER);
                self.timer = false;
            }
            if let Ok(mut state) = self.link.lock() {
                state.release(&ticket);
                if same_visit && state.delivery.is_none() && matches!(stage, Stage::Done(_)) {
                    if let Some(names) = ticket.take_outputs().filter(|names| !names.is_empty()) {
                        self.reveal = Some(Reveal {
                            visit: dest,
                            names,
                            since: std::time::Instant::now(),
                            attempted: false,
                        });
                    }
                }
            }
            self.notice = same_visit.then_some(stage);
        }
        same_visit.then_some(stage)
    }

    pub unsafe fn command(
        &mut self,
        frame: H,
        key: usize,
        ready: bool,
        list: H,
        view: &View,
        paths: &[PathBuf],
    ) -> Stage {
        // A new key can arrive between desktop completion and our timer tick.
        if self.delivery().is_some() {
            let current = self.status(frame);
            if self.delivery().is_some() {
                return current.unwrap_or(Stage::Stopping);
            }
        }
        let target = self
            .current
            .as_ref()
            .filter(|_| ready && crate::GetCapture() == 0);
        if key == 0x43 {
            let selection = target
                .ok_or(Stage::Drag("Choose a personal folder"))
                .and_then(|source| {
                    let rows = crate::transfer::peer_rows(paths, view.count(list), || {
                        view.indices(list, paths.len())
                    })?;
                    Ok(Arc::new(Selection {
                        source: source.clone(),
                        rows,
                    }))
                });
            let Ok(mut slot) = self.keys.0.lock() else {
                return Stage::Failed;
            };
            // A rejected Ctrl+C clears old data rather than reusing it on paste.
            *slot = selection.as_ref().ok().cloned();
            return selection.map_or_else(|e| e, |s| Stage::Ready(s.rows.len()));
        }
        let Some(dest) = target else {
            return Stage::Drag("Choose a personal folder");
        };
        if let Some(direction) = rename::shortcut(true, key) {
            let ticket = Ticket::recovery(frame);
            if !self
                .link
                .lock()
                .is_ok_and(|mut state| state.reserve(dest, &ticket))
            {
                return Stage::Recovery("Destination busy");
            }
            if !self
                .outbound
                .send(Request::History(direction, dest.clone(), ticket.clone()))
            {
                ticket.finish(Stage::Recovery("Desktop unavailable"));
            }
            return Stage::Recovery("Checking files");
        }
        let Some(selection) = self.keys.0.lock().ok().and_then(|s| s.clone()) else {
            return Stage::Drag("Copy from another folder first");
        };
        if Arc::ptr_eq(&selection.source, dest) {
            return Stage::Drag("Paste in the other window");
        }
        let ticket = Ticket::new(selection.rows.len(), frame);
        if !self
            .link
            .lock()
            .is_ok_and(|mut state| state.reserve(dest, &ticket))
        {
            return Stage::Failed;
        }
        if !self
            .outbound
            .send(Request::Paste(selection, dest.clone(), ticket.clone()))
        {
            ticket.finish(Stage::Failed);
        }
        Stage::Drag("Paste requested")
    }

    // Called on the receiving UI thread only. Refuse rows, scrollbars,
    // transient loads and views outside the original icon's subtree.
    pub unsafe fn publish(&self, frame: H, list: H, folder: &Path, ready: bool, strip: Option<H>) {
        let surface = self
            .current
            .as_ref()
            .filter(|t| ready && folder == t.path)
            .map(|target| {
                // Never send LB_GETCOUNT or LB_GETITEMRECT to a SysListView32.
                // Missing geometry disables drops without invalidating a visit.
                let blank_top = if let Some(zone) = strip {
                    (zone != 0 && crate::IsWindowVisible(zone) != 0).then_some(0)
                } else {
                    let count = SendMessageW(list, 0x18b, 0, 0);
                    let mut rect = [0i32; 4];
                    let valid = count == 0
                        || (count > 0
                            && SendMessageW(
                                list,
                                0x198,
                                (count - 1) as usize,
                                rect.as_mut_ptr() as H,
                            ) != -1);
                    valid.then_some(rect[3].max(0))
                };
                Surface {
                    frame,
                    list: strip.unwrap_or(list),
                    blank_top,
                    target: target.clone(),
                }
            });
        if let Ok(mut slot) = self.link.lock() {
            slot.surface = surface;
        }
    }
    pub fn clear(&self) {
        if let Ok(mut slot) = self.link.lock() {
            slot.surface = None;
            slot.replay = None;
        }
    }
}
impl Drop for Receiver {
    fn drop(&mut self) {
        self.clear();
        self.cancel_paste();
    }
}

pub struct Peer {
    slot: i32,
    hover: Cell<Option<Hover>>,
    pub path: PathBuf,
    link: Link,
    worker: JoinHandle<()>,
    inbox: Inbox,
}

impl Peer {
    pub fn running(&self) -> bool {
        !self.worker.is_finished()
    }

    pub fn open(
        peers: &mut Vec<Self>,
        frame: H,
        home: &Path,
        path: &Path,
        scope: Scope,
        keys: Keys,
    ) -> &'static str {
        if peers.iter().any(|p| p.path == path) {
            return "Folder already open";
        }
        let Some(slot) = (0..2).find(|i| peers.iter().all(|p| p.slot != *i)) else {
            return "Close a companion first";
        };
        let link = Link::default();
        let shared = link.clone();
        let inbox = Inbox::default();
        let outbound = Outbound {
            frame,
            inbox: inbox.clone(),
            press: None,
        };
        let home = home.to_owned();
        let folder = path.to_owned();
        let Ok(worker) = Builder::new().name("fixture-folder".into()).spawn(move || {
            // File I/O stays off the drag thread. The writer will check
            // this identity against the pinned directory before the first write.
            let Some(anchor) = scope.drop_target(&folder, None) else {
                return;
            };
            let receiver = Receiver {
                keys,
                notice: None,
                reveal: None,
                timer: false,
                slot,
                current: Some(anchor.clone()),
                anchor,
                scope,
                link: shared,
                outbound,
            };
            crate::run_frame(
                &home,
                History::new(folder),
                None,
                None,
                None,
                &crate::settings::Settings::load(None),
                None,
                Some(receiver),
            );
        }) else {
            return "Open failed";
        };
        peers.push(Self {
            path: path.to_owned(),
            slot,
            hover: Cell::default(),
            link,
            worker,
            inbox,
        });
        "Opening companion"
    }

    pub unsafe fn hit(&self, grid: H, packed: usize) -> Option<Arc<DropTarget>> {
        let mut pt = Point {
            x: packed as i16 as i32,
            y: (packed >> 16) as i16 as i32,
        };
        if ClientToScreen(grid, &mut pt) == 0 {
            return None;
        }
        self.hit_screen(pt)
    }

    unsafe fn hit_screen(&self, mut pt: Point) -> Option<Arc<DropTarget>> {
        let snapshot = self.link.lock().ok()?.drag_surface()?.clone();
        let blank_top = snapshot.blank_top?;
        let mut rect = [0i32; 4];
        // No locks held across calls into the window manager.
        let mut pid = 0;
        if crate::GetWindowThreadProcessId(snapshot.list, &mut pid) == 0
            || pid != std::process::id()
            || WindowFromPoint(pt) != snapshot.list
            || ScreenToClient(snapshot.list, &mut pt) == 0
            || GetClientRect(snapshot.list, rect.as_mut_ptr()) == 0
            || !(0..rect[2]).contains(&pt.x)
            || !(blank_top..rect[3]).contains(&pt.y)
            || !self.link.lock().ok()?.surface.as_ref().is_some_and(|now| {
                now.list == snapshot.list
                    && now.blank_top == snapshot.blank_top
                    && Arc::ptr_eq(&now.target, &snapshot.target)
            })
        {
            return None;
        }
        Some(snapshot.target)
    }
}

// No pointers or paths in window messages. At most one pending request.
// Coalesce mouse moves, but preserve a queued release or keyboard command.
pub const RETURN: u32 = 0x8000 + 51;
enum Request {
    History(Direction, Arc<DropTarget>, Arc<Ticket>),
    Paste(Arc<Selection>, Arc<DropTarget>, Arc<Ticket>),
    Hover(Point, Arc<()>),
    Cancel,
    Drop(Point, Arc<()>, Arc<DropTarget>, Vec<PathBuf>),
}
type Inbox = Arc<Mutex<Option<Request>>>;

// A coalesced move or cancellation must never reuse another drag's hover.
// Only the desktop thread owns this state. None inside Hover means desktop.
struct Hover {
    gesture: Arc<()>,
    target: Option<Arc<DropTarget>>,
}

struct Press {
    gesture: Arc<()>,
    scroll: ReportScroll,
    list: H,
    start: usize,
    row: usize,
    limits: [i32; 2],
    dragging: bool,
    source: Arc<DropTarget>,
    rows: Vec<PathBuf>,
}

// Owned by the press. Releasing capture, cancelling or closing the frame
// retires the timer, even if the source changes controls during a refresh.
const SCROLL_TIMER: usize = 8;
struct ReportScroll {
    frame: H,
    direction: i32,
    delay: u8,
}
impl ReportScroll {
    unsafe fn steer(&mut self, list: H, point: usize) {
        let mut rect = [0; 4];
        let direction = if GetClientRect(list, rect.as_mut_ptr()) != 0 {
            crate::grid_drag::edge(point, rect[2], rect[3], 64).unwrap_or(0)
        } else {
            0
        };
        if direction == self.direction {
            return;
        }
        self.stop();
        if direction != 0 && crate::SetTimer(self.frame, SCROLL_TIMER, 80, 0) != 0 {
            self.direction = direction;
            self.delay = 2;
        }
    }
    fn stop(&mut self) {
        if self.direction != 0 {
            unsafe {
                KillTimer(self.frame, SCROLL_TIMER);
            }
            self.direction = 0;
        }
    }
    unsafe fn tick(&mut self, list: H, len: usize) {
        if self.direction == 0 {
            return;
        }
        if self.delay > 0 {
            self.delay -= 1;
            return;
        }
        let top = SendMessageW(list, 0x1027, 0, 0);
        let page = SendMessageW(list, 0x1028, 0, 0);
        let next = if self.direction < 0 {
            top - 1
        } else {
            top + page
        };
        if page <= 0
            || !(0..len as H).contains(&next)
            || SendMessageW(list, 0x1013, next as usize, 0) == 0
            || SendMessageW(list, 0x1027, 0, 0) == top
        {
            self.stop();
        }
    }
}
impl Drop for ReportScroll {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Outbound {
    frame: H,
    inbox: Inbox,
    press: Option<Press>,
}

impl Outbound {
    unsafe fn send(&self, request: Request) -> bool {
        let Ok(mut slot) = self.inbox.lock() else {
            return false;
        };
        if matches!(
            *slot,
            Some(Request::Drop(..) | Request::Paste(..) | Request::History(..))
        ) {
            return false;
        }
        let wake = slot.is_none();
        *slot = Some(request);
        if wake && crate::PostMessageW(self.frame, RETURN, 0, 0) == 0 {
            *slot = None;
            return false;
        }
        true
    }
}

#[link(name = "user32")]
extern "system" {
    fn KillTimer(h: H, id: usize) -> i32;
    fn SetCapture(h: H) -> H;
    fn ReleaseCapture() -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
}

// LB_ITEMFROMPOINT also returns the nearest row for blank space.
unsafe fn row_at(list: H, packed: usize, count: usize, report: bool) -> Option<usize> {
    if report {
        // Only the owning UI thread passes pointers to the list view.
        // LVM_HITTEST accounts for scroll position and full-width row labels.
        let mut hit = [
            packed as i16 as i32,
            (packed >> 16) as i16 as i32,
            0,
            0,
            0,
            0,
        ];
        let row = SendMessageW(list, 0x1012, 0, hit.as_mut_ptr() as H);
        return (row >= 0 && (row as usize) < count && hit[2] & 6 != 0).then_some(row as usize);
    }
    let result = SendMessageW(list, 0x1a9, 0, packed as H);
    let index = result as u16 as usize;
    let mut rect = [0i32; 4];
    if result >> 16 != 0
        || index >= count
        || SendMessageW(list, 0x198, index, rect.as_mut_ptr() as H) == -1
    {
        return None;
    }
    let y = (packed >> 16) as i16 as i32;
    (rect[1]..rect[3]).contains(&y).then_some(index)
}

impl Receiver {
    pub unsafe fn drag_out(
        &mut self,
        frame: H,
        ready: bool,
        list: H,
        view: &View,
        paths: &[PathBuf],
        h: H,
        event: u32,
        w: usize,
        l: usize,
    ) -> bool {
        let out = &mut self.outbound;
        if let Some(mut press) = out.press.take() {
            if !ready
                || list != press.list
                || crate::GetCapture() != press.list
                || !self
                    .current
                    .as_ref()
                    .is_some_and(|p| Arc::ptr_eq(p, &press.source))
                || matches!(
                    event,
                    0x100
                        | 0x104
                        | 0x201
                        | 0x203
                        | 0x204
                        | 0x20a
                        | crate::display::CHANGED
                        | crate::keyboard::native::CLICK
                )
            {
                if crate::GetCapture() == press.list {
                    ReleaseCapture();
                }
                if press.dragging {
                    out.send(Request::Cancel);
                }
                return event == 0x100 && w == 27;
            }
            if h == frame && event == 0x113 && w == SCROLL_TIMER {
                press.scroll.tick(list, paths.len());
                out.press = Some(press);
                return true;
            }
            if h == list && (event == 0x202 || (event == 0x200 && w & 1 != 0)) {
                let mut pt = Point {
                    x: l as i16 as i32,
                    y: (l >> 16) as i16 as i32,
                };
                let mapped = ClientToScreen(list, &mut pt) != 0;
                if event == 0x202 {
                    ReleaseCapture();
                    if !press.dragging {
                        view.reveal(list, &[press.row], paths.len());
                    } else if mapped {
                        out.send(Request::Drop(pt, press.gesture, press.source, press.rows));
                    } else {
                        out.send(Request::Cancel);
                    }
                    return true;
                }
                press.dragging |= crate::grid_drag::moved(press.start, l, press.limits);
                if press.dragging && view.active {
                    press.scroll.steer(list, l);
                }
                if press.dragging && mapped {
                    out.send(Request::Hover(pt, press.gesture.clone()));
                }
                out.press = Some(press);
                return true;
            }
            out.press = Some(press);
            return false;
        }
        if !ready || h != list || event != 0x201 || w != 1 || crate::GetCapture() != 0 {
            return false;
        }
        let Some(source) = self.current.clone() else {
            return false;
        };
        let Some(row) = row_at(list, l, paths.len(), view.active) else {
            return false;
        };
        crate::SetFocus(list);
        SetCapture(list);
        if crate::GetCapture() != list {
            return false;
        }
        let selected = if view.active {
            SendMessageW(list, 0x102c, row, 2) & 2 != 0
        } else {
            SendMessageW(list, 0x187, row, 0) > 0
        };
        let rows = if selected {
            // Freeze the selected paths once. Never let scrolling or a
            // partial selection read silently change the requested batch.
            match crate::transfer::peer_rows(paths, view.count(list), || {
                view.indices(list, paths.len())
            }) {
                Ok(rows) => rows,
                Err(reason) => {
                    ReleaseCapture();
                    self.notice = Some(reason);
                    return true;
                }
            }
        } else {
            view.reveal(list, &[row], paths.len());
            vec![paths[row].clone()]
        };
        out.press = Some(Press {
            gesture: Arc::new(()),
            scroll: ReportScroll {
                frame,
                direction: 0,
                delay: 0,
            },
            list,
            start: l,
            row,
            source,
            rows,
            dragging: false,
            limits: [GetSystemMetrics(68), GetSystemMetrics(69)],
        });
        true
    }
}

// Only the grid thread can issue pointer-bearing list-view messages.
unsafe fn background(grid: H, mut pt: Point) -> bool {
    let mut rect = [0i32; 4];
    if crate::GetDlgCtrlID(grid) != 14
        || WindowFromPoint(pt) != grid
        || ScreenToClient(grid, &mut pt) == 0
        || GetClientRect(grid, rect.as_mut_ptr()) == 0
        || !(0..rect[2]).contains(&pt.x)
        || !(0..rect[3]).contains(&pt.y)
    {
        return false;
    }
    let mut hit = [pt.x, pt.y, 0, 0, 0, 0];
    SendMessageW(grid, 0x1012, 0, hit.as_mut_ptr() as H) == -1 && hit[2] & 1 != 0
}

impl Peer {
    // A desktop target needs no ticket. A companion target must accept
    // delivery or the drop is refused, never redirected to the desktop.
    pub unsafe fn route_drop(
        peers: &[Peer],
        target: Option<Arc<DropTarget>>,
        count: usize,
    ) -> Result<Option<Delivery>, ()> {
        let Some(dest) = target else { return Ok(None) };
        let (link, frame) = peers
            .iter()
            .find_map(|p| {
                let state = p.link.lock().ok()?;
                let v = state.drag_surface()?;
                Arc::ptr_eq(&v.target, &dest).then_some((&p.link, v.frame))
            })
            .ok_or(())?;
        let ticket = Ticket::new(count, frame);
        {
            let mut state = link.lock().map_err(|_| ())?;
            if !state
                .drag_surface()
                .is_some_and(|v| v.frame == frame && Arc::ptr_eq(&v.target, &dest))
                || !state.reserve(&dest, &ticket)
            {
                return Err(());
            }
        }
        if crate::PostMessageW(frame, 0, 0, 0) == 0 {
            ticket.finish(Stage::Failed);
            link.lock().map_err(|_| ())?.release(&ticket);
            return Err(());
        }
        Ok(Some((dest, ticket)))
    }

    pub fn replayed(&self, dest: &DropTarget, label: &'static str) {
        let frame = self
            .link
            .lock()
            .ok()
            .and_then(|mut s| s.queue_replay(dest, label));
        if let Some(frame) = frame {
            crate::transfer::native::wake(frame);
        }
    }

    fn showing(&self, expected: &Arc<DropTarget>) -> bool {
        self.link.lock().ok().is_some_and(|s| {
            s.surface
                .as_ref()
                .is_some_and(|v| Arc::ptr_eq(&v.target, expected))
        })
    }

    pub unsafe fn receive(
        &self,
        peers: &[Peer],
        frame: H,
        grid: H,
        folder: &Path,
        shelf: &mut crate::Shelf,
        ready: bool,
    ) {
        let Some(request) = self.inbox.lock().ok().and_then(|mut slot| slot.take()) else {
            return;
        };
        let previous = self.hover.take();
        if !ready || shelf.scope().is_none() {
            match request {
                Request::Paste(_, _, ticket) | Request::History(_, _, ticket) => {
                    ticket.finish(Stage::Drag("Desktop unavailable"))
                }
                _ => {}
            }
            return;
        }
        let other = |pt| {
            peers
                .iter()
                .filter(|p| p.slot != self.slot)
                .find_map(|p| p.hit_screen(pt))
        };
        match request {
            Request::History(direction, dest, ticket) => {
                if !self.showing(&dest) {
                    ticket.finish(Stage::Recovery("Folder changed"));
                } else if let Err(reason) =
                    shelf.start_replay(frame, folder, direction, Some((&dest, ticket.clone())))
                {
                    ticket.finish(Stage::Recovery(reason));
                }
                return;
            }
            Request::Paste(selection, dest, ticket) => {
                if self.showing(&dest)
                    && peers
                        .iter()
                        .any(|p| p.slot != self.slot && p.showing(&selection.source))
                {
                    shelf.copy_from_peer(
                        frame,
                        folder,
                        selection.source.clone(),
                        selection.rows.clone(),
                        Some((dest, ticket)),
                    );
                } else {
                    ticket.finish(Stage::Drag("Copy selection expired"));
                    shelf.drag_status("Copy selection expired");
                }
                return;
            }
            Request::Hover(pt, gesture) => {
                let target = other(pt);
                let status = if target.is_some() {
                    "Copy between folders"
                } else if background(grid, pt) {
                    "Copy to desktop"
                } else {
                    shelf.drag_status("Choose empty desktop or folder space");
                    return;
                };
                self.hover.set(Some(Hover { gesture, target }));
                shelf.drag_status(status);
                return;
            }
            Request::Drop(pt, gesture, source, rows) => {
                let confirmed = previous
                    .filter(|h| Arc::ptr_eq(&h.gesture, &gesture))
                    .filter(|h| match &h.target {
                        Some(dest) => other(pt).is_some_and(|now| Arc::ptr_eq(dest, &now)),
                        None => background(grid, pt),
                    });
                if let Some(hover) = confirmed {
                    if self.showing(&source) {
                        if let Ok(delivery) = Self::route_drop(peers, hover.target, rows.len()) {
                            shelf.copy_from_peer(frame, folder, source, rows, delivery);
                            return;
                        }
                    }
                }
            }
            Request::Cancel => {}
        }
        shelf.drag_status("Drop cancelled");
    }
}
