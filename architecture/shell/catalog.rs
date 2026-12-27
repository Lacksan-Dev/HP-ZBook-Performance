use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
};
// Called synchronously with pinned UTF-16 input/output buffers.
#[no_mangle]
pub unsafe extern "system" fn catalog(
    path: *const u16,
    n: usize,
    out: *mut u16,
    cap: usize,
) -> i32 {
    let root = PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(path, n)));
    let Ok(entries) = root.read_dir() else {
        return -1;
    };
    let mut pos = 0;
    for item in entries {
        let Ok(file) = item else { return -2 };
        for ch in file.file_name().encode_wide().chain([10]) {
            if pos >= cap {
                return -3;
            }
            out.add(pos).write(ch);
            pos += 1;
        }
    }
    pos as i32
}
