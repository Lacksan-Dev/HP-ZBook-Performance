// Events invalidate the snapshot. Only the UI loop reads window titles and renders.
use super::{SetTimer, H};
use std::cell::Cell;

const WATCHDOG: usize = 1;
const BURST: usize = 2;
const DESTROY: u32 = 0x8001;
const HIDE: u32 = 0x8003;
const NAME: u32 = 0x800c;
const SKIP_OWN_PROCESS: u32 = 2;
const WM_TIMER: u32 = 0x113;

type Callback = extern "system" fn(H, u32, H, i32, i32, u32, u32);
#[link(name = "user32")]
extern "system" {
    fn SetWinEventHook(
        first: u32,
        last: u32,
        module: H,
        cb: Callback,
        pid: u32,
        tid: u32,
        flags: u32,
    ) -> H;
    fn UnhookWinEvent(h: H) -> i32;
    fn KillTimer(h: H, id: usize) -> i32;
    fn GetAncestor(h: H, flags: u32) -> H;
}

// Out-of-context events run on the registering UI thread. No references into
// the mutable UI model cross an FFI call, even during a reentrant callback.
thread_local! {
    static FRAME: Cell<H> = const {Cell::new(0)};
    static PENDING: Cell<bool> = const {Cell::new(false)};
}
extern "system" fn invalidate(_: H, event: u32, hwnd: H, object: i32, child: i32, _: u32, _: u32) {
    if hwnd == 0 || object != 0 || child != 0 {
        return;
    }
    // A destroyed HWND can already be invalid by the time we receive its event.
    if event != DESTROY && unsafe { GetAncestor(hwnd, 2) } != hwnd {
        return;
    }
    let frame = FRAME.with(Cell::get);
    if frame == 0 || PENDING.with(|v| v.replace(true)) {
        return;
    }
    // Bound the delay from the first event, even under continuous title changes.
    if unsafe { SetTimer(frame, BURST, 20, 0) } == 0 {
        PENDING.with(|v| v.set(false));
    }
}

pub struct Watch {
    frame: H,
    hooks: Vec<H>,
}
impl Watch {
    pub fn new(frame: H) -> Self {
        let mut watch = Self {
            frame,
            hooks: Vec::new(),
        };
        if !cfg!(poll_only) {
            FRAME.with(|v| v.set(frame));
            for (first, last) in [(DESTROY, HIDE), (NAME, NAME)] {
                let hook =
                    unsafe { SetWinEventHook(first, last, 0, invalidate, 0, 0, SKIP_OWN_PROCESS) };
                if hook == 0 {
                    watch.detach();
                    break;
                }
                watch.hooks.push(hook);
            }
        }
        let interval = if watch.hooks.is_empty() { 500 } else { 10_000 };
        assert_ne!(unsafe { SetTimer(frame, WATCHDOG, interval, 0) }, 0);
        watch
    }
    #[cfg(task_metrics)]
    pub fn mode(&self) -> H {
        if self.hooks.len() == 2 {
            2
        } else {
            1
        }
    }
    pub fn refresh(&self, hwnd: H, event: u32, id: usize) -> bool {
        if hwnd != self.frame || event != WM_TIMER {
            return false;
        }
        match id {
            WATCHDOG => true,
            BURST => {
                unsafe {
                    KillTimer(self.frame, BURST);
                }
                PENDING.with(|v| v.replace(false))
            }
            _ => false,
        }
    }
    fn detach(&mut self) {
        FRAME.with(|v| v.set(0));
        PENDING.with(|v| v.set(false));
        unsafe {
            for hook in self.hooks.drain(..) {
                UnhookWinEvent(hook);
            }
            KillTimer(self.frame, BURST);
        }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        self.detach();
        unsafe {
            KillTimer(self.frame, WATCHDOG);
        }
    }
}
