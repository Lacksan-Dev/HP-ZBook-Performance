// Lazy, single-worker directory monitor. Only the UI thread owns the list box.
use super::{programs::Programs, wide, H};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
};
pub const READY: u32 = 0x8000 + 43;
const WAIT_TIMEOUT: u32 = 258;
const FILE_AND_DIR_NAMES: u32 = 3;
#[link(name = "kernel32")]
extern "system" {
    fn CreateEventW(attrs: *const u8, manual: i32, initial: i32, name: *const u16) -> H;
    fn SetEvent(event: H) -> i32;
    fn CloseHandle(event: H) -> i32;
    fn FindFirstChangeNotificationW(path: *const u16, subtree: i32, filter: u32) -> H;
    fn FindCloseChangeNotification(h: H) -> i32;
    fn WaitForMultipleObjects(n: u32, handles: *const H, all: i32, ms: u32) -> u32;
}
#[link(name = "user32")]
extern "system" {
    fn PostMessageW(h: H, m: u32, w: usize, l: H) -> i32;
}

struct Event(H);
impl Event {
    fn new(manual: bool) -> Option<Self> {
        let h = unsafe { CreateEventW(std::ptr::null(), manual.into(), 0, std::ptr::null()) };
        (h != 0).then(|| Self(h))
    }
    fn signal(&self) {
        unsafe {
            SetEvent(self.0);
        }
    }
}
impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
struct Notification(H);
impl Drop for Notification {
    fn drop(&mut self) {
        unsafe {
            FindCloseChangeNotification(self.0);
        }
    }
}

fn roots() -> Vec<PathBuf> {
    ["APPDATA", "ProgramData"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|p| PathBuf::from(p).join(r"Microsoft\Windows\Start Menu\Programs"))
        .collect()
}
pub fn scan() -> Programs {
    let mut paths = vec![];
    for root in roots() {
        super::shortcuts(&root, &mut paths, 12);
    }
    Programs::build(paths)
}
struct Shared {
    stop: Event,
    refresh: Event,
    latest: Mutex<Option<Programs>>,
}
pub struct Watch(Arc<Shared>);
impl Watch {
    pub fn start(frame: H) -> Option<Self> {
        let shared = Arc::new(Shared {
            stop: Event::new(true)?,
            refresh: Event::new(false)?,
            latest: Mutex::new(None),
        });
        let worker = Arc::clone(&shared);
        thread::Builder::new()
            .name("program-index".into())
            .spawn(move || run(frame, worker))
            .ok()?;
        Some(Self(shared))
    }
    pub fn refresh(&self) {
        self.0.refresh.signal();
    }
    pub fn take(&self) -> Option<Programs> {
        self.0.latest.lock().ok()?.take()
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        self.0.stop.signal();
    }
}
fn wait(handles: &[H], ms: u32) -> u32 {
    unsafe { WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, ms) }
}
fn run(frame: H, shared: Arc<Shared>) {
    let paths = roots();
    let commands = [shared.stop.0, shared.refresh.0];
    loop {
        // Arm before enumeration. Events arriving during a scan trigger another pass.
        // Reopen handles after every invalidation to follow replaced directories.
        let watches: Vec<_> = paths
            .iter()
            .filter_map(|path| {
                let h = unsafe {
                    FindFirstChangeNotificationW(wide(path).as_ptr(), 1, FILE_AND_DIR_NAMES)
                };
                (h != -1 && h != 0).then(|| Notification(h))
            })
            .collect();
        let mut handles = commands.to_vec();
        handles.extend(watches.iter().map(|w| w.0));
        let next = scan();
        if wait(&commands[..1], 0) == 0 {
            return;
        }
        let Ok(mut slot) = shared.latest.lock() else {
            return;
        };
        *slot = Some(next);
        drop(slot);
        // No pointers or paths travel through the Windows message queue.
        unsafe {
            PostMessageW(frame, READY, 0, 0);
        }
        let timeout = if watches.len() == paths.len() {
            60_000
        } else {
            5_000
        };
        match wait(&handles, timeout) {
            0 => return,
            1 | WAIT_TIMEOUT => continue,
            n if n < handles.len() as u32 => {
                // Bound burst delay even if an installer keeps writing.
                if wait(&commands, 80) == 0 {
                    return;
                }
            }
            _ => {
                if wait(&commands, 5_000) == 0 {
                    return;
                }
            }
        }
    }
}
