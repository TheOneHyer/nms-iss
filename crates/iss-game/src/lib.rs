//! Windows-specific game integration for ISS.
//!
//! This crate is a skeleton. Later specs add the hook and memory-access code
//! here; see `.kiro/steering/hooking-rules.md`. Everything that touches Windows
//! APIs or the game process is gated with `#[cfg(windows)]` so the crate still
//! builds (as an empty library) on other hosts.

/// Name of the game executable ISS integrates with.
#[cfg(windows)]
pub const GAME_EXE_NAME: &str = "NMS.exe";

/// Returns `true` when this build includes the Windows game integration.
#[must_use]
pub const fn is_supported_platform() -> bool {
    cfg!(windows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supported_platform_matches_target_os() {
        assert_eq!(is_supported_platform(), cfg!(windows));
    }

    #[cfg(windows)]
    #[test]
    fn game_exe_name_is_nms_exe() {
        assert!(GAME_EXE_NAME.eq_ignore_ascii_case("nms.exe"));
    }
}
