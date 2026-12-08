//! User-invoked screenshot file selection.
//!
//! The picker opens only from an explicit user action. There is no directory
//! watcher, recent-file scan, or background file access. The returned path is
//! an input only; the original file is opened read-only by the screenshot
//! importer and is never modified.

use std::path::PathBuf;

/// User-invoked image file picker.
pub trait FilePicker {
    /// Shows the picker and returns the selected file, or `None` on cancel.
    fn pick_image_file(&self) -> Option<PathBuf>;
}

/// `rfd` implementation. Call only from an explicit user action.
#[derive(Debug, Clone, Default)]
pub struct RfdFilePicker {
    /// Optional directory shown when the picker opens.
    pub start_directory: Option<PathBuf>,
    /// Optional dialog title.
    pub title: Option<String>,
}

impl RfdFilePicker {
    /// Creates a picker with an optional starting directory.
    #[must_use]
    pub fn new(start_directory: Option<PathBuf>) -> Self {
        Self {
            start_directory,
            title: None,
        }
    }

    /// Sets the dialog title.
    #[must_use]
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }
}

impl FilePicker for RfdFilePicker {
    fn pick_image_file(&self) -> Option<PathBuf> {
        let mut dialog = rfd::FileDialog::new()
            .add_filter("PNG or JPEG image", &["png", "jpg", "jpeg"])
            .add_filter("All files", &["*"]);
        if let Some(directory) = self.start_directory.as_deref() {
            dialog = dialog.set_directory(directory);
        }
        if let Some(title) = self.title.as_deref() {
            dialog = dialog.set_title(title);
        }
        dialog.pick_file()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::path::Path;

    struct FakePicker {
        selection: Option<PathBuf>,
        requests: Cell<u32>,
    }

    impl FilePicker for FakePicker {
        fn pick_image_file(&self) -> Option<PathBuf> {
            self.requests.set(self.requests.get() + 1);
            self.selection.clone()
        }
    }

    #[test]
    fn picker_is_opened_only_when_requested() {
        let picker = FakePicker {
            selection: Some(PathBuf::from("evidence.png")),
            requests: Cell::new(0),
        };
        assert_eq!(picker.requests.get(), 0, "no background picker");
        assert_eq!(
            picker.pick_image_file().as_deref(),
            Some(Path::new("evidence.png"))
        );
        assert_eq!(picker.requests.get(), 1);
    }

    #[test]
    fn cancel_returns_no_source() {
        let picker = FakePicker {
            selection: None,
            requests: Cell::new(0),
        };
        assert_eq!(picker.pick_image_file(), None);
        assert_eq!(picker.requests.get(), 1);
    }
}
