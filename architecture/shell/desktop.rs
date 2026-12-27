#![windows_subsystem = "windows"]
use std::{
    ffi::OsStr,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::null,
};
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
    fn GetMessageW(msg: *mut usize, h: H, a: u32, b: u32) -> i32;
    fn TranslateMessage(msg: *const usize) -> i32;
    fn DispatchMessageW(msg: *const usize) -> H;
    fn IsWindow(h: H) -> i32;
    fn IsWindowVisible(h: H) -> i32;
    fn GetWindowTextW(h: H, s: *mut u16, n: i32) -> i32;
    fn EnumWindows(f: extern "system" fn(H, H) -> i32, l: H) -> i32;
    fn SetForegroundWindow(h: H) -> i32;
    fn ShowWindow(h: H, cmd: i32) -> i32;
    fn IsIconic(h: H) -> i32;
    fn SetWindowTextW(h: H, s: *const u16) -> i32;
    fn UpdateWindow(h: H) -> i32;
    fn SetTimer(h: H, id: usize, ms: u32, f: H) -> usize;
    fn SetFocus(h: H) -> H;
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
        if IsWindowVisible(h) != 0 {
            let mut buf = [0u16; 512];
            let n = GetWindowTextW(h, buf.as_mut_ptr(), 512);
            if n > 0 {
                (*(data as *mut Vec<(String, H)>))
                    .push((String::from_utf16_lossy(&buf[..n as usize]), h));
            }
        }
    }
    1
}
fn main() {
    unsafe {
        let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
        let mut dir = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .unwrap_or_else(|| home.clone());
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
        let frame = create(
            "STATIC",
            "Lacksan Shell",
            0x10ca0000,
            60,
            60,
            860,
            580,
            0,
            0,
        );
        assert_ne!(frame, 0);
        for (i, label) in ["Desktop", "Programs", "Windows", "Up", "Refresh"]
            .iter()
            .enumerate()
        {
            assert_ne!(
                create(
                    "BUTTON",
                    label,
                    0x50010000,
                    12 + 166 * i as i32,
                    10,
                    158,
                    38,
                    frame,
                    i as H + 1
                ),
                0
            );
        }
        let list = create("LISTBOX", "", 0x50a10101, 12, 58, 820, 470, frame, 9);
        assert_ne!(list, 0);
        let mut mode = 1;
        let mut dirty = true;
        let mut paths = vec![];
        let mut windows: Vec<(String, H)> = vec![];
        let mut msg = [0usize; 8];
        SetTimer(frame, 1, 150, 0);
        while IsWindow(frame) != 0 {
            if dirty {
                SendMessageW(list, 0x184, 0, 0);
                paths.clear();
                windows.clear();
                let mut title = String::from("Lacksan | ");
                match mode {
                    2 => {
                        title += "Programs";
                        for key in ["APPDATA", "ProgramData"] {
                            if let Some(d) = std::env::var_os(key) {
                                shortcuts(
                                    &PathBuf::from(d)
                                        .join(r"Microsoft\Windows\Start Menu\Programs"),
                                    &mut paths,
                                    12,
                                )
                            }
                        }
                    }
                    3 => {
                        title += "Windows";
                        EnumWindows(collect, &mut windows as *mut _ as H);
                        windows.retain(|x| x.1 != frame);
                    }
                    _ => {
                        title += &dir.to_string_lossy();
                        match files(&dir) {
                            Ok(v) => paths = v,
                            Err(_) => title += " (unavailable)",
                        }
                    }
                }
                for path in &paths {
                    assert!(
                        SendMessageW(
                            list,
                            0x180,
                            0,
                            wide(path.file_name().unwrap()).as_ptr() as H
                        ) >= 0
                    );
                }
                for (name, _) in &windows {
                    SendMessageW(list, 0x180, 0, wide(name).as_ptr() as H);
                }
                SetFocus(list);
                UpdateWindow(list);
                SetWindowTextW(frame, wide(title).as_ptr());
                dirty = false;
            }
            if GetMessageW(msg.as_mut_ptr(), 0, 0, 0) <= 0 {
                break;
            }
            let h = msg[0] as H;
            let event = msg[1] as u32;
            let enter = event == 0x100 && msg[2] == 13;
            if (event == 0x202 || enter) && h != list {
                #[link(name = "user32")]
                extern "system" {
                    fn GetDlgCtrlID(h: H) -> i32;
                }
                match GetDlgCtrlID(h) {
                    1 => {
                        dir = home.join("Desktop");
                        mode = 1;
                        dirty = true
                    }
                    2 => {
                        mode = 2;
                        dirty = true
                    }
                    3 => {
                        mode = 3;
                        dirty = true
                    }
                    4 => {
                        dir.pop();
                        mode = 1;
                        dirty = true
                    }
                    5 => dirty = true,
                    _ => {}
                }
            }
            TranslateMessage(msg.as_ptr());
            DispatchMessageW(msg.as_ptr());
            if h == list && (event == 0x203 || enter) {
                let i = SendMessageW(list, 0x188, 0, 0) as usize;
                if let Some((_, target)) = windows.get(i) {
                    if IsIconic(*target) != 0 {
                        ShowWindow(*target, 9);
                    }
                    SetForegroundWindow(*target);
                } else if let Some(p) = paths.get(i) {
                    if p.is_dir() {
                        dir = p.clone();
                        mode = 1;
                        dirty = true
                    } else if ShellExecuteW(frame, null(), wide(p).as_ptr(), null(), null(), 1)
                        <= 32
                    {
                        SetWindowTextW(frame, wide("Lacksan | Open failed").as_ptr());
                    }
                }
            }
        }
    }
}
