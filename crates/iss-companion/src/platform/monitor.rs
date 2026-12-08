//! Monitor work-area geometry for second-monitor placement.
//!
//! The trait exposes only the monitor rectangles and device names needed to
//! decide whether a saved window rectangle is still usable. It does not move,
//! resize, activate, or capture a window, and it does not inspect another
//! process.

/// One monitor's work area in virtual-screen coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorWorkArea {
    /// Windows monitor device name, for example `\\.\DISPLAY1`.
    pub device_name: String,
    /// Work area `[x, y, width, height]`, excluding taskbars and docked bars.
    pub work_area: [i32; 4],
    /// True for the primary monitor.
    pub primary: bool,
}

impl MonitorWorkArea {
    /// Creates a work-area value.
    #[must_use]
    pub const fn new(device_name: String, work_area: [i32; 4], primary: bool) -> Self {
        Self {
            device_name,
            work_area,
            primary,
        }
    }

    /// True when the work area has positive width and height.
    #[must_use]
    pub fn is_usable(&self) -> bool {
        self.work_area[2] > 0 && self.work_area[3] > 0
    }

    /// True when `rect` is fully inside this work area.
    #[must_use]
    pub fn contains_rect(&self, rect: [i32; 4]) -> bool {
        if !self.is_usable() || rect[2] <= 0 || rect[3] <= 0 {
            return false;
        }
        let [x, y, width, height] = self.work_area;
        let [rect_x, rect_y, rect_width, rect_height] = rect;
        i64::from(rect_x) >= i64::from(x)
            && i64::from(rect_y) >= i64::from(y)
            && right_edge(rect_x, rect_width) <= right_edge(x, width)
            && bottom_edge(rect_y, rect_height) <= bottom_edge(y, height)
    }
}

impl iss_logic::companion_view::MonitorInfo for MonitorWorkArea {
    fn device_name(&self) -> &str {
        &self.device_name
    }

    fn work_area(&self) -> [i32; 4] {
        self.work_area
    }

    fn is_primary(&self) -> bool {
        self.primary
    }
}

fn right_edge(x: i32, width: i32) -> i64 {
    i64::from(x) + i64::from(width)
}

fn bottom_edge(y: i32, height: i32) -> i64 {
    i64::from(y) + i64::from(height)
}

/// Read-only monitor geometry source.
pub trait MonitorGeometry {
    /// Returns all available monitor work areas.
    fn work_areas(&self) -> Vec<MonitorWorkArea>;

    /// Returns the primary monitor's work area, when one is reported.
    fn primary_work_area(&self) -> Option<MonitorWorkArea> {
        self.work_areas()
            .into_iter()
            .find(|monitor| monitor.primary)
    }
}

/// Windows monitor geometry backed by `EnumDisplayMonitors` and
/// `GetMonitorInfoW`.
#[cfg(windows)]
#[derive(Debug, Clone, Copy, Default)]
pub struct WindowsMonitorGeometry;

#[cfg(windows)]
impl MonitorGeometry for WindowsMonitorGeometry {
    fn work_areas(&self) -> Vec<MonitorWorkArea> {
        use std::ptr;

        use windows_sys::Win32::Foundation::LPARAM;
        use windows_sys::Win32::Graphics::Gdi::EnumDisplayMonitors;

        let mut monitors: Vec<MonitorWorkArea> = Vec::new();
        let address = ptr::from_mut(&mut monitors).expose_provenance();
        let Ok(data) = LPARAM::try_from(address) else {
            return Vec::new();
        };
        // SAFETY: `data` is the exposed address of `monitors`, which stays
        // alive and unmoved until the synchronous enumeration returns. The
        // callback only reconstructs that pointer for the duration of the
        // call and never retains it.
        let enumerated =
            unsafe { EnumDisplayMonitors(ptr::null_mut(), ptr::null(), Some(enum_monitor), data) };
        if enumerated == 0 {
            return Vec::new();
        }
        monitors
    }
}

#[cfg(windows)]
const MONITORINFOF_PRIMARY: u32 = 1;

#[cfg(windows)]
extern "system" fn enum_monitor(
    monitor: windows_sys::Win32::Graphics::Gdi::HMONITOR,
    _device_context: windows_sys::Win32::Graphics::Gdi::HDC,
    _clip: *mut windows_sys::Win32::Foundation::RECT,
    data: windows_sys::Win32::Foundation::LPARAM,
) -> windows_sys::core::BOOL {
    use std::mem::size_of;
    use std::ptr;

    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFOEXW};

    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = u32::try_from(size_of::<MONITORINFOEXW>()).unwrap_or(u32::MAX);
    // SAFETY: `monitor` is supplied by the synchronous enumeration and `info`
    // is a writable value with the required cbSize. GetMonitorInfoW writes
    // only the documented structure and does not retain the pointer.
    let ok = unsafe { GetMonitorInfoW(monitor, &raw mut info.monitorInfo) };
    if ok != 0 {
        let Ok(address) = usize::try_from(data) else {
            return 1;
        };
        if address == 0 {
            return 1;
        }
        // SAFETY: the caller passes the exposed address of its live
        // `Vec<MonitorWorkArea>` in `data`; enumeration is synchronous.
        let monitors =
            unsafe { &mut *ptr::with_exposed_provenance_mut::<Vec<MonitorWorkArea>>(address) };
        let work = info.monitorInfo.rcWork;
        let name_end = info
            .szDevice
            .iter()
            .position(|character| *character == 0)
            .unwrap_or(info.szDevice.len());
        monitors.push(MonitorWorkArea::new(
            String::from_utf16_lossy(&info.szDevice[..name_end]),
            [
                work.left,
                work.top,
                work.right.saturating_sub(work.left),
                work.bottom.saturating_sub(work.top),
            ],
            info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        ));
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor() -> MonitorWorkArea {
        MonitorWorkArea::new("\\\\.\\DISPLAY1".to_owned(), [0, 0, 1920, 1040], true)
    }

    #[test]
    fn work_area_requires_positive_size() {
        assert!(monitor().is_usable());
        assert!(!MonitorWorkArea::new(String::new(), [0, 0, 0, 1040], false).is_usable());
        assert!(!MonitorWorkArea::new(String::new(), [0, 0, 1920, -1], false).is_usable());
    }

    #[test]
    fn contains_rect_checks_all_four_edges() {
        let monitor = monitor();
        assert!(monitor.contains_rect([100, 80, 1280, 900]));
        assert!(monitor.contains_rect([0, 0, 1920, 1040]));
        assert!(!monitor.contains_rect([-1, 0, 1280, 900]));
        assert!(!monitor.contains_rect([0, -1, 1280, 900]));
        assert!(!monitor.contains_rect([700, 0, 1280, 900]));
        assert!(!monitor.contains_rect([0, 200, 1280, 900]));
        assert!(!monitor.contains_rect([0, 0, 0, 900]));
    }

    #[test]
    fn primary_work_area_is_selected_by_the_default_helper() {
        struct FakeGeometry {
            monitors: Vec<MonitorWorkArea>,
        }
        impl MonitorGeometry for FakeGeometry {
            fn work_areas(&self) -> Vec<MonitorWorkArea> {
                self.monitors.clone()
            }
        }

        let geometry = FakeGeometry {
            monitors: vec![
                MonitorWorkArea::new("secondary".to_owned(), [1920, 0, 1920, 1040], false),
                monitor(),
            ],
        };
        assert_eq!(geometry.primary_work_area(), Some(monitor()));

        let no_primary = FakeGeometry {
            monitors: vec![MonitorWorkArea::new(
                "secondary".to_owned(),
                [1920, 0, 1920, 1040],
                false,
            )],
        };
        assert_eq!(no_primary.primary_work_area(), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_monitor_geometry_returns_usable_work_areas() {
        let monitors = WindowsMonitorGeometry.work_areas();
        for monitor in &monitors {
            assert!(monitor.is_usable());
            assert_ne!(monitor.device_name, "");
        }
    }
}
