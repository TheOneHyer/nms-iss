//! ISS loader DLL skeleton.
//!
//! Built as `iss_dll.dll` (cdylib) plus an rlib for tests. This crate has no
//! `DllMain` or hook behaviour yet; later specs add it behind `#[cfg(windows)]`.

/// File name of the DLL this crate produces on Windows.
pub const DLL_FILE_NAME: &str = "iss_dll.dll";

#[cfg(test)]
mod tests {
    use super::DLL_FILE_NAME;

    #[test]
    fn dll_file_name_is_not_winhttp() {
        assert!(!DLL_FILE_NAME.eq_ignore_ascii_case("winhttp.dll"));
        assert_eq!(DLL_FILE_NAME, "iss_dll.dll");
    }
}
