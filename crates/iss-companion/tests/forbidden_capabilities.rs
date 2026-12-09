//! Forbidden-capability source scan for the Companion and Probe Workbench.
//!
//! The scan is static: it recursively reads the `iss-companion` crate's Rust
//! sources and Cargo manifests and rejects process, input, memory, capture,
//! overlay, global-hotkey, Python, and probe-runner capabilities that would
//! cross the external read-only boundary. It needs no game, Probe venv, window,
//! or screen capture.
//!
//! Every `.rs` and `.toml` file under the crate is scanned, including this
//! test. The one reviewed process-creation exemption is
//! `src/platform/process_runner.rs`, and even there launch targets must remain
//! `Allowlisted_Commands`. Test sources have no process-launch exemption.
//! Forbidden spellings are assembled with `concat!` so this file cannot match
//! its own rules. A legitimate design change that needs another capability
//! must update the spec first.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// The one module allowed to contain process-launch constructs.
const PROCESS_RUNNER_PATH: &str = "src/platform/process_runner.rs";

/// How many lines after a process-launch expression are checked for a
/// forbidden launch target. Covers a normal chained builder call.
const LAUNCH_WINDOW_LINES: usize = 12;

/// Constructs that start a process or expose a child-process API. These are
/// permitted only in [`PROCESS_RUNNER_PATH`].
fn process_launch_tokens() -> Vec<String> {
    [
        concat!("Command", "::new"),
        concat!("std", "::process", "::Command"),
        concat!("std", "::process", "::Stdio"),
        concat!("std", "::process", "::Child"),
        concat!("Create", "Process"),
        concat!("Shell", "Execute"),
        concat!("Win", "Exec"),
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

/// The literal executable names allowed as a launch target. The check child
/// targets `dev.ps1` through the fixed verified PowerShell launcher; the
/// `Game_Launch` targets `pymhf.exe`; `Folder_Open` targets `explorer.exe`.
fn allowlisted_launch_targets() -> Vec<String> {
    [
        concat!("dev", ".ps1"),
        concat!("py", "mhf.exe"),
        concat!("explorer", ".exe"),
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

/// Reviewed indirect target expressions used by `process_runner.rs`.
///
/// `verified.path()` is the PE-verified PowerShell path, `EXPLORER_EXE` is the
/// `iss-logic` Explorer constant, and `application.as_ptr()` is the checked
/// runner-produced pyMHF path. A new indirect expression must be reviewed here.
fn allowlisted_launch_target_expressions() -> Vec<String> {
    [
        "verified.path()".to_owned(),
        "EXPLORER_EXE".to_owned(),
        "application.as_ptr()".to_owned(),
    ]
    .to_vec()
}

#[derive(Debug)]
struct SourceFile {
    relative: String,
    text: String,
}

#[derive(Debug)]
struct Violation {
    path: String,
    line: usize,
    rule: String,
    detail: String,
}

impl std::fmt::Display for Violation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{}:{}: {}: {}",
            self.path, self.line, self.rule, self.detail
        )
    }
}

fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Recursively reads every file under the crate. Non-UTF-8 files fail closed:
/// the Companion crate is source and manifests, not a place for binary or
/// loader artifacts.
fn collect_source_files() -> Vec<SourceFile> {
    let root = crate_root();
    let mut files = Vec::new();
    collect_into(&root, &root, &mut files);
    files.sort_by(|left, right| left.relative.cmp(&right.relative));
    files
}

fn collect_into(root: &Path, directory: &Path, files: &mut Vec<SourceFile>) {
    let entries = fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("read {}: {error}", directory.display()));
    for entry in entries {
        let entry =
            entry.unwrap_or_else(|error| panic!("read entry in {}: {error}", directory.display()));
        let path = entry.path();
        let relative = path
            .strip_prefix(root)
            .unwrap_or_else(|error| panic!("relativize {}: {error}", path.display()))
            .to_string_lossy()
            .replace('\\', "/");
        let file_type = entry
            .file_type()
            .unwrap_or_else(|error| panic!("inspect type of {}: {error}", path.display()));
        assert!(
            !file_type.is_symlink(),
            "{relative} is a symbolic link; the source scan does not follow links"
        );
        if file_type.is_dir() {
            collect_into(root, &path, files);
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        let text = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{relative} is not readable UTF-8 source: {error}"));
        files.push(SourceFile { relative, text });
    }
}

/// Only Rust sources and manifests carry the capability rules. Other text
/// files may document the boundary, but binary artifacts are rejected
/// separately.
fn scanned_sources(files: &[SourceFile]) -> Vec<&SourceFile> {
    files
        .iter()
        .filter(|file| {
            let path = Path::new(&file.relative);
            matches!(
                path.extension().and_then(|extension| extension.to_str()),
                Some("rs" | "toml")
            )
        })
        .collect()
}

fn forbidden_api_tokens() -> Vec<String> {
    [
        concat!("Register", "HotKey"),
        concat!("Unregister", "HotKey"),
        concat!("Set", "Windows", "HookEx"),
        concat!("Send", "Input"),
        concat!("keybd", "_event"),
        concat!("mouse", "_event"),
        concat!("Open", "Process"),
        concat!("Read", "Process", "Memory"),
        concat!("Write", "Process", "Memory"),
        concat!("Create", "Remote", "Thread"),
        concat!("Virtual", "AllocEx"),
        concat!("Virtual", "ProtectEx"),
        concat!("Virtual", "QueryEx"),
        concat!("Nt", "Read", "Virtual", "Memory"),
        concat!("Nt", "Write", "Virtual", "Memory"),
        concat!("Enum", "Processes"),
        concat!("Create", "Toolhelp32", "Snapshot"),
        concat!("Process32", "First"),
        concat!("Process32", "Next"),
        concat!("Load", "Library"),
        concat!("Get", "Proc", "Address"),
        concat!("Free", "Library"),
        concat!("Bit", "Blt"),
        concat!("Stretch", "Blt"),
        concat!("Print", "Window"),
        concat!("Get", "Window", "DC"),
        concat!("Create", "Compatible", "DC"),
        concat!("Create", "Compatible", "Bitmap"),
        concat!("Get", "DIBits"),
        concat!("Graphics", "Capture", "Item"),
        concat!("Graphics", "Capture", "Session"),
        concat!("Direct3D11", "Capture", "Frame", "Pool"),
        concat!("Create", "For", "Monitor"),
        concat!("Create", "For", "Window"),
        concat!("Acquire", "Next", "Frame"),
        concat!("Duplicate", "Output"),
        concat!("IDXGI", "Output", "Duplication"),
        concat!("IGraphics", "Capture", "Item", "Interop"),
        concat!("Windows", ".", "Graphics", ".", "Capture"),
        concat!("Windows", "::", "Graphics", "::", "Capture"),
        concat!("register", "_hotkey"),
        concat!("unregister", "_hotkey"),
        concat!("set", "_windows", "_hook", "_ex"),
        concat!("send", "_input"),
        concat!("open", "_process"),
        concat!("read", "_process", "_memory"),
        concat!("write", "_process", "_memory"),
        concat!("create", "_remote", "_thread"),
        concat!("bit", "_blt"),
        concat!("print", "_window"),
        concat!("load", "_library"),
        concat!("get", "_proc", "_address"),
        concat!("screen", "_capture"),
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

fn forbidden_import_tokens() -> Vec<String> {
    [
        concat!("global", "_hotkey"),
        concat!("global", "_shortcut"),
        concat!("win", "hotkeys"),
        concat!("hud", "hook"),
        concat!("game", "_overlay"),
        concat!("egui", "_overlay"),
        concat!("use ", "screenshots"),
        concat!("extern crate ", "screenshots"),
        concat!("scrap", "::"),
        concat!("xcap", "::"),
        concat!("captrs", "::"),
        concat!("windows", "_capture"),
        concat!("read", "_process", "_memory::"),
        concat!("process", "_memory::"),
        concat!("proc", "_mem::"),
        concat!("libloading", "::"),
        concat!("dll", "_syringe::"),
        concat!("use ", "syringe"),
        concat!("extern crate ", "syringe"),
        concat!("dll", "_injection::"),
        concat!("in", "ject::"),
        concat!("win", "proc::"),
        concat!("sys", "info::"),
        concat!("nt", "api::"),
        concat!("mem", "lib::"),
        concat!("mem", "edit::"),
        concat!("game", "_memory::"),
        concat!("over", "lay::"),
        concat!("nm", "spy::"),
        concat!("py", "mhf::"),
        concat!("py", "o3::"),
        concat!("Python", "::with_gil"),
        concat!("Py", "Module"),
        concat!("use ", "nmspy"),
        concat!("use ", "pymhf"),
        concat!("use ", "pyo3"),
        concat!("extern crate ", "nmspy"),
        concat!("extern crate ", "pymhf"),
        concat!("extern crate ", "pyo3"),
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

/// Process-launch constructs are allowed only in the reviewed `Process_Runner`.
/// Every other source, including test fixtures, must stay process-free.
fn process_launch_violations(files: &[&SourceFile]) -> Vec<Violation> {
    let tokens = process_launch_tokens();
    let mut violations = Vec::new();
    for file in files {
        if file.relative == PROCESS_RUNNER_PATH {
            continue;
        }
        for (index, line) in file.text.lines().enumerate() {
            for token in &tokens {
                if line.contains(token.as_str()) {
                    violations.push(Violation {
                        path: file.relative.clone(),
                        line: index + 1,
                        rule: "process launch outside the Process_Runner".to_owned(),
                        detail: token.clone(),
                    });
                }
            }
        }
    }
    violations
}

fn forbidden_launch_targets() -> Vec<String> {
    [
        concat!("NMS", ".exe"),
        concat!("No Man's ", "Sky"),
        concat!("steam", "://"),
        concat!("steam://", "rungameid/275850"),
        concat!("iss", "_dll.dll"),
        concat!("iss", "_dll"),
        concat!("iss", "-dll"),
        concat!("iss", "-game"),
        concat!("probe", "-run"),
        concat!("probe", "_run"),
        concat!("Probe", "_Runner"),
        concat!("nm", "spy"),
        concat!("py", "thon"),
        concat!("py", ".exe"),
        concat!("pw", "sh"),
        concat!("power", "shell"),
        concat!("cmd", ".exe"),
        concat!("rundll", "32"),
        concat!("wscript", ".exe"),
        concat!("cscript", ".exe"),
        concat!("mshta", ".exe"),
        concat!("regsvr", "32"),
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

fn forbidden_dependency_names() -> Vec<String> {
    [
        // Python/probe runtime integration.
        concat!("nm", "spy"),
        concat!("nms", "-py"),
        concat!("nms", "_py"),
        concat!("nms", ".py"),
        concat!("py", "mhf"),
        concat!("py", "o3"),
        concat!("py", "thon"),
        concat!("python3", "-dll-a"),
        concat!("cp", "ython"),
        concat!("rust", "python"),
        // Other-process memory, enumeration, and injection.
        concat!("read", "-process-memory"),
        concat!("read", "_process_memory"),
        concat!("process", "-memory"),
        concat!("process", "_memory"),
        concat!("proc", "-mem"),
        concat!("proc", "_mem"),
        concat!("mem", "lib"),
        concat!("mem", "edit"),
        concat!("game", "-memory"),
        concat!("game", "_memory"),
        concat!("win", "proc"),
        concat!("sys", "info"),
        concat!("nt", "api"),
        concat!("dll", "-syringe"),
        concat!("dll", "_syringe"),
        concat!("sy", "ringe"),
        concat!("in", "ject"),
        concat!("dll", "-injection"),
        concat!("dll", "_injection"),
        concat!("lib", "loading"),
        // Overlay and global-hotkey integrations.
        concat!("hud", "hook"),
        concat!("over", "lay"),
        concat!("game", "-overlay"),
        concat!("game", "_overlay"),
        concat!("egui", "-overlay"),
        concat!("egui", "_overlay"),
        concat!("win", "-overlay"),
        concat!("global", "-hotkey"),
        concat!("global", "_hotkey"),
        concat!("global", "-shortcut"),
        concat!("global", "_shortcut"),
        concat!("global", "shortcut"),
        concat!("win", "hotkeys"),
        concat!("hot", "key"),
        concat!("hot", "keys"),
        concat!("windows", "-hotkeys"),
        concat!("tauri", "-plugin-global-shortcut"),
        // Screen/desktop capture.
        concat!("screen", "shots"),
        concat!("screen", "shot"),
        concat!("screen", "-capture"),
        concat!("screen", "_capture"),
        concat!("screen", "capture"),
        concat!("scr", "ap"),
        concat!("x", "cap"),
        concat!("cap", "trs"),
        concat!("win", "-screenshot"),
        concat!("windows", "-capture"),
        concat!("windows", "_capture"),
        concat!("windows", "-capture-rs"),
        concat!("dx", "gi"),
        concat!("desktop", "-duplication"),
        concat!("wg", "c"),
        // ISS game/loader/probe-runner coupling and process launchers.
        concat!("iss", "-game"),
        concat!("iss", "_game"),
        concat!("iss", "-dll"),
        concat!("iss", "_dll"),
        concat!("nm", "s"),
        concat!("nms", "-rs"),
        concat!("nms", "_rs"),
        concat!("probe", "-runner"),
        concat!("probe", "_runner"),
        concat!("probe", "-run"),
        concat!("du", "ct"),
        concat!("sub", "process"),
        concat!("cmd", "_lib"),
        concat!("cmd", "-lib"),
        concat!("x", "shell"),
        concat!("run", "_script"),
        concat!("run", "-script"),
        concat!("power", "shell"),
        concat!("pw", "sh"),
        concat!("process", "_control"),
        concat!("process", "-control"),
        concat!("command", "_group"),
        concat!("command", "-group"),
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

fn forbidden_dependency_markers() -> Vec<String> {
    [
        concat!("nm", "spy"),
        concat!("py", "mhf"),
        concat!("py", "o3"),
        concat!("py", "thon"),
        concat!("hot", "key"),
        concat!("screen", "-capture"),
        concat!("screen", "_capture"),
        concat!("screen", "capture"),
        concat!("windows", "-capture"),
        concat!("windows", "_capture"),
        concat!("desktop", "-duplication"),
        concat!("desktop", "_duplication"),
        concat!("read", "-process-memory"),
        concat!("read", "_process_memory"),
        concat!("process", "-memory"),
        concat!("process", "_memory"),
        concat!("proc", "-mem"),
        concat!("proc", "_mem"),
        concat!("game", "-memory"),
        concat!("game", "_memory"),
        concat!("hud", "hook"),
        concat!("over", "lay"),
        concat!("dll", "-inject"),
        concat!("dll", "_inject"),
        concat!("lib", "loading"),
        concat!("probe", "-runner"),
        concat!("probe", "_runner"),
        concat!("iss", "-dll"),
        concat!("iss", "_dll"),
        concat!("iss", "-game"),
        concat!("iss", "_game"),
        concat!("nms", "-rs"),
        concat!("nms", "_rs"),
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

fn allowed_windows_sys_features() -> Vec<String> {
    [
        "Win32_Foundation",
        "Win32_Graphics_Gdi",
        "Win32_Storage_FileSystem",
        "Win32_Security",
        "Win32_System_Com",
        "Win32_System_Console",
        "Win32_System_JobObjects",
        "Win32_System_Threading",
        "Win32_System_Registry",
        "Win32_UI_Shell",
        "Win32_UI_WindowsAndMessaging",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

fn forbidden_windows_sys_features() -> Vec<String> {
    [
        concat!("Win32_UI_Input_", "KeyboardAndMouse"),
        concat!("Win32_System_Diagnostics_", "Debug"),
        concat!("Win32_System_Diagnostics_", "ToolHelp"),
        concat!("Win32_System_", "LibraryLoader"),
        concat!("Win32_System_", "Memory"),
        concat!("Win32_Graphics_", "Dxgi"),
        concat!("Win32_Graphics_", "Direct3D11"),
        concat!("Win32_Graphics_", "Dwm"),
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

fn token_violations(files: &[&SourceFile], tokens: &[String], rule: &str) -> Vec<Violation> {
    let mut violations = Vec::new();
    for file in files {
        for (index, line) in file.text.lines().enumerate() {
            for token in tokens {
                if line.contains(token.as_str()) {
                    violations.push(Violation {
                        path: file.relative.clone(),
                        line: index + 1,
                        rule: rule.to_owned(),
                        detail: token.clone(),
                    });
                }
            }
        }
    }
    violations
}

fn launch_target_markers() -> Vec<(String, usize)> {
    [
        (concat!("Command", "::new(").to_owned(), 0),
        (concat!("Create", "ProcessA(").to_owned(), 0),
        (concat!("Create", "ProcessW(").to_owned(), 0),
        (concat!("Shell", "ExecuteA(").to_owned(), 2),
        (concat!("Shell", "ExecuteW(").to_owned(), 2),
        (concat!("Win", "Exec(").to_owned(), 0),
    ]
    .to_vec()
}

/// Splits every call to `marker` in `text` into top-level argument expressions.
/// `marker` includes the opening parenthesis.
fn call_arguments(text: &str, marker: &str) -> Vec<Vec<String>> {
    let mut calls = Vec::new();
    let mut search_from = 0;
    while let Some(found) = text[search_from..].find(marker) {
        let start = search_from + found + marker.len();
        let bytes = text.as_bytes();
        let mut depth = 1_usize;
        let mut in_string = false;
        let mut escaped = false;
        let mut argument_start = start;
        let mut arguments = Vec::new();
        let mut end = None;

        for (offset, byte) in bytes[start..].iter().copied().enumerate() {
            let index = start + offset;
            if in_string {
                if escaped {
                    escaped = false;
                } else if byte == b'\\' {
                    escaped = true;
                } else if byte == b'"' {
                    in_string = false;
                }
                continue;
            }
            match byte {
                b'"' => in_string = true,
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        arguments.push(text[argument_start..index].trim().to_owned());
                        end = Some(index + 1);
                        break;
                    }
                }
                b',' if depth == 1 => {
                    arguments.push(text[argument_start..index].trim().to_owned());
                    argument_start = index + 1;
                }
                _ => {}
            }
        }

        if let Some(end) = end {
            calls.push(arguments);
            search_from = end;
        } else {
            break;
        }
    }
    calls
}

/// Extracts a Rust string literal at the start of a launch-target expression.
/// A caller may still append `.to_owned()` or `.as_os_str()`; the literal is
/// the actual target path.
fn leading_string_literal(expression: &str) -> Option<String> {
    let expression = expression.trim_start();
    let raw = expression
        .strip_prefix("r#\"")
        .and_then(|rest| rest.split_once("\"#").map(|(value, _)| value))
        .or_else(|| {
            expression
                .strip_prefix("r\"")
                .and_then(|rest| rest.split_once('"').map(|(value, _)| value))
        });
    if let Some(value) = raw {
        return Some(value.to_owned());
    }

    let rest = expression.strip_prefix('"')?;
    let mut value = String::new();
    let mut escaped = false;
    for character in rest.chars() {
        if escaped {
            value.push(character);
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == '"' {
            return Some(value);
        } else {
            value.push(character);
        }
    }
    None
}

fn target_basename(target: &str) -> String {
    target
        .trim()
        .replace('/', "\\")
        .rsplit('\\')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn allowed_launch_target(expression: &str) -> bool {
    if let Some(literal) = leading_string_literal(expression) {
        let basename = target_basename(&literal);
        return allowlisted_launch_targets().contains(&basename);
    }
    let expression = expression.trim();
    allowlisted_launch_target_expressions()
        .iter()
        .any(|allowed| expression == allowed)
}

fn is_null_pointer(expression: &str) -> bool {
    matches!(
        expression.trim(),
        "std::ptr::null()" | "std::ptr::null_mut()" | "null" | "nullptr"
    )
}

fn launch_target_expressions(window: &str) -> Vec<(usize, String)> {
    let mut targets = Vec::new();
    for (marker, target_index) in launch_target_markers() {
        for arguments in call_arguments(window, &marker) {
            let mut index = target_index;
            if marker.starts_with(concat!("Create", "Process"))
                && arguments.first().is_some_and(|arg| is_null_pointer(arg))
            {
                index = 1;
            }
            if let Some(expression) = arguments.get(index) {
                targets.push((index, expression.clone()));
            }
        }
    }
    targets
}

fn launch_target_violations(files: &[&SourceFile]) -> Vec<Violation> {
    let launch_tokens = process_launch_tokens();
    let forbidden_targets = forbidden_launch_targets();
    let mut violations = Vec::new();
    for file in files {
        let lines: Vec<&str> = file.text.lines().collect();
        for (index, line) in lines.iter().enumerate() {
            if !launch_tokens
                .iter()
                .any(|token| line.contains(token.as_str()))
            {
                continue;
            }
            let end = (index + LAUNCH_WINDOW_LINES).min(lines.len());
            let window = lines[index..end].join("\n");
            for target in &forbidden_targets {
                if window.contains(target.as_str()) {
                    violations.push(Violation {
                        path: file.relative.clone(),
                        line: index + 1,
                        rule: "forbidden process-launch target".to_owned(),
                        detail: target.clone(),
                    });
                }
            }
            for (_, expression) in launch_target_expressions(&window) {
                if !allowed_launch_target(&expression) {
                    violations.push(Violation {
                        path: file.relative.clone(),
                        line: index + 1,
                        rule: "launch target outside the Allowlisted_Commands".to_owned(),
                        detail: expression,
                    });
                }
            }
        }
    }
    violations
}

fn collect_dependency_names(table: &toml::Value, names: &mut BTreeSet<String>) {
    let Some(table) = table.as_table() else {
        return;
    };
    for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(dependencies) = table.get(key).and_then(toml::Value::as_table) {
            for (name, specification) in dependencies {
                names.insert(name.clone());
                if let Some(package) = specification
                    .as_table()
                    .and_then(|spec| spec.get("package"))
                    .and_then(toml::Value::as_str)
                {
                    names.insert(package.to_owned());
                }
            }
        }
    }
    if let Some(targets) = table.get("target").and_then(toml::Value::as_table) {
        for target in targets.values() {
            collect_dependency_names(target, names);
        }
    }
}

fn manifest_dependency_names(manifest: &toml::Value) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    collect_dependency_names(manifest, &mut names);
    names
}

fn collect_windows_sys_features(table: &toml::Value, features: &mut BTreeSet<String>) {
    let Some(table) = table.as_table() else {
        return;
    };
    for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(dependencies) = table.get(key).and_then(toml::Value::as_table) {
            for (name, specification) in dependencies {
                let package = specification
                    .as_table()
                    .and_then(|spec| spec.get("package"))
                    .and_then(toml::Value::as_str)
                    .unwrap_or(name.as_str());
                if name != "windows-sys" && package != "windows-sys" {
                    continue;
                }
                if let Some(declared) = specification
                    .as_table()
                    .and_then(|spec| spec.get("features"))
                    .and_then(toml::Value::as_array)
                {
                    for feature in declared {
                        if let Some(feature) = feature.as_str() {
                            features.insert(feature.to_owned());
                        }
                    }
                }
            }
        }
    }
    if let Some(targets) = table.get("target").and_then(toml::Value::as_table) {
        for target in targets.values() {
            collect_windows_sys_features(target, features);
        }
    }
}

fn visit_dependency_specs(table: &toml::Value, visit: &mut impl FnMut(&str, &toml::Value)) {
    let Some(table) = table.as_table() else {
        return;
    };
    for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(dependencies) = table.get(key).and_then(toml::Value::as_table) {
            for (name, specification) in dependencies {
                visit(name, specification);
            }
        }
    }
    if let Some(targets) = table.get("target").and_then(toml::Value::as_table) {
        for target in targets.values() {
            visit_dependency_specs(target, visit);
        }
    }
}

fn workspace_manifest() -> Option<toml::Value> {
    let path = crate_root().join("..").join("..").join("Cargo.toml");
    let text = fs::read_to_string(path).ok()?;
    toml::from_str(&text).ok()
}

fn workspace_dependencies(workspace: &toml::Value) -> Option<&toml::value::Table> {
    workspace
        .get("workspace")
        .and_then(toml::Value::as_table)
        .and_then(|workspace| workspace.get("dependencies"))
        .and_then(toml::Value::as_table)
}

fn inherits_workspace(specification: &toml::Value) -> bool {
    specification
        .as_table()
        .and_then(|spec| spec.get("workspace"))
        .and_then(toml::Value::as_bool)
        .unwrap_or(false)
}

/// A crate can hide a forbidden package behind `alias = { workspace = true }`
/// when the workspace dependency names a different `package`. Resolve those
/// aliases instead of trusting the local key.
fn collect_workspace_inherited_packages(
    manifest: &toml::Value,
    workspace: &toml::Value,
    names: &mut BTreeSet<String>,
) {
    let Some(workspace_dependencies) = workspace_dependencies(workspace) else {
        return;
    };
    visit_dependency_specs(manifest, &mut |name, specification| {
        if !inherits_workspace(specification) {
            return;
        }
        if let Some(package) = workspace_dependencies
            .get(name)
            .and_then(toml::Value::as_table)
            .and_then(|spec| spec.get("package"))
            .and_then(toml::Value::as_str)
        {
            names.insert(package.to_owned());
        }
    });
}

/// Features on an inherited `windows-sys` dependency are additive with the
/// crate's own features, so both manifests must stay within the safe set.
fn collect_workspace_windows_sys_features(
    manifest: &toml::Value,
    workspace: &toml::Value,
    features: &mut BTreeSet<String>,
) {
    let Some(workspace_dependencies) = workspace_dependencies(workspace) else {
        return;
    };
    visit_dependency_specs(manifest, &mut |name, specification| {
        if !inherits_workspace(specification) {
            return;
        }
        let Some(workspace_spec) = workspace_dependencies.get(name) else {
            return;
        };
        let package = workspace_spec
            .as_table()
            .and_then(|spec| spec.get("package"))
            .and_then(toml::Value::as_str)
            .unwrap_or(name);
        if name != "windows-sys" && package != "windows-sys" {
            return;
        }
        if let Some(declared) = workspace_spec
            .as_table()
            .and_then(|spec| spec.get("features"))
            .and_then(toml::Value::as_array)
        {
            for feature in declared.iter().filter_map(toml::Value::as_str) {
                features.insert(feature.to_owned());
            }
        }
    });
}

fn dependency_violations(names: &BTreeSet<String>) -> Vec<String> {
    let exact: BTreeSet<String> = forbidden_dependency_names().into_iter().collect();
    let markers = forbidden_dependency_markers();
    names
        .iter()
        .filter(|name| {
            let normalized = name.to_ascii_lowercase();
            exact.contains(&normalized)
                || markers
                    .iter()
                    .any(|marker| normalized.contains(marker.as_str()))
        })
        .cloned()
        .collect()
}

fn binary_artifacts(files: &[SourceFile]) -> Vec<&str> {
    const BINARY_EXTENSIONS: &[&str] = &[
        ".dll", ".exe", ".asi", ".sys", ".so", ".dylib", ".pdb", ".bin", ".lib", ".obj", ".o",
    ];
    files
        .iter()
        .filter(|file| {
            let lower = file.relative.to_ascii_lowercase();
            BINARY_EXTENSIONS
                .iter()
                .any(|extension| lower.ends_with(extension))
        })
        .map(|file| file.relative.as_str())
        .collect()
}

fn manifest(files: &[SourceFile]) -> toml::Value {
    let manifest = files
        .iter()
        .find(|file| file.relative == "Cargo.toml")
        .expect("the crate manifest must be part of the scan");
    toml::from_str(&manifest.text).expect("the crate manifest must parse")
}

fn assert_no_violations(violations: &[Violation]) {
    assert!(
        violations.is_empty(),
        "forbidden capabilities found:\n{}",
        violations
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn source_scan_discovers_the_crate_sources_and_manifest() {
    let files = collect_source_files();
    let paths: BTreeSet<&str> = files.iter().map(|file| file.relative.as_str()).collect();

    for required in [
        "Cargo.toml",
        "src/lib.rs",
        "src/main.rs",
        "src/platform/keys.rs",
        "src/platform/monitor.rs",
        "src/platform/process_runner.rs",
        "src/session_io.rs",
        "tests/forbidden_capabilities.rs",
    ] {
        assert!(
            paths.contains(required),
            "source scan did not discover {required}; paths: {paths:?}"
        );
    }
    assert!(
        paths.iter().filter(|path| path.starts_with("src/")).count() >= 10,
        "the scan must cover the real production source tree"
    );
    assert!(
        paths
            .iter()
            .filter(|path| path.starts_with("tests/"))
            .count()
            >= 5,
        "the scan must cover the real integration test tree"
    );
}

#[test]
fn no_forbidden_process_input_memory_or_capture_apis_are_present() {
    let files = collect_source_files();
    let sources = scanned_sources(&files);
    let violations = token_violations(&sources, &forbidden_api_tokens(), "forbidden API");
    assert_no_violations(&violations);
}

#[test]
fn no_forbidden_crate_imports_or_python_bridge_are_present() {
    let files = collect_source_files();
    let sources = scanned_sources(&files);
    let violations = token_violations(
        &sources,
        &forbidden_import_tokens(),
        "forbidden crate import or Python bridge",
    );
    assert_no_violations(&violations);
}

#[test]
fn process_launch_constructs_are_confined_to_process_runner() {
    let files = collect_source_files();
    let sources = scanned_sources(&files);
    let violations = process_launch_violations(&sources);
    assert_no_violations(&violations);
}

#[test]
fn process_runner_uses_only_allowlisted_launch_targets() {
    let files = collect_source_files();
    let runner = files
        .iter()
        .find(|file| file.relative == PROCESS_RUNNER_PATH)
        .expect("the Process_Runner source must be part of the scan");
    let sources = [runner];

    // The legitimate module is exempt from the location rule, but its target
    // expressions are still checked. It must also actually contain the
    // process constructs so the scan cannot pass by missing the module.
    assert_no_violations(&process_launch_violations(&sources));
    assert_no_violations(&launch_target_violations(&sources));
    let constructs = token_violations(
        &sources,
        &process_launch_tokens(),
        "Process_Runner process construct",
    );
    assert!(
        constructs
            .iter()
            .any(|violation| violation.detail == concat!("Command", "::new")),
        "the scan must see the real Command construction: {constructs:?}"
    );
    assert!(
        constructs
            .iter()
            .any(|violation| violation.detail == concat!("Create", "Process")),
        "the scan must see the real process-creation launch: {constructs:?}"
    );
}

#[test]
fn launch_targets_are_allowlisted_and_never_game_dll_or_probe_runner() {
    let files = collect_source_files();
    let sources = scanned_sources(&files);
    let violations = launch_target_violations(&sources);
    assert_no_violations(&violations);
}

#[test]
fn cargo_manifest_has_no_forbidden_dependency_crates() {
    let files = collect_source_files();
    let crate_manifest = manifest(&files);
    let mut names = manifest_dependency_names(&crate_manifest);
    if let Some(workspace) = workspace_manifest() {
        collect_workspace_inherited_packages(&crate_manifest, &workspace, &mut names);
    }
    assert!(
        names.contains("iss-logic") && names.contains("eframe") && names.contains("windows-sys"),
        "dependency parsing must see the real manifest, got {names:?}"
    );
    let violations = dependency_violations(&names);
    assert!(
        violations.is_empty(),
        "forbidden Cargo dependencies: {violations:?}"
    );
}

#[test]
fn cargo_manifest_enables_only_allowlisted_windows_features() {
    let files = collect_source_files();
    let crate_manifest = manifest(&files);
    let mut features = BTreeSet::new();
    collect_windows_sys_features(&crate_manifest, &mut features);
    if let Some(workspace) = workspace_manifest() {
        collect_workspace_windows_sys_features(&crate_manifest, &workspace, &mut features);
    }
    assert!(
        features.contains("Win32_Storage_FileSystem")
            && features.contains("Win32_System_Threading"),
        "feature parsing must see the real windows-sys features, got {features:?}"
    );
    let allowed: BTreeSet<String> = allowed_windows_sys_features().into_iter().collect();
    let unexpected: Vec<&String> = features.difference(&allowed).collect();
    assert!(
        unexpected.is_empty(),
        "windows-sys features outside the explicit allowlist: {unexpected:?}"
    );

    let forbidden: BTreeSet<String> = forbidden_windows_sys_features().into_iter().collect();
    let violations: Vec<&String> = features.intersection(&forbidden).collect();
    assert!(
        violations.is_empty(),
        "forbidden windows-sys features: {violations:?}"
    );
}

#[test]
fn crate_contains_no_binary_or_loader_artifacts() {
    let files = collect_source_files();
    let artifacts = binary_artifacts(&files);
    assert!(
        artifacts.is_empty(),
        "binary/loader artifacts must not live in the Companion crate: {artifacts:?}"
    );
}

#[test]
fn scanner_detects_synthetic_forbidden_api_and_import_tokens() {
    let api_token = concat!("Register", "HotKey").to_owned();
    let import_token = concat!("global", "_hotkey::").to_owned();
    let synthetic = SourceFile {
        relative: "src/synthetic.rs".to_owned(),
        text: format!(
            "fn bad() {{\n    unsafe {{ {api_token}(std::ptr::null_mut(), 1) }};\n    {import_token}GlobalHotKeyManager::new();\n}}"
        ),
    };
    let files = [&synthetic];

    let api_violations =
        token_violations(&files, std::slice::from_ref(&api_token), "synthetic API");
    assert_eq!(api_violations.len(), 1, "{api_violations:?}");
    assert_eq!(api_violations[0].line, 2);

    let import_violations = token_violations(&files, &[import_token], "synthetic import");
    assert_eq!(import_violations.len(), 1, "{import_violations:?}");
    assert_eq!(import_violations[0].line, 3);
}

#[test]
fn scanner_detects_synthetic_process_launches_and_targets() {
    let launch = concat!("Command", "::new").to_owned();
    let target = concat!("probe", "-run").to_owned();
    let synthetic = SourceFile {
        relative: "tests/synthetic.rs".to_owned(),
        text: format!(
            "fn bad() {{\n    let _ = std::process::{launch}(\"cmd\")\n        .arg(\"tools/{target}.ps1\")\n        .status();\n}}"
        ),
    };
    let files = [&synthetic];

    let launch_violations = token_violations(&files, &[launch], "synthetic launch");
    assert_eq!(launch_violations.len(), 1, "{launch_violations:?}");

    let placement_violations = process_launch_violations(&files);
    assert_eq!(placement_violations.len(), 2, "{placement_violations:?}");
    assert!(
        placement_violations.iter().all(|violation| violation.rule
            == "process launch outside the Process_Runner"
            && violation.line == 2),
        "{placement_violations:?}"
    );

    let target_violations = launch_target_violations(&files);
    assert_eq!(target_violations.len(), 2, "{target_violations:?}");
    assert!(
        target_violations
            .iter()
            .all(|violation| violation.line == 2),
        "{target_violations:?}"
    );
    assert!(
        target_violations.iter().any(|violation| violation.rule
            == "forbidden process-launch target"
            && violation.detail == concat!("probe", "-run")),
        "{target_violations:?}"
    );
    assert!(target_violations.iter().any(|violation| violation.rule
        == "launch target outside the Allowlisted_Commands"
        && violation.detail == "\"cmd\""));
}

#[test]
fn scanner_rejects_synthetic_game_steam_and_loader_targets() {
    let launch = concat!("Command", "::new").to_owned();
    for target in [
        concat!("NMS", ".exe").to_owned(),
        concat!("steam", "://").to_owned(),
        concat!("rundll", "32").to_owned(),
    ] {
        let synthetic = SourceFile {
            relative: "src/synthetic.rs".to_owned(),
            text: format!("fn bad() {{ std::process::{launch}(\"{target}\"); }}"),
        };
        let files = [&synthetic];
        let violations = launch_target_violations(&files);
        assert!(
            violations.iter().any(
                |violation| violation.rule == "forbidden process-launch target"
                    && violation.detail == target
            ),
            "{target} must be rejected: {violations:?}"
        );
    }
}

#[test]
fn scanner_detects_synthetic_forbidden_dependencies_and_features() {
    let dependency = concat!("global", "-hotkey").to_owned();
    let feature = concat!("Win32_UI_Input_", "KeyboardAndMouse").to_owned();
    let manifest_text = format!(
        "[dependencies]\n{dependency} = \"1\"\n\n[target.'cfg(windows)'.dependencies]\nwindows-sys = {{ version = \"0.61\", features = [\"{feature}\"] }}\n"
    );
    let manifest: toml::Value = toml::from_str(&manifest_text).expect("synthetic manifest parses");

    let names = manifest_dependency_names(&manifest);
    assert!(
        names.contains(&dependency),
        "dependency parsing must see the synthetic name"
    );
    assert_eq!(dependency_violations(&names), vec![dependency]);

    let mut features = BTreeSet::new();
    collect_windows_sys_features(&manifest, &mut features);
    assert!(
        features.contains(&feature),
        "feature parsing must see the synthetic feature"
    );
    let forbidden: BTreeSet<String> = forbidden_windows_sys_features().into_iter().collect();
    assert_eq!(
        features.intersection(&forbidden).collect::<Vec<_>>(),
        vec![&feature]
    );
}

#[test]
fn scanner_detects_workspace_inherited_forbidden_packages_and_features() {
    let crate_manifest: toml::Value = toml::from_str(
        "[dependencies]\nfixture-alias = { workspace = true }\nwindows-sys = { workspace = true }\n",
    )
    .expect("synthetic crate manifest parses");
    let workspace_text = format!(
        "[workspace.dependencies]\nfixture-alias = {{ package = \"{}\", version = \"1\" }}\nwindows-sys = {{ version = \"0.61\", features = [\"{}\"] }}\n",
        concat!("global", "-hotkey"),
        concat!("Win32_UI_Input_", "KeyboardAndMouse"),
    );
    let workspace: toml::Value =
        toml::from_str(&workspace_text).expect("synthetic workspace manifest parses");

    let mut names = BTreeSet::new();
    collect_workspace_inherited_packages(&crate_manifest, &workspace, &mut names);
    let alias = concat!("global", "-hotkey").to_owned();
    assert!(
        names.contains(&alias),
        "workspace package alias must be resolved"
    );
    assert_eq!(dependency_violations(&names), vec![alias]);

    let mut features = BTreeSet::new();
    collect_workspace_windows_sys_features(&crate_manifest, &workspace, &mut features);
    let feature = concat!("Win32_UI_Input_", "KeyboardAndMouse").to_owned();
    assert!(
        features.contains(&feature),
        "inherited windows-sys features must be resolved"
    );
    let forbidden: BTreeSet<String> = forbidden_windows_sys_features().into_iter().collect();
    assert_eq!(
        features.intersection(&forbidden).collect::<Vec<_>>(),
        vec![&feature]
    );
}

#[test]
fn scanner_rejects_synthetic_binary_artifacts() {
    let files = vec![
        SourceFile {
            relative: "src/lib.rs".to_owned(),
            text: String::new(),
        },
        SourceFile {
            relative: "src/loader.dll".to_owned(),
            text: String::new(),
        },
    ];
    assert_eq!(binary_artifacts(&files), vec!["src/loader.dll"]);
}
