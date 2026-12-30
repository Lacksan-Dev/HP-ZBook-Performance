// Rename accepts one component. It never passes edit text to navigation.
fn valid(name: &str) -> bool {
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name.encode_utf16().count() > 255
        || name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*'])
        || name.chars().any(char::is_control)
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "NUL" | "AUX" | "CONIN$" | "CONOUT$"
    ) {
        return false;
    }
    !matches!(
        stem.strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT")),
        Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
    )
}

fn highlight(name: &str, directory: bool) -> usize {
    let stem = if directory {
        name
    } else {
        name.rsplit_once('.')
            .filter(|(base, _)| !base.is_empty())
            .map_or(name, |(base, _)| base)
    };
    stem.encode_utf16().count()
}

#[cfg(windows)]
pub mod native {
    use super::*;
    use crate::{
        address, transfer::native::Shelf, wide, SendMessageW, SetFocus, SetWindowTextW, H,
    };
    use std::{
        fs::{File, OpenOptions},
        io,
        mem::size_of,
        os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
        path::{Path, PathBuf},
    };
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFinalPathNameByHandleW(file: H, buf: *mut u16, len: u32, flags: u32) -> u32;
        fn SetFileInformationByHandle(file: H, class: u32, info: *const u8, size: u32) -> i32;
    }

    // FILE_RENAME_INFO with a variable-length UTF-16 tail.
    #[repr(C)]
    struct Info {
        replace: u32,
        root: H,
        bytes: u32,
        name: [u16; 1],
    }

    struct Draft {
        file: File,
        original: PathBuf,
        resolved: PathBuf,
        directory: bool,
    }

    impl Draft {
        fn open(shelf: &Shelf, path: &Path) -> Option<Self> {
            let (resolved, directory) = shelf.source(path)?;
            path.file_name()?.to_str()?;
            // DELETE | FILE_READ_ATTRIBUTES, shared read/write/delete. Open the
            // reparse point itself and allow a directory handle.
            let file = OpenOptions::new()
                .access_mode(0x10080)
                .share_mode(7)
                .custom_flags(0x02200000)
                .open(&resolved)
                .ok()?;
            let draft = Self {
                file,
                original: path.to_owned(),
                resolved,
                directory,
            };
            draft.matches().then_some(draft)
        }
        fn matches(&self) -> bool {
            let expected = wide(&self.resolved);
            let mut buf = vec![0u16; expected.len()];
            let n = unsafe {
                GetFinalPathNameByHandleW(
                    self.file.as_raw_handle() as H,
                    buf.as_mut_ptr(),
                    buf.len() as u32,
                    0,
                )
            };
            n as usize + 1 == expected.len() && buf == expected
        }
        fn apply(&self, shelf: &mut Shelf, name: &str) -> Result<PathBuf, &'static str> {
            if !valid(name) {
                return Err("Invalid name");
            }
            if !self.matches()
                || !shelf
                    .source(&self.original)
                    .is_some_and(|(p, d)| p == self.resolved && d == self.directory)
            {
                return Err("Source changed");
            }
            let next = self.original.with_file_name(name);
            if next == self.original {
                return Ok(next);
            }
            let target = self.resolved.with_file_name(name);
            if target.symlink_metadata().is_ok() {
                return Err("Name exists");
            }
            let units = wide(&target);
            let bytes = (units.len() - 1) * 2;
            // Aligned, zeroed allocation leaves ReplaceIfExists false and
            // RootDirectory null. Include room for the UTF-16 terminator.
            let size = size_of::<Info>() + units.len() * 2;
            let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
            let info = storage.as_mut_ptr().cast::<Info>();
            let ok = unsafe {
                (*info).bytes = bytes as u32;
                std::ptr::copy_nonoverlapping(
                    units.as_ptr(),
                    std::ptr::addr_of_mut!((*info).name).cast::<u16>(),
                    units.len(),
                );
                SetFileInformationByHandle(
                    self.file.as_raw_handle() as H,
                    3,
                    info.cast(),
                    size as u32,
                )
            };
            if ok == 0 {
                return Err(
                    if io::Error::last_os_error().kind() == io::ErrorKind::AlreadyExists {
                        "Name exists"
                    } else {
                        "Rename failed"
                    },
                );
            }
            shelf.renamed(&self.resolved, &target);
            Ok(next)
        }
    }

    #[derive(Default)]
    pub struct Editor {
        draft: Option<Draft>,
        pub notice: Option<&'static str>,
    }

    impl Editor {
        pub fn active(&self) -> bool {
            self.draft.is_some()
        }
        pub unsafe fn begin(&mut self, shelf: &Shelf, path: Option<&PathBuf>, label: H, field: H) {
            let Some(path) = path else {
                self.notice = Some("Select one item");
                return;
            };
            let Some(draft) = Draft::open(shelf, path) else {
                self.notice = Some("Rename unavailable");
                return;
            };
            let name = path.file_name().unwrap().to_str().unwrap();
            SetWindowTextW(label, wide("&Rename").as_ptr());
            SetWindowTextW(field, wide(name).as_ptr());
            SetFocus(field);
            SendMessageW(field, 0xb1, 0, highlight(name, draft.directory) as H);
            self.draft = Some(draft);
            self.notice = Some("Enter to rename");
        }
        pub fn commit(&mut self, shelf: &mut Shelf, field: H) -> Option<(PathBuf, PathBuf)> {
            let draft = self.draft.as_ref()?;
            match draft.apply(shelf, &address::read(field)) {
                Ok(next) => Some((draft.original.clone(), next)),
                Err(message) => {
                    self.notice = Some(message);
                    address::select(field);
                    None
                }
            }
        }
        pub unsafe fn close(&mut self, label: H, field: H, folder: &Path) {
            if self.draft.take().is_some() {
                SetWindowTextW(label, wide("&Address").as_ptr());
                address::set(field, folder);
            }
            self.notice = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_component_only() {
        for bad in [
            "",
            ".",
            "..",
            "x.",
            "a ",
            "a/b",
            "a\\b",
            "x:y",
            "D:\\path",
            "a\0b",
            "*",
            "a?",
            "a\nb",
            "Nul.txt",
            "CoN .log",
            "lpt².txt",
            "COM9",
            "conout$",
        ] {
            assert!(!valid(bad), "{bad:?}");
        }
        for good in ["東京 1.txt", ".env", "a.b.c", "COM10", "auxiliary"] {
            assert!(valid(good));
        }
        assert!(valid(&"a".repeat(255)));
        assert!(!valid(&"🌲".repeat(128)));
    }
    #[test]
    fn stem_selection_uses_utf16_units_and_preserves_folder_dots() {
        assert_eq!(highlight("🌲.tar.gz", false), 6);
        assert_eq!(highlight(".env", false), 4);
        assert_eq!(highlight("v1.2", true), 4);
    }
}
