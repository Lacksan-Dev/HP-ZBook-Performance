// Shared Win32 resources. The worker owns notifications and closes them
// before switching directories. Command events stay alive through Arc owners.
use super::{wide, H};
use std::path::Path;
pub const WAIT_TIMEOUT: u32 = 258;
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
pub struct Event(pub H);
impl Event {
    pub fn new(manual: bool) -> Option<Self> {
        let h = unsafe { CreateEventW(std::ptr::null(), manual.into(), 0, std::ptr::null()) };
        (h != 0).then(|| Self(h))
    }
    pub fn signal(&self) {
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
pub struct Notification(pub H);
impl Drop for Notification {
    fn drop(&mut self) {
        unsafe {
            FindCloseChangeNotification(self.0);
        }
    }
}

pub fn wait(handles: &[H], ms: u32) -> u32 {
    unsafe { WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, ms) }
}

impl Notification {
    pub fn open(path: &Path, subtree: bool) -> Option<Self> {
        let h = unsafe {
            FindFirstChangeNotificationW(wide(path).as_ptr(), subtree.into(), FILE_AND_DIR_NAMES)
        };
        (h != -1 && h != 0).then(|| Self(h))
    }
}
