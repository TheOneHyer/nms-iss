//! Test-only reparse-point fixture helper.
//!
//! The capability scan permits child-process creation only in the reviewed
//! `Process_Runner` module, so the old `cmd /C mklink /J` fixture is gone. This
//! helper first tries an ordinary directory symlink and, when the developer
//! machine does not grant that privilege, creates a real directory junction
//! with the Windows reparse-point API. It writes only under the caller's
//! temporary directory.

#[cfg(windows)]
mod windows {
    use std::ffi::c_void;
    use std::fs;
    use std::path::Path;

    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, OPEN_EXISTING,
    };

    const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00a4;
    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xa000_0003;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn DeviceIoControl(
            device: *mut c_void,
            io_control_code: u32,
            in_buffer: *const c_void,
            in_buffer_size: u32,
            out_buffer: *mut c_void,
            out_buffer_size: u32,
            bytes_returned: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn create_junction(link: &Path, target: &Path) -> bool {
        let Ok(target) = target.canonicalize() else {
            return false;
        };
        let target_text = target.to_string_lossy().replace('/', "\\");
        let target_text = target_text
            .strip_prefix("\\\\?\\")
            .unwrap_or(&target_text)
            .to_owned();
        let substitute = format!("\\??\\{target_text}");
        let substitute_units: Vec<u16> = substitute.encode_utf16().collect();
        let print_units: Vec<u16> = target_text.encode_utf16().collect();
        let substitute_bytes = substitute_units.len() * 2;
        let print_bytes = print_units.len() * 2;
        let path_buffer_bytes = substitute_bytes + 2 + print_bytes + 2;
        let reparse_data_bytes = 8 + path_buffer_bytes;
        let total_bytes = 8 + reparse_data_bytes;
        let Ok(substitute_len) = u16::try_from(substitute_bytes) else {
            return false;
        };
        let Ok(print_len) = u16::try_from(print_bytes) else {
            return false;
        };
        let Ok(print_offset) = u16::try_from(substitute_bytes + 2) else {
            return false;
        };
        let Ok(reparse_data_len) = u16::try_from(reparse_data_bytes) else {
            return false;
        };

        if fs::create_dir(link).is_err() {
            return false;
        }
        let link_wide = wide(&link.to_string_lossy());
        // SAFETY: the path is NUL-terminated and the remaining pointers are
        // null or valid for the duration of the call.
        let handle = unsafe {
            CreateFileW(
                link_wide.as_ptr(),
                GENERIC_WRITE,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            let _ = fs::remove_dir(link);
            return false;
        }

        let mut buffer = vec![0_u8; total_bytes];
        buffer[0..4].copy_from_slice(&IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
        buffer[4..6].copy_from_slice(&reparse_data_len.to_le_bytes());
        buffer[10..12].copy_from_slice(&substitute_len.to_le_bytes());
        buffer[12..14].copy_from_slice(&print_offset.to_le_bytes());
        buffer[14..16].copy_from_slice(&print_len.to_le_bytes());
        for (index, unit) in substitute_units.iter().enumerate() {
            let at = 16 + index * 2;
            buffer[at..at + 2].copy_from_slice(&unit.to_le_bytes());
        }
        let print_start = 16 + substitute_bytes + 2;
        for (index, unit) in print_units.iter().enumerate() {
            let at = print_start + index * 2;
            buffer[at..at + 2].copy_from_slice(&unit.to_le_bytes());
        }

        let mut bytes_returned = 0_u32;
        // SAFETY: the handle is open and the buffer is sized and initialized.
        let ok = unsafe {
            DeviceIoControl(
                handle,
                FSCTL_SET_REPARSE_POINT,
                buffer.as_ptr().cast(),
                u32::try_from(total_bytes).unwrap_or(u32::MAX),
                std::ptr::null_mut(),
                0,
                &raw mut bytes_returned,
                std::ptr::null_mut(),
            )
        };
        // SAFETY: the handle was returned by CreateFileW and is closed once.
        unsafe { CloseHandle(handle) };
        if ok == 0 {
            let _ = fs::remove_dir(link);
            return false;
        }
        true
    }

    #[must_use]
    pub fn create_directory_link(link: &Path, target: &Path) -> bool {
        if std::os::windows::fs::symlink_dir(target, link).is_ok() {
            return true;
        }
        create_junction(link, target)
    }
}

#[cfg(unix)]
fn create_directory_link(link: &Path, target: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(windows)]
pub use windows::create_directory_link;

#[cfg(not(any(windows, unix)))]
pub fn create_directory_link(_link: &std::path::Path, _target: &std::path::Path) -> bool {
    false
}
