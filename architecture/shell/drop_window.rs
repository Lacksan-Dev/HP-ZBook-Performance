// One read-only file-manager companion per writable fixture grid.
// The two UI threads exchange a target snapshot, never paths from messages.
use crate::{
    transfer::native::{DropTarget, Scope},
    History, SendMessageW, H,
};
use std::{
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
    list: H,
    blank_top: i32,
    target: Arc<DropTarget>,
}
type Link = Arc<Mutex<Option<Surface>>>;

pub struct Receiver {
    pub anchor: Arc<DropTarget>,
    pub scope: Scope,
    pub current: Option<Arc<DropTarget>>,
    link: Link,
}

impl Receiver {
    // Called on the receiving UI thread only. Refuse rows, scrollbars,
    // transient loads and views outside the original icon's subtree.
    pub unsafe fn publish(&self, list: H, folder: &Path, ready: bool) {
        let mut surface = None;
        if let Some(target) = self.current.as_ref().filter(|t| ready && folder == t.path) {
            let count = SendMessageW(list, 0x18b, 0, 0); // LB_GETCOUNT
            let mut rect = [0i32; 4];
            if count == 0
                || (count > 0
                    && SendMessageW(list, 0x198, (count - 1) as usize, rect.as_mut_ptr() as H)
                        != -1)
            {
                surface = Some(Surface {
                    list,
                    blank_top: rect[3].max(0),
                    target: target.clone(),
                });
            }
        }
        if let Ok(mut slot) = self.link.lock() {
            *slot = surface;
        }
    }
    pub fn clear(&self) {
        if let Ok(mut slot) = self.link.lock() {
            *slot = None;
        }
    }
}
impl Drop for Receiver {
    fn drop(&mut self) {
        self.clear();
    }
}

pub struct Peer {
    pub path: PathBuf,
    link: Link,
    worker: JoinHandle<()>,
}

impl Peer {
    pub fn running(&self) -> bool {
        !self.worker.is_finished()
    }

    pub fn open(home: &Path, path: &Path, scope: Scope) -> Option<Self> {
        let link = Link::default();
        let shared = link.clone();
        let home = home.to_owned();
        let folder = path.to_owned();
        let worker = Builder::new()
            .name("fixture-folder".into())
            .spawn(move || {
                // File I/O stays off the drag thread. The writer will check
                // this identity against the pinned directory before the first write.
                let Some(anchor) = scope.drop_target(&folder, None) else {
                    return;
                };
                let receiver = Receiver {
                    current: Some(anchor.clone()),
                    anchor,
                    scope,
                    link: shared,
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
            })
            .ok()?;
        Some(Self {
            path: path.to_owned(),
            link,
            worker,
        })
    }

    pub unsafe fn hit(&self, grid: H, packed: usize) -> Option<Arc<DropTarget>> {
        let snapshot = self.link.lock().ok()?.clone()?;
        let mut pt = Point {
            x: packed as i16 as i32,
            y: (packed >> 16) as i16 as i32,
        };
        let mut rect = [0i32; 4];
        // No locks held across calls into the window manager.
        let mut pid = 0;
        if crate::GetWindowThreadProcessId(snapshot.list, &mut pid) == 0
            || pid != std::process::id()
            || ClientToScreen(grid, &mut pt) == 0
            || WindowFromPoint(pt) != snapshot.list
            || ScreenToClient(snapshot.list, &mut pt) == 0
            || GetClientRect(snapshot.list, rect.as_mut_ptr()) == 0
            || !(0..rect[2]).contains(&pt.x)
            || !(snapshot.blank_top..rect[3]).contains(&pt.y)
            || !self.link.lock().ok()?.as_ref().is_some_and(|now| {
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
