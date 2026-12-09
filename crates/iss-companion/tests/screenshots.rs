//! Integration tests for the real `run_store` screenshot importer.
//!
//! Every fixture is a fresh `tempfile::TempDir`. The tests generate PNG and
//! JPEG bytes with the `image` crate, set known source creation/write times,
//! and assert that the original file and its timestamps survive import
//! unchanged. Clipboard access is a counting fake, and destination failures
//! are injected through the real `RunStoreIo` abstraction. No test reads or
//! writes the game, saves, backup folders, or `probes/.venv`.
//!
//! Covers Requirements 11.1, 11.2, 11.5, 11.7, 11.9, 15.5, and 17.7.

use std::cell::Cell;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use iss_companion::safety::{SafetyRoots, SessionPaths};
use iss_companion::{
    ClipboardImageError, ClipboardImages, FsRunStoreIo, MAX_SCREENSHOT_BYTES,
    MAX_SCREENSHOT_DIMENSION, RgbaImage, RunStore, RunStoreIo, RunTimestamp, SCREENSHOT_DIRECTORY,
    ScreenshotAssociation, ScreenshotImportError, ScreenshotImportOutcome, ScreenshotPlan,
    ScreenshotSource, TempFileWriter,
};
use iss_logic::companion_checklist::DefinitionId;
use iss_logic::companion_run::{
    ObservationRecordRef, ObservationReference, RunRecord, ScreenshotFormat,
};
use serde_json::json;

const SESSION_ID: &str = "20261206T150000Z-3fa2";
const RUN_ID: &str = "20261206T151000.123Z-1234-0";
const CREATED_AT: &str = "2026-12-06T15:10:00.123Z";
const CORRECTED_AT: &str = "2026-12-06T15:30:00.000Z";
const FIXED_CLOCK_MS: u64 = 1_704_067_200_123;
const FIXED_CLOCK_TEXT: &str = "2024-01-01T00:00:00.123Z";
const SOURCE_CREATED_MS: u64 = 1_699_999_900_456;
const SOURCE_MODIFIED_MS: u64 = 1_700_000_000_123;
const SOURCE_MODIFIED_RFC3339: &str = "2023-11-14T22:13:20.123Z";
const STEP_ID: &str = "stable-world";

struct Fixture {
    temp: tempfile::TempDir,
    session: PathBuf,
    paths: SessionPaths,
    session_inputs: Vec<(PathBuf, Vec<u8>)>,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("temp output root");
        let output = temp.path().join("output");
        let session = output.join(SESSION_ID);
        fs::create_dir_all(&session).expect("session directory");
        let metadata = session.join("session.json");
        let log = session.join("session.jsonl");
        fs::write(
            &metadata,
            br#"{"schema":1,"session_id":"20261206T150000Z-3fa2","probes":["inventory_layout"]}"#,
        )
        .expect("metadata fixture");
        fs::write(&log, b"{\"seq\":0,\"probe\":\"session\"}\n").expect("log fixture");
        let session_inputs = vec![
            (
                metadata.clone(),
                fs::read(&metadata).expect("metadata bytes"),
            ),
            (log.clone(), fs::read(&log).expect("log bytes")),
        ];
        let paths = SessionPaths::new(&output, SESSION_ID, &SafetyRoots::from_roots(&[], None))
            .expect("valid session paths");
        Self {
            temp,
            session,
            paths,
            session_inputs,
        }
    }

    fn temp_path(&self) -> &Path {
        self.temp.path()
    }

    fn store(&self) -> RunStore {
        self.store_with_io(FsRunStoreIo::default())
    }

    fn store_with_io(&self, io_layer: impl RunStoreIo + 'static) -> RunStore {
        RunStore::with_sources(
            self.paths.clone(),
            RUN_ID,
            || RunTimestamp::from_unix_ms(FIXED_CLOCK_MS),
            io_layer,
        )
        .expect("run store")
    }

    fn screenshots_dir(&self) -> PathBuf {
        self.session
            .join("companion")
            .join(RUN_ID)
            .join(SCREENSHOT_DIRECTORY)
    }

    fn canonical_screenshots_dir(&self) -> PathBuf {
        fs::canonicalize(self.screenshots_dir()).expect("screenshots directory")
    }

    fn screenshot_files(&self) -> Vec<PathBuf> {
        let directory = self.screenshots_dir();
        let Ok(entries) = fs::read_dir(directory) else {
            return Vec::new();
        };
        let mut files: Vec<PathBuf> = entries
            .map(|entry| entry.expect("screenshot entry").path())
            .collect();
        files.sort();
        files
    }

    fn assert_session_inputs_unchanged(&self) {
        for (path, expected) in &self.session_inputs {
            assert_eq!(
                &fs::read(path).expect("session input readable"),
                expected,
                "{} must stay unchanged",
                path.display()
            );
        }
    }
}

struct SourceFixture {
    path: PathBuf,
    bytes: Vec<u8>,
    created: SystemTime,
    modified: SystemTime,
}

impl SourceFixture {
    fn assert_unchanged(&self) {
        assert_eq!(
            fs::read(&self.path).expect("source still readable"),
            self.bytes,
            "source content must stay unchanged"
        );
        let metadata = fs::metadata(&self.path).expect("source metadata");
        assert_eq!(
            metadata.modified().expect("source write time"),
            self.modified,
            "source write time must stay unchanged"
        );
        #[cfg(windows)]
        assert_eq!(
            metadata.created().expect("source creation time"),
            self.created,
            "source creation time must stay unchanged"
        );
    }
}

fn write_source(directory: &Path, name: &str, bytes: Vec<u8>) -> SourceFixture {
    fs::create_dir_all(directory).expect("source directory");
    let path = directory.join(name);
    fs::write(&path, &bytes).expect("source bytes");
    let created = SystemTime::UNIX_EPOCH + Duration::from_millis(SOURCE_CREATED_MS);
    let modified = SystemTime::UNIX_EPOCH + Duration::from_millis(SOURCE_MODIFIED_MS);
    set_known_times(&path, created, modified);
    SourceFixture {
        path,
        bytes,
        created,
        modified,
    }
}

fn set_known_times(path: &Path, created: SystemTime, modified: SystemTime) {
    let times = fs::FileTimes::new()
        .set_accessed(modified)
        .set_modified(modified);
    #[cfg(windows)]
    let times = {
        use std::os::windows::fs::FileTimesExt;
        times.set_created(created)
    };
    #[cfg(not(windows))]
    let _ = created;
    let file = OpenOptions::new()
        .write(true)
        .open(path)
        .expect("open source to set timestamps");
    file.set_times(times).expect("set source timestamps");
}

fn png_bytes(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
    use image::ImageEncoder as _;

    let image = image::ImageBuffer::from_pixel(width, height, image::Rgba(color));
    let mut bytes = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut bytes);
    encoder
        .write_image(
            image.as_raw(),
            width,
            height,
            image::ExtendedColorType::Rgba8,
        )
        .expect("encode PNG");
    bytes
}

fn jpeg_bytes(width: u32, height: u32, color: [u8; 3]) -> Vec<u8> {
    use image::ImageEncoder as _;

    let image = image::ImageBuffer::from_pixel(width, height, image::Rgb(color));
    let mut bytes = Vec::new();
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 90);
    encoder
        .write_image(
            image.as_raw(),
            width,
            height,
            image::ExtendedColorType::Rgb8,
        )
        .expect("encode JPEG");
    bytes
}

fn reference(seq: u64, id: u64) -> ObservationReference {
    ObservationReference::new(
        SESSION_ID,
        "inventory_snapshot",
        "inventory_layout",
        "observation",
    )
    .with_record(
        ObservationRecordRef::new(
            seq,
            usize::try_from(seq.saturating_add(1)).expect("line"),
            "2026-12-06T15:02:03.456Z",
        )
        .with_id(json!(id)),
    )
}

fn association() -> ScreenshotAssociation {
    ScreenshotAssociation::new(STEP_ID, reference(42, 3))
        .expect("valid association")
        .with_prompt("stable-world-grid")
        .with_caption("Stable-world exosuit grid")
}

fn definition() -> DefinitionId {
    DefinitionId {
        name: "inventory_layout".to_owned(),
        version: 1,
        schema: 1,
        sha256: "a".repeat(64),
    }
}

fn record() -> RunRecord {
    RunRecord::new(
        RUN_ID,
        SESSION_ID,
        definition(),
        "inventory_layout",
        "0.1.0",
        CREATED_AT,
    )
}

fn expected_name(source_file_name: &str, counter: u64, format: ScreenshotFormat) -> String {
    ScreenshotPlan::new(
        RUN_ID,
        counter,
        FIXED_CLOCK_MS,
        FIXED_CLOCK_TEXT,
        ScreenshotSource::file(source_file_name, None).expect("source"),
        association(),
        format,
    )
    .expect("plan")
    .name()
    .file_name()
}

fn expect_saved(outcome: ScreenshotImportOutcome) -> iss_companion::SavedScreenshot {
    match outcome {
        ScreenshotImportOutcome::Saved(saved) => *saved,
        ScreenshotImportOutcome::Failed(failed) => {
            panic!("screenshot import failed: {}", failed.error)
        }
    }
}

fn expect_failed(outcome: ScreenshotImportOutcome) -> iss_companion::FailedScreenshot {
    match outcome {
        ScreenshotImportOutcome::Failed(failed) => *failed,
        ScreenshotImportOutcome::Saved(saved) => {
            panic!(
                "screenshot import unexpectedly succeeded: {}",
                saved.destination.display()
            )
        }
    }
}

struct FakeClipboard {
    result: Result<RgbaImage, ClipboardImageError>,
    reads: Cell<usize>,
}

impl FakeClipboard {
    fn with_image(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        Self {
            result: Ok(RgbaImage::new(width, height, rgba).expect("valid RGBA")),
            reads: Cell::new(0),
        }
    }

    fn without_image() -> Self {
        Self {
            result: Err(ClipboardImageError::NoImage),
            reads: Cell::new(0),
        }
    }
}

impl ClipboardImages for FakeClipboard {
    fn paste_image(&self) -> Result<RgbaImage, ClipboardImageError> {
        self.reads.set(self.reads.get().saturating_add(1));
        self.result.clone()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScreenshotFault {
    Create,
    Write,
    Sync,
}

struct ScreenshotFaultIo {
    inner: FsRunStoreIo,
    fault: ScreenshotFault,
}

impl ScreenshotFaultIo {
    fn new(fault: ScreenshotFault) -> Self {
        Self {
            inner: FsRunStoreIo::default(),
            fault,
        }
    }
}

fn is_screenshot_destination(path: &Path) -> bool {
    path.parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        == Some(SCREENSHOT_DIRECTORY)
}

impl RunStoreIo for ScreenshotFaultIo {
    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        self.inner.create_dir_all(path)
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.inner.read(path)
    }

    fn create_exclusive(&self, path: &Path) -> io::Result<Box<dyn TempFileWriter>> {
        if is_screenshot_destination(path) && self.fault == ScreenshotFault::Create {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "injected screenshot create failure",
            ));
        }
        let inner = self.inner.create_exclusive(path)?;
        if is_screenshot_destination(path)
            && matches!(self.fault, ScreenshotFault::Write | ScreenshotFault::Sync)
        {
            return Ok(Box::new(ScreenshotFaultWriter {
                inner,
                fault: self.fault,
            }));
        }
        Ok(inner)
    }

    fn replace(&self, source: &Path, destination: &Path) -> io::Result<()> {
        self.inner.replace(source, destination)
    }
}

struct ScreenshotFaultWriter {
    inner: Box<dyn TempFileWriter>,
    fault: ScreenshotFault,
}

impl Write for ScreenshotFaultWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if self.fault == ScreenshotFault::Write {
            let prefix = buffer.len().min(7);
            self.inner.write_all(&buffer[..prefix])?;
            return Err(io::Error::other("injected screenshot write failure"));
        }
        self.inner.write(buffer)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl TempFileWriter for ScreenshotFaultWriter {
    fn sync_all(&mut self) -> io::Result<()> {
        self.inner.sync_all()?;
        if self.fault == ScreenshotFault::Sync {
            return Err(io::Error::other("injected screenshot sync failure"));
        }
        Ok(())
    }
}

#[test]
fn png_import_copies_bytes_and_preserves_source_timestamps() {
    let fixture = Fixture::new();
    let source = write_source(
        &fixture.temp_path().join("sources"),
        "Grid (1).PNG",
        png_bytes(3, 2, [12, 34, 56, 255]),
    );
    let store = fixture.store();

    let saved = expect_saved(store.import_file("shot-png", association(), &source.path));

    assert_eq!(saved.preview.format, ScreenshotFormat::Png);
    assert_eq!((saved.preview.width, saved.preview.height), (3, 2));
    assert_eq!(
        saved.preview.byte_length,
        u64::try_from(source.bytes.len()).expect("source length")
    );
    assert_eq!(saved.name.extension(), "png");
    assert_eq!(saved.name.safe_stem(), "grid-1");
    assert_eq!(
        saved.name.file_name(),
        expected_name("Grid (1).PNG", 0, ScreenshotFormat::Png)
    );
    assert_eq!(saved.name.counter(), 0);
    assert_eq!(
        saved.destination,
        fixture
            .canonical_screenshots_dir()
            .join(saved.name.file_name())
    );
    assert_eq!(
        fs::read(&saved.destination).expect("saved PNG"),
        source.bytes,
        "the file image is copied byte-for-byte"
    );
    assert_eq!(saved.evidence.id, "shot-png");
    assert_eq!(saved.evidence.relative_path, saved.name.relative_path());
    assert_eq!(saved.evidence.source, "Grid (1).PNG");
    assert_eq!(
        saved.evidence.source_modified_at.as_deref(),
        Some(SOURCE_MODIFIED_RFC3339)
    );
    assert_eq!(saved.evidence.imported_at, FIXED_CLOCK_TEXT);
    assert_eq!(saved.evidence.format, ScreenshotFormat::Png);
    assert_eq!(saved.evidence.reference, Some(reference(42, 3)));
    assert_eq!(
        saved.evidence.prompt_id.as_deref(),
        Some("stable-world-grid")
    );
    assert_eq!(
        saved.evidence.caption.as_deref(),
        Some("Stable-world exosuit grid")
    );

    let mut record = record();
    assert!(saved.add_to(&mut record));
    assert!(
        !saved.add_to(&mut record),
        "retry must not duplicate evidence"
    );
    assert!(store.save(&record).is_saved());
    let resumed = store.resume().expect("resume").record;
    assert_eq!(resumed.steps[0].screenshots.len(), 1);
    assert_eq!(resumed.steps[0].screenshots[0].id, "shot-png");

    source.assert_unchanged();
    fixture.assert_session_inputs_unchanged();
}

#[test]
fn jpeg_import_copies_bytes_and_uses_jpg_extension() {
    let fixture = Fixture::new();
    let source = write_source(
        &fixture.temp_path().join("sources"),
        "photo.jpeg",
        jpeg_bytes(4, 3, [200, 100, 50]),
    );
    let store = fixture.store();

    let saved = expect_saved(store.import_file("shot-jpeg", association(), &source.path));

    assert_eq!(saved.preview.format, ScreenshotFormat::Jpeg);
    assert_eq!((saved.preview.width, saved.preview.height), (4, 3));
    assert_eq!(saved.name.extension(), "jpg");
    assert_eq!(
        saved.name.file_name(),
        expected_name("photo.jpeg", 0, ScreenshotFormat::Jpeg)
    );
    assert_eq!(
        fs::read(&saved.destination).expect("saved JPEG"),
        source.bytes,
        "the file image is copied byte-for-byte"
    );
    let decoded = image::load_from_memory_with_format(
        &fs::read(&saved.destination).expect("saved JPEG"),
        image::ImageFormat::Jpeg,
    )
    .expect("decode saved JPEG");
    assert_eq!((decoded.width(), decoded.height()), (4, 3));
    assert_eq!(saved.evidence.format, ScreenshotFormat::Jpeg);
    assert_eq!(
        saved.evidence.source_modified_at.as_deref(),
        Some(SOURCE_MODIFIED_RFC3339)
    );

    source.assert_unchanged();
    fixture.assert_session_inputs_unchanged();
}

#[test]
fn clipboard_rgba_is_read_only_on_explicit_paste_and_encoded_as_png() {
    let fixture = Fixture::new();
    let source = write_source(
        &fixture.temp_path().join("sources"),
        "picked.png",
        png_bytes(2, 2, [1, 2, 3, 255]),
    );
    let pixels = vec![
        255, 0, 0, 255, // red
        0, 255, 0, 255, // green
        0, 0, 255, 255, // blue
        255, 255, 255, 255, // white
    ];
    let clipboard = FakeClipboard::with_image(2, 2, pixels.clone());
    let store = fixture.store();

    // Store creation, loading, and a file import never touch the clipboard.
    assert!(store.load().is_ok());
    let file_import = expect_saved(store.import_file("shot-file", association(), &source.path));
    assert_eq!(file_import.preview.format, ScreenshotFormat::Png);
    assert_eq!(
        clipboard.reads.get(),
        0,
        "the clipboard is not read before an explicit paste"
    );

    let pasted = expect_saved(store.import_clipboard("shot-clipboard", association(), &clipboard));
    assert_eq!(clipboard.reads.get(), 1, "paste reads the clipboard once");
    assert_eq!(pasted.preview.format, ScreenshotFormat::Png);
    assert_eq!((pasted.preview.width, pasted.preview.height), (2, 2));
    assert_eq!(pasted.evidence.source, "clipboard");
    assert_eq!(pasted.evidence.source_modified_at, None);
    assert_eq!(pasted.evidence.format, ScreenshotFormat::Png);
    assert_eq!(pasted.name.safe_stem(), "clipboard");
    assert_eq!(pasted.name.extension(), "png");
    assert_eq!(
        pasted.name.file_name(),
        expected_name("clipboard", 1, ScreenshotFormat::Png)
    );

    let encoded = fs::read(&pasted.destination).expect("saved clipboard PNG");
    assert!(encoded.starts_with(b"\x89PNG\r\n\x1a\n"));
    let decoded = image::load_from_memory_with_format(&encoded, image::ImageFormat::Png)
        .expect("decode clipboard PNG")
        .to_rgba8();
    assert_eq!(decoded.as_raw(), &pixels);
    assert_eq!(pasted.evidence.byte_length, encoded.len() as u64);

    // A missing clipboard image is a failure, not evidence, and still performs
    // exactly one explicit clipboard read.
    let missing = FakeClipboard::without_image();
    let failed = expect_failed(store.import_clipboard("shot-missing", association(), &missing));
    assert_eq!(missing.reads.get(), 1);
    assert_eq!(failed.error.code(), "clipboard");
    assert_eq!(failed.failure.id, "shot-missing");
    assert!(failed.failure.reason.contains("clipboard"));
    assert_eq!(fixture.screenshot_files().len(), 2);
    source.assert_unchanged();
    fixture.assert_session_inputs_unchanged();
}

#[test]
#[allow(clippy::too_many_lines)]
fn unsupported_garbage_and_oversized_images_are_rejected_without_evidence() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let sources = fixture.temp_path().join("sources");

    let gif = write_source(
        &sources,
        "unsupported.gif",
        b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff\x21\xf9\x04\x01\x00\x00\x00\x00\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x44\x01\x00\x3b".to_vec(),
    );
    let outcome = store.import_file("unsupported", association(), &gif.path);
    let failed = expect_failed(outcome);
    assert!(matches!(
        &failed.error,
        ScreenshotImportError::UnsupportedFormat { detected } if detected == "Gif"
    ));
    gif.assert_unchanged();

    let garbage = write_source(
        &sources,
        "garbage.png",
        b"this is not an image; the .png extension is not trusted".to_vec(),
    );
    let failed = expect_failed(store.import_file("garbage", association(), &garbage.path));
    assert!(matches!(
        &failed.error,
        ScreenshotImportError::UnsupportedFormat { detected } if detected == "unknown"
    ));
    garbage.assert_unchanged();

    let truncated = write_source(
        &sources,
        "truncated.png",
        b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR".to_vec(),
    );
    let failed = expect_failed(store.import_file("truncated", association(), &truncated.path));
    assert!(matches!(
        &failed.error,
        ScreenshotImportError::Decode { format, .. } if format == "png"
    ));
    truncated.assert_unchanged();

    // A sparse file exercises the byte-length guard without allocating 25 MiB.
    let oversized = sources.join("oversized.png");
    let prefix = png_bytes(1, 1, [9, 8, 7, 255]);
    fs::write(&oversized, &prefix).expect("oversized prefix");
    let file = OpenOptions::new()
        .write(true)
        .open(&oversized)
        .expect("open oversized source");
    file.set_len(MAX_SCREENSHOT_BYTES.saturating_add(1))
        .expect("sparse oversized source");
    drop(file);
    let created = SystemTime::UNIX_EPOCH + Duration::from_millis(SOURCE_CREATED_MS);
    let modified = SystemTime::UNIX_EPOCH + Duration::from_millis(SOURCE_MODIFIED_MS);
    set_known_times(&oversized, created, modified);
    let failed = expect_failed(store.import_file("oversized-bytes", association(), &oversized));
    assert!(matches!(
        &failed.error,
        ScreenshotImportError::ByteLengthExceeded { actual, max }
            if *actual == MAX_SCREENSHOT_BYTES + 1 && *max == MAX_SCREENSHOT_BYTES
    ));
    let oversized_metadata = fs::metadata(&oversized).expect("oversized metadata");
    assert_eq!(
        oversized_metadata.len(),
        MAX_SCREENSHOT_BYTES + 1,
        "the oversized source is not truncated"
    );
    assert_eq!(
        oversized_metadata.modified().expect("oversized write time"),
        modified
    );
    #[cfg(windows)]
    assert_eq!(
        oversized_metadata
            .created()
            .expect("oversized creation time"),
        created
    );

    let wide = write_source(
        &sources,
        "too-wide.png",
        png_bytes(MAX_SCREENSHOT_DIMENSION + 1, 1, [1, 2, 3, 255]),
    );
    let failed =
        expect_failed(store.import_file("oversized-dimensions", association(), &wide.path));
    assert!(matches!(
        &failed.error,
        ScreenshotImportError::DimensionsTooLarge { max, .. } if *max == MAX_SCREENSHOT_DIMENSION
    ));
    wide.assert_unchanged();

    // Clipboard dimensions use the same limit before encoding.
    let clipboard = FakeClipboard::with_image(
        MAX_SCREENSHOT_DIMENSION + 1,
        1,
        vec![0; usize::try_from((MAX_SCREENSHOT_DIMENSION + 1) * 4).expect("RGBA length")],
    );
    let failed =
        expect_failed(store.import_clipboard("oversized-clipboard", association(), &clipboard));
    assert!(matches!(
        &failed.error,
        ScreenshotImportError::DimensionsTooLarge { .. }
    ));
    assert_eq!(clipboard.reads.get(), 1);

    // Every rejection leaves a failure record, never an Evidence_Item or file.
    let mut record = record();
    assert!(failed.add_to(&mut record));
    let step = record.step_mut(STEP_ID).expect("step");
    assert_eq!(step.screenshots.len(), 0);
    assert_eq!(step.screenshot_failures.len(), 1);
    assert!(
        fixture.screenshot_files().is_empty(),
        "rejected images must not create destination files"
    );
    fixture.assert_session_inputs_unchanged();
}

#[test]
fn destination_failures_leave_no_evidence_and_retry_uses_a_new_name() {
    for fault in [
        ScreenshotFault::Create,
        ScreenshotFault::Write,
        ScreenshotFault::Sync,
    ] {
        let fixture = Fixture::new();
        let source = write_source(
            &fixture.temp_path().join("sources"),
            "destination.png",
            png_bytes(2, 1, [11, 22, 33, 255]),
        );
        let store = fixture.store_with_io(ScreenshotFaultIo::new(fault));

        let failed = expect_failed(store.import_file("shot-1", association(), &source.path));
        assert_eq!(failed.error.code(), "io", "{fault:?}");
        let failed_path = PathBuf::from(
            failed
                .error
                .path()
                .expect("destination failure names the path"),
        );
        assert!(failed_path.starts_with(fixture.canonical_screenshots_dir()));
        assert_eq!(
            failed_path
                .file_name()
                .expect("file name")
                .to_string_lossy(),
            expected_name("destination.png", 0, ScreenshotFormat::Png),
            "{fault:?}: the first attempted name"
        );
        assert_eq!(
            failed_path.exists(),
            fault != ScreenshotFault::Create,
            "{fault:?}: a create failure leaves no file; write/sync failures leave the partial destination"
        );
        assert!(failed.failure.reason.contains("injected"));
        assert_eq!(failed.source_path.as_deref(), Some(source.path.as_path()));
        source.assert_unchanged();

        let mut record = record();
        assert!(failed.add_to(&mut record));
        let step = record.step_mut(STEP_ID).expect("step");
        assert_eq!(step.screenshots.len(), 0, "{fault:?}");
        assert_eq!(step.screenshot_failures.len(), 1, "{fault:?}");

        // Retry on the same store: the failed attempt consumed counter 0, so
        // the retry must use a fresh counter rather than overwrite anything.
        let retry_store = store.with_io(FsRunStoreIo::default());
        let saved = expect_saved(retry_store.import_file("shot-1", association(), &source.path));
        assert_eq!(saved.name.counter(), 1, "{fault:?}");
        assert_eq!(
            saved.name.file_name(),
            expected_name("destination.png", 1, ScreenshotFormat::Png),
            "{fault:?}"
        );
        assert_ne!(saved.destination, failed_path, "{fault:?}");
        assert_eq!(
            fs::read(&saved.destination).expect("retry destination"),
            source.bytes,
            "{fault:?}"
        );
        assert!(saved.add_to(&mut record));
        assert_eq!(record.steps[0].screenshots.len(), 1, "{fault:?}");
        source.assert_unchanged();
        fixture.assert_session_inputs_unchanged();
    }
}

#[test]
fn same_clock_collision_uses_create_new_counter_without_overwrite() {
    let fixture = Fixture::new();
    let first_source = write_source(
        &fixture.temp_path().join("first"),
        "shared.png",
        png_bytes(2, 2, [10, 20, 30, 255]),
    );
    let second_source = write_source(
        &fixture.temp_path().join("second"),
        "shared.png",
        png_bytes(2, 2, [200, 210, 220, 255]),
    );

    // Both stores use the same run id, fixed clock, and source file name, so
    // both first plan counter 0. The second create_new must collide and retry.
    let first = expect_saved(fixture.store().import_file(
        "shot-first",
        association(),
        &first_source.path,
    ));
    assert_eq!(first.name.counter(), 0);
    assert_eq!(
        first.name.file_name(),
        expected_name("shared.png", 0, ScreenshotFormat::Png)
    );

    let second = expect_saved(fixture.store().import_file(
        "shot-second",
        association(),
        &second_source.path,
    ));
    assert_eq!(second.name.counter(), 1);
    assert_eq!(
        second.name.file_name(),
        expected_name("shared.png", 1, ScreenshotFormat::Png)
    );
    assert_ne!(first.destination, second.destination);
    assert_eq!(
        fs::read(&first.destination).expect("first destination"),
        first_source.bytes,
        "the collision retry must not overwrite the first image"
    );
    assert_eq!(
        fs::read(&second.destination).expect("second destination"),
        second_source.bytes
    );
    assert_eq!(fixture.screenshot_files().len(), 2);
    first_source.assert_unchanged();
    second_source.assert_unchanged();
    fixture.assert_session_inputs_unchanged();
}

#[test]
fn association_correction_retains_history_and_image() {
    let fixture = Fixture::new();
    let source = write_source(
        &fixture.temp_path().join("sources"),
        "grid.png",
        png_bytes(3, 3, [4, 5, 6, 255]),
    );
    let store = fixture.store();
    let saved = expect_saved(store.import_file("shot-1", association(), &source.path));
    let destination = saved.destination.clone();
    let relative_path = saved.evidence.relative_path.clone();
    let mut record = record();
    assert!(saved.add_to(&mut record));
    assert!(store.save(&record).is_saved());

    let destination_created =
        SystemTime::UNIX_EPOCH + Duration::from_millis(SOURCE_CREATED_MS + 10);
    let destination_modified =
        SystemTime::UNIX_EPOCH + Duration::from_millis(SOURCE_MODIFIED_MS + 10);
    set_known_times(&destination, destination_created, destination_modified);
    let image_bytes = fs::read(&destination).expect("destination image");

    let corrected_reference = reference(43, 4);
    let step = record.step_mut(STEP_ID).expect("step");
    let screenshot = step
        .screenshots
        .iter_mut()
        .find(|screenshot| screenshot.id == "shot-1")
        .expect("screenshot evidence");
    screenshot.revise_association(
        CORRECTED_AT,
        Some(corrected_reference.clone()),
        Some("wrong snapshot".to_owned()),
    );

    assert_eq!(screenshot.reference, Some(corrected_reference.clone()));
    assert_eq!(screenshot.relative_path, relative_path);
    assert_eq!(screenshot.revisions.len(), 1);
    let revision = &screenshot.revisions[0];
    assert_eq!(revision.at, CORRECTED_AT);
    assert_eq!(
        revision.previous,
        serde_json::to_value(reference(42, 3)).expect("previous reference")
    );
    assert_eq!(
        revision.new,
        serde_json::to_value(&corrected_reference).expect("new reference")
    );
    assert_eq!(revision.reason.as_deref(), Some("wrong snapshot"));

    assert!(store.save(&record).is_saved());
    let resumed = store.resume().expect("resume").record;
    let step = resumed
        .steps
        .iter()
        .find(|step| step.step_id == STEP_ID)
        .expect("resumed step");
    assert_eq!(step.screenshots.len(), 1);
    let screenshot = &step.screenshots[0];
    assert_eq!(screenshot.reference, Some(corrected_reference));
    assert_eq!(screenshot.relative_path, relative_path);
    assert_eq!(screenshot.revisions.len(), 1);
    assert_eq!(
        screenshot.revisions[0].previous,
        serde_json::to_value(reference(42, 3)).expect("previous reference")
    );

    // Correcting the association never deletes or rewrites the image.
    assert_eq!(
        fs::read(&destination).expect("destination image"),
        image_bytes
    );
    let metadata = fs::metadata(&destination).expect("destination metadata");
    assert_eq!(
        metadata.modified().expect("destination write time"),
        destination_modified
    );
    #[cfg(windows)]
    assert_eq!(
        metadata.created().expect("destination creation time"),
        destination_created
    );
    assert_eq!(fixture.screenshot_files().len(), 1);
    source.assert_unchanged();
    fixture.assert_session_inputs_unchanged();
}
