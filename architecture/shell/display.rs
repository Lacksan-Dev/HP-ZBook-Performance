// One frame per UI thread. Geometry changes can arrive inside the system's
// modal sizing loop. Font and icon ownership stays in the outer message loop.
use super::{
    geometry::{px, BoxPx, Layout},
    placement::{self, MonitorId, Placements, Screen},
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
    fn EnumDisplayDevicesW(adapter: *const u16, index: u32, device: *mut Device, flags: u32)
        -> i32;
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

// MONITORINFOEXW and DISPLAY_DEVICEW. Query identifiers only for the
// per-monitor supervisor, outside every frame's message pump.
#[repr(C)]
struct MonitorInfo {
    base: [i32; 10],
    adapter: [u16; 32],
}
#[repr(C)]
struct Device {
    size: u32,
    name: [u16; 32],
    description: [u16; 128],
    flags: u32,
    interface: MonitorId,
    registry_key: [u16; 128],
}
const _: () = assert!(std::mem::size_of::<MonitorInfo>() == 104);
const _: () = assert!(std::mem::size_of::<Device>() == 840);

unsafe fn monitor_id(adapter: &[u16; 32]) -> Option<MonitorId> {
    if adapter[0] == 0 || !adapter.contains(&0) {
        return None;
    }
    let mut found = None;
    for index in 0..32 {
        let mut device: Device = std::mem::zeroed();
        device.size = std::mem::size_of::<Device>() as u32;
        // EDD_GET_DEVICE_INTERFACE_NAME. Ignore inactive monitor records.
        if EnumDisplayDevicesW(adapter.as_ptr(), index, &mut device, 1) == 0 {
            return found;
        }
        if device.flags & 1 == 0 {
            continue;
        }
        if found.is_some() {
            return None;
        }
        let end = device.interface.iter().position(|&c| c == 0)?;
        if end == 0 {
            return None;
        }
        device.interface[end..].fill(0);
        found = Some(device.interface);
    }
    None
}

type Output = (BoxPx, [u16; 32]);
extern "system" fn collect(monitor: H, _dc: H, _rect: *const i32, data: H) -> i32 {
    unsafe {
        let mut info = MonitorInfo {
            base: [0; 10],
            adapter: [0; 32],
        };
        info.base[0] = std::mem::size_of::<MonitorInfo>() as i32;
        if GetMonitorInfoW(monitor, std::ptr::addr_of_mut!(info).cast()) == 0 {
            return 0;
        }
        let r = info.base;
        let Some(work) = box_px([r[5], r[6], r[7], r[8]]) else {
            return 0;
        };
        (*(data as *mut Vec<Output>)).push((work, info.adapter));
        1
    }
}

unsafe fn outputs() -> Vec<Output> {
    let mut work = Vec::<Output>::new();
    if EnumDisplayMonitors(0, std::ptr::null(), collect, &mut work as *mut _ as H) == 0 {
        return Vec::new();
    }
    work
}

#[cfg(scope_probe)]
static LAYOUT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(2);
#[cfg(scope_probe)]
static IDENTIFIED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub unsafe fn screens() -> Vec<Screen> {
    let native = placement::normalize(
        outputs()
            .into_iter()
            .map(|(work, adapter)| Screen {
                work,
                id: monitor_id(&adapter),
            })
            .collect(),
    );
    #[cfg(scope_probe)]
    if !native.is_empty() {
        use std::sync::atomic::Ordering;
        IDENTIFIED.store(
            native.iter().filter(|s| s.id.is_some()).count(),
            Ordering::Release,
        );
        let layout = LAYOUT.load(Ordering::Acquire);
        let mut left = Screen {
            work: BoxPx {
                x: 10,
                y: 10,
                w: 700,
                h: 460,
            },
            id: Some([1; 128]),
        };
        let mut right = Screen {
            work: BoxPx {
                x: 350,
                y: 60,
                w: 700,
                h: 460,
            },
            id: Some([2; 128]),
        };
        match layout {
            0 => return Vec::new(),
            1 => return vec![left],
            4 => std::mem::swap(&mut left.id, &mut right.id),
            3 | 5 => {
                if layout == 5 {
                    right.id = Some([3; 128]);
                }
                right.work = BoxPx {
                    x: 425,
                    y: 85,
                    w: 640,
                    h: 400,
                };
            }
            _ => {}
        }
        return placement::normalize(vec![left, right]);
    }
    native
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
pub unsafe fn arrange(frame: H, dpi: u32) {
    let mut r = [0; 4];
    if IsIconic(frame) != 0 || GetClientRect(frame, r.as_mut_ptr()) == 0 || r[2] <= 0 || r[3] <= 0 {
        return;
    }
    let child = |id| GetDlgItem(frame, id);
    let input = IsWindowVisible(child(10)) != 0 || IsWindowVisible(child(12)) != 0;
    let mut layout = Layout::new(r[2], r[3], dpi, input);
    if IsWindowVisible(child(27)) != 0 {
        for (id, b) in [35, 32, 33, 34].into_iter().zip(layout.settings_row(dpi)) {
            place(child(id), b);
        }
        let (title, list, buttons) = layout.split_notifications(dpi);
        place(child(26), title);
        place(child(27), list);
        for (id, b) in [31, 28, 29, 30].into_iter().zip(buttons) {
            place(child(id), b);
        }
    }
    for (id, b) in [6, 7, 4, 1, 2, 3, 5].into_iter().zip(layout.tools) {
        place(child(id), b);
    }
    for (id, b) in [20, 21, 22, 23, 25, 24].into_iter().zip(layout.tasks) {
        place(child(id), b);
    }
    place(child(10), layout.search);
    place(child(11), layout.label);
    place(child(12), layout.address);
    place(child(36), layout.status);
    let strip = child(37);
    if strip != 0 && IsWindowVisible(strip) != 0 {
        place(strip, layout.split_drop_strip(dpi));
    }
    for id in [9, 13, 14, 15] {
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
        // Read fresh colors outside the window procedure. Never follow the
        // optional WM_SETTINGCHANGE pointer or broadcast to other windows.
        if matches!(m, 0x0015 | 0x001a | 0x031a) {
            super::appearance::changed(frame);
        }
        match m {
            0x0133 | 0x0134 | 0x0138 if m != 0x0138 || l == GetDlgItem(frame, 36) => {
                if let Some(brush) = super::appearance::brush(w as H) {
                    return brush;
                }
            }
            #[cfg(scope_probe)]
            0x807e if w <= 2 => {
                super::appearance::simulate(frame, w);
                return 0;
            }
            0x111 if l != 0 && super::keyboard::native::clicked(frame, w, l) => return 0,
            // Forward BN_CLICKED, including Space and accessibility activation.
            0x111
                if l != 0
                    && matches!(w, 25 | 28..=31 | 33..=35)
                    && GetDlgItem(frame, w as i32) == l =>
            {
                PostMessageW(frame, super::notification_ui::COMMAND, w, 0);
                return 0;
            }
            // Only react to display topology and work-area notifications.
            // Never store or dereference WM_SETTINGCHANGE's optional string.
            #[cfg(scope_probe)]
            0x807d if w <= 5 => {
                LAYOUT.store(w, std::sync::atomic::Ordering::Release);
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
        #[cfg(scope_probe)]
        {
            #[link(name = "user32")]
            extern "system" {
                fn SetPropW(h: H, key: *const u16, value: H) -> i32;
            }
            // Expose only the count to the disposable test observer.
            SetPropW(
                frame,
                wide("Lacksan.Test.Identified").as_ptr(),
                IDENTIFIED.load(std::sync::atomic::Ordering::Acquire) as H,
            );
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
        let work = outputs().into_iter().map(|(area, _)| area).collect();
        if let Some(target) = self.placements.cycle(bounds, current, work, reverse) {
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
            for id in (1..=15).chain(20..=37) {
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
