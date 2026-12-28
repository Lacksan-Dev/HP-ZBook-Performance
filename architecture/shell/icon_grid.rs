// Private DPI-sized copies of four stock icons. Never resolve icon locations from a shortcut.
use super::{
    folder_items::{desktop, Desktop, GRID_LIMIT},
    wide, H,
};
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::null_mut,
};

#[repr(C)]
struct FileInfo {
    icon: H,
    index: i32,
    attributes: u32,
    name: [u16; 260],
    kind: [u16; 80],
}
#[link(name = "shell32")]
extern "system" {
    fn SHGetKnownFolderPath(id: *const u32, flags: u32, token: H, path: *mut *mut u16) -> i32;
    fn SHGetFileInfoW(
        name: *const u16,
        attrs: u32,
        info: *mut FileInfo,
        size: u32,
        flags: u32,
    ) -> H;
}
#[link(name = "ole32")]
extern "system" {
    fn CoTaskMemFree(data: *mut u16);
    fn CoInitializeEx(reserved: *mut u8, flags: u32) -> i32;
    fn CoUninitialize();
}
pub fn roots(home: &Path) -> Desktop {
    Desktop {
        personal: known_folder([0xb4bfcc3a, 0x424cdb2c, 0xe97f29b0, 0x41c6879a])
            .unwrap_or_else(|| home.join("Desktop")),
        public: known_folder([0xc4aa340d, 0x4863f20f, 0x7ef8efaf, 0x25bae6f2]),
    }
}
fn known_folder(id: [u32; 4]) -> Option<PathBuf> {
    // KF_FLAG_DONT_VERIFY. Leave creation to Windows.
    unsafe {
        let mut ptr = null_mut();
        let hr = SHGetKnownFolderPath(id.as_ptr(), 0x4000, 0, &mut ptr);
        if ptr.is_null() {
            return None;
        }
        let result = if hr >= 0 {
            let mut n = 0;
            while *ptr.add(n) != 0 {
                n += 1;
            }
            Some(PathBuf::from(OsString::from_wide(
                std::slice::from_raw_parts(ptr, n),
            )))
        } else {
            None
        };
        CoTaskMemFree(ptr);
        result.filter(|p| p.is_absolute())
    }
}
pub fn eligible(path: &Path, count: usize) -> bool {
    count <= GRID_LIMIT && desktop(path).is_some()
}
fn category(path: &Path, folder: bool) -> usize {
    if folder {
        return 0;
    }
    match path.extension() {
        Some(ext) if ext.eq_ignore_ascii_case("lnk") => 1,
        Some(ext) if ext.eq_ignore_ascii_case("exe") => 2,
        _ => 3,
    }
}
#[link(name = "comctl32")]
extern "system" {
    fn ImageList_Create(cx: i32, cy: i32, flags: u32, initial: i32, grow: i32) -> H;
    fn ImageList_ReplaceIcon(list: H, index: i32, icon: H) -> i32;
    fn ImageList_Destroy(list: H) -> i32;
}
#[link(name = "user32")]
extern "system" {
    fn CopyImage(image: H, kind: u32, w: i32, h: i32, flags: u32) -> H;
    fn DestroyIcon(icon: H) -> i32;
}
pub struct Icons {
    pub list: H,
    pub size: i32,
}
impl Icons {
    pub fn load(size: i32) -> Option<Self> {
        unsafe {
            if CoInitializeEx(null_mut(), 2) < 0 {
                return None;
            }
            let icons = Self {
                list: ImageList_Create(size, size, 0x21, 4, 1),
                size,
            };
            if icons.list == 0 {
                return None;
            }
            for (i, name) in ["Folder", "Link.lnk", "App.exe", "Document"]
                .into_iter()
                .enumerate()
            {
                let mut info: FileInfo = std::mem::zeroed();
                // SHGFI_ICON | SHGFI_USEFILEATTRIBUTES. Use only generic names.
                if SHGetFileInfoW(
                    wide(name).as_ptr(),
                    if i == 0 { 16 } else { 128 },
                    &mut info,
                    std::mem::size_of::<FileInfo>() as u32,
                    0x110,
                ) == 0
                    || info.icon == 0
                {
                    return None;
                }
                let scaled = CopyImage(info.icon, 1, size, size, 0);
                DestroyIcon(info.icon);
                if scaled == 0 {
                    return None;
                }
                let index = ImageList_ReplaceIcon(icons.list, -1, scaled);
                DestroyIcon(scaled);
                if index != i as i32 {
                    return None;
                }
            }
            Some(icons)
        }
    }
    pub fn index(&self, path: &Path, folder: bool) -> i32 {
        category(path, folder) as i32
    }
}
impl Drop for Icons {
    fn drop(&mut self) {
        unsafe {
            if self.list != 0 {
                ImageList_Destroy(self.list);
            }
            CoUninitialize();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folder_takes_priority_and_shortcut_case_is_ignored() {
        let p = Path::new("Tokyo.LNK");
        assert_eq!(category(p, true), 0);
        assert_eq!(category(p, false), 1);
        assert_eq!(category(Path::new("tool.Exe"), false), 2);
        assert_eq!(category(Path::new("tool.exe.txt"), false), 3);
    }
}
