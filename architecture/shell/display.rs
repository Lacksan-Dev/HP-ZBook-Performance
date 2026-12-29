// One frame per UI thread. Geometry changes can arrive inside the system's
// modal sizing loop. Font and icon ownership stays in the outer message loop.
use super::{
    geometry::{px, BoxPx, Layout},
    placement::Placements,
    virtual_list::View,
    wide, IsIconic, IsWindowVisible, PostMessageW, SendMessageW, H,
};
pub const CHANGED: u32 = 0x8000 + 46;
type Proc = extern "system" fn(H, u32, usize, H, usize, usize) -> H;
#[link(name = "comctl32")]
extern "system" {
    fn SetWindowSubclass(h: H, proc: Proc, id: usize, data: usize) -> i32;
    fn RemoveWindowSubclass(h: H, proc: Proc, id: usize) -> i32;
    fn DefSubclassProc(h: H, m: u32, w: usize, l: H) -> H;
}
#[link(name = "user32")]
extern "system" {
    fn SetThreadDpiAwarenessContext(context: H) -> H;
    fn GetDpiForWindow(h: H) -> u32;
    fn GetDlgItem(h: H, id: i32) -> H;
    fn GetClientRect(h: H, r: *mut i32) -> i32;
    fn GetWindowRect(h: H, r: *mut i32) -> i32;
    fn SetWindowPos(h: H, after: H, x: i32, y: i32, w: i32, height: i32, flags: u32) -> i32;
    fn IsZoomed(h: H) -> i32;
    fn EnumDisplayMonitors(
        dc: H,
        clip: *const i32,
        cb: extern "system" fn(H, H, *const i32, H) -> i32,
        data: H,
    ) -> i32;
    fn MonitorFromWindow(h: H, flags: u32) -> H;
    fn MonitorFromRect(r: *const i32, flags: u32) -> H;
    fn GetMonitorInfoW(monitor: H, info: *mut i32) -> i32;
}
#[link(name = "gdi32")]
extern "system" {
    fn CreateFontW(
        height: i32,
        width: i32,
        esc: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike: u32,
        charset: u32,
        out: u32,
        clip: u32,
        quality: u32,
        pitch: u32,
        face: *const u16,
    ) -> H;
    fn DeleteObject(obj: H) -> i32;
}

pub unsafe fn enable() {
    // Per-monitor v2, then v1. A rejected request leaves the inherited context.
    if SetThreadDpiAwarenessContext(-4) == 0 {
        SetThreadDpiAwarenessContext(-3);
    }
}

unsafe fn place(h: H, b: BoxPx) {
    if h != 0 {
        SetWindowPos(h, 0, b.x, b.y, b.w, b.h, 0x14);
    } // no activation or z-order change
}
fn box_px(r: [i32; 4]) -> Option<BoxPx> {
    let w = r[2].checked_sub(r[0])?;
    let h = r[3].checked_sub(r[1])?;
    (w > 0 && h > 0).then_some(BoxPx {
        x: r[0],
        y: r[1],
        w,
        h,
    })
}

unsafe fn work_area(monitor: H) -> Option<BoxPx> {
    let mut info = [0i32; 10]; // MONITORINFO
    info[0] = 40;
    if monitor == 0 || GetMonitorInfoW(monitor, info.as_mut_ptr()) == 0 {
        return None;
    }
    box_px([info[5], info[6], info[7], info[8]])
}

unsafe fn fit(frame: H, rect: [i32; 4]) {
    if let (Some(bounds), Some(work)) = (box_px(rect), work_area(MonitorFromRect(rect.as_ptr(), 2)))
    {
        place(frame, bounds.fit(work));
    }
}

extern "system" fn collect(monitor: H, _dc: H, _rect: *const i32, data: H) -> i32 {
    // EnumDisplayMonitors is synchronous. Abort rather than using a partial set.
    unsafe {
        let Some(area) = work_area(monitor) else {
            return 0;
        };
        (*(data as *mut Vec<BoxPx>)).push(area);
        1
    }
}

#[cfg(scope_probe)]
static DISPLAY_COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(2);

// Enumerate on startup, topology notifications and cycle commands. No monitor names
// or handles are persisted. Invalid enumeration leaves the single-window path.
pub unsafe fn areas() -> Vec<BoxPx> {
    let mut work = Vec::<BoxPx>::new();
    if EnumDisplayMonitors(0, std::ptr::null(), collect, &mut work as *mut _ as H) == 0 {
        return Vec::new();
    }
    work.sort_unstable_by_key(|a| (a.x, a.y, a.w, a.h));
    work.dedup();
    #[cfg(scope_probe)]
    if !work.is_empty() {
        // Two overlapping preview frames on the single hosted runner display.
        work = vec![
            BoxPx {
                x: 10,
                y: 10,
                w: 700,
                h: 460,
            },
            BoxPx {
                x: 350,
                y: 60,
                w: 700,
                h: 460,
            },
        ];
        work.truncate(DISPLAY_COUNT.load(std::sync::atomic::Ordering::Acquire));
    }
    work
}

pub fn monitor(hwnd: H) -> H {
    unsafe {
        #[cfg(scope_probe)]
        {
            let mut rect = [0; 4];
            if GetWindowRect(hwnd, rect.as_mut_ptr()) == 0 {
                return 0;
            }
            if rect[0] < 300 {
                1
            } else {
                2
            }
        }
        #[cfg(not(scope_probe))]
        {
            MonitorFromWindow(hwnd, 2)
        }
    }
}

thread_local! {
    // The preview has a single top-level window on this UI thread.
    static ON_RESTORE: std::cell::Cell<bool> = const {std::cell::Cell::new(false)};
}
const RECHECK: u32 = 0x8000 + 47;

unsafe fn recover(frame: H) {
    refit(frame, None);
}

pub unsafe fn refit(frame: H, assigned: Option<BoxPx>) {
    // Leave Windows in charge of minimized or maximized bounds. Recheck the
    // normal rectangle only after Windows has finished restoring the frame.
    if IsIconic(frame) != 0 || IsZoomed(frame) != 0 {
        ON_RESTORE.with(|pending| pending.set(true));
        return;
    }
    let mut rect = [0; 4];
    if GetWindowRect(frame, rect.as_mut_ptr()) == 0 {
        return;
    }
    let Some(bounds) = box_px(rect) else {
        return;
    };
    let Some(work) = assigned.or_else(|| work_area(MonitorFromRect(rect.as_ptr(), 2))) else {
        return;
    };
    let target = bounds.fit(work);
    if target != bounds {
        place(frame, target);
    }
}
unsafe fn arrange(frame: H, dpi: u32) {
    let mut r = [0; 4];
    if IsIconic(frame) != 0 || GetClientRect(frame, r.as_mut_ptr()) == 0 || r[2] <= 0 || r[3] <= 0 {
        return;
    }
    let child = |id| GetDlgItem(frame, id);
    let input = IsWindowVisible(child(10)) != 0 || IsWindowVisible(child(12)) != 0;
    let layout = Layout::new(r[2], r[3], dpi, input);
    for (id, b) in [6, 7, 4, 1, 2, 3, 5].into_iter().zip(layout.tools) {
        place(child(id), b);
    }
    for (id, b) in (20..=24).zip(layout.tasks) {
        place(child(id), b);
    }
    place(child(10), layout.search);
    place(child(11), layout.label);
    place(child(12), layout.address);
    for id in [9, 13, 14] {
        place(child(id), layout.content);
    }
    let report = child(13);
    if report != 0 {
        SendMessageW(
            report,
            0x101e,
            0,
            (layout.content.w - px(30, dpi)).max(1) as H,
        );
    }
    let grid = child(14);
    if grid != 0 {
        let (x, y) = layout.spacing;
        SendMessageW(grid, 0x1035, 0, ((y << 16) | x) as H);
        SendMessageW(grid, 0x1016, 0, 0);
        let selected = SendMessageW(grid, 0x100c, usize::MAX, 2);
        if selected >= 0 {
            SendMessageW(grid, 0x1013, selected as usize, 0);
        }
    }
}
extern "system" fn notify(frame: H, m: u32, w: usize, l: H, id: usize, _: usize) -> H {
    unsafe {
        if matches!(m, 3 | 5 | 0x007e | 0x02e0) {
            super::task_events::frame_changed();
        }
        match m {
            // Only react to display topology and work-area notifications.
            // Never store or dereference WM_SETTINGCHANGE's optional string.
            #[cfg(scope_probe)]
            0x807d if w <= 2 => {
                DISPLAY_COUNT.store(w, std::sync::atomic::Ordering::Release);
                PostMessageW(frame, 0x007e, 0, 0);
                return 0;
            }
            0x007e | 0x001a if m == 0x007e || w == 0x002f => {
                recover(frame);
                PostMessageW(frame, super::topology::RESCAN, 0, 0);
            }
            RECHECK => recover(frame),
            0x02e0 if l != 0 => {
                // WM_DPICHANGED: copy the suggested RECT synchronously.
                if IsIconic(frame) != 0 || IsZoomed(frame) != 0 {
                    ON_RESTORE.with(|pending| pending.set(true));
                } else {
                    let rect = *(l as *const [i32; 4]);
                    fit(frame, rect);
                }
                PostMessageW(frame, CHANGED, 0, 0);
                return 0;
            }
            0x0024 if l != 0 => {
                let result = DefSubclassProc(frame, m, w, l);
                let limits = &mut *(l as *mut [i32; 10]); // MINMAXINFO.ptMinTrackSize
                let dpi = GetDpiForWindow(frame);
                limits[6] = px(620, dpi);
                limits[7] = px(360, dpi);
                // A high scaling factor must still allow the frame to fit.
                if let Some(area) = work_area(MonitorFromWindow(frame, 2)) {
                    limits[6] = limits[6].min(area.w);
                    limits[7] = limits[7].min(area.h);
                }
                return result;
            }
            5 if w != 1 => {
                arrange(frame, GetDpiForWindow(frame));
                if w == 0 && ON_RESTORE.with(|pending| pending.replace(false)) {
                    PostMessageW(frame, RECHECK, 0, 0);
                }
            }
            0x82 => {
                RemoveWindowSubclass(frame, notify, id);
            }
            _ => {}
        }
        DefSubclassProc(frame, m, w, l)
    }
}
pub struct Display {
    placements: Placements,
    font: H,
    pub dpi: u32,
}
impl Display {
    pub unsafe fn init(frame: H, area: Option<BoxPx>) -> Self {
        let dpi = GetDpiForWindow(frame).max(96);
        let mut r = [0; 4];
        if GetWindowRect(frame, r.as_mut_ptr()) != 0 {
            r[2] = r[0] + px(860, dpi);
            r[3] = r[1] + px(580, dpi);
            if let Some(area) = area {
                place(
                    frame,
                    BoxPx {
                        x: area.x + px(30, dpi),
                        y: area.y + px(30, dpi),
                        w: px(860, dpi),
                        h: px(580, dpi),
                    }
                    .fit(area),
                );
            } else {
                fit(frame, r);
            }
        }
        assert_ne!(SetWindowSubclass(frame, notify, 4, 0), 0);
        Self {
            placements: Placements::default(),
            font: 0,
            dpi,
        }
    }
    pub unsafe fn cycle(&mut self, frame: H, reverse: bool) {
        if IsIconic(frame) != 0 || IsZoomed(frame) != 0 {
            return;
        }
        let mut rect = [0; 4];
        if GetWindowRect(frame, rect.as_mut_ptr()) == 0 {
            return;
        }
        let Some(bounds) = box_px(rect) else {
            return;
        };
        let Some(current) = work_area(MonitorFromRect(rect.as_ptr(), 2)) else {
            return;
        };
        if let Some(target) = self.placements.cycle(bounds, current, areas(), reverse) {
            if target != bounds {
                place(frame, target);
            }
        }
    }
    pub unsafe fn apply(&mut self, frame: H, view: &mut View, requested: Option<u32>) {
        let dpi = requested
            .unwrap_or_else(|| GetDpiForWindow(frame))
            .clamp(96, 768);
        let old = self.font;
        if dpi != self.dpi || old == 0 {
            let next = CreateFontW(
                -px(15, dpi),
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                wide("Segoe UI").as_ptr(),
            );
            if next != 0 {
                self.font = next;
            }
        }
        self.dpi = dpi;
        view.scale_icons(px(32, dpi));
        if self.font != 0 {
            for id in (1..=14).chain(20..=24) {
                let h = GetDlgItem(frame, id);
                if h != 0 && SendMessageW(h, 0x31, 0, 0) != self.font {
                    SendMessageW(h, 0x30, self.font as usize, 1);
                }
            }
        }
        if old != 0 && old != self.font {
            DeleteObject(old);
        }
        arrange(frame, dpi);
    }
}
impl Drop for Display {
    fn drop(&mut self) {
        if self.font != 0 {
            unsafe {
                DeleteObject(self.font);
            }
        }
    }
}

// CI-only synthetic scale input. Inspect the installed image list in-process.
#[cfg(load_probe)]
pub unsafe fn report(frame: H) {
    #[link(name = "comctl32")]
    extern "system" {
        fn ImageList_GetIconSize(list: H, x: *mut i32, y: *mut i32) -> i32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn SetPropW(h: H, key: *const u16, value: H) -> i32;
    }
    let list = SendMessageW(GetDlgItem(frame, 14), 0x1002, 0, 0);
    let (mut x, mut y) = (0, 0);
    if list != 0 && ImageList_GetIconSize(list, &mut x, &mut y) != 0 && x == y {
        SetPropW(frame, wide("Lacksan.Probe.IconSize").as_ptr(), x as H);
    }
}
