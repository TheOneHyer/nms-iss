//! Test-only stand-in child for the `Process_Runner` integration tests.
//!
//! This binary runs no game, pyMHF, Steam, or probe code. It has two modes
//! selected by `stand-in.toml` in the `mods` directory passed in the
//! runner-produced argument list:
//!
//! - `console` reports what its standard output is (a console screen buffer,
//!   a character device, and whether the process is in a job) and exits.
//! - `breakaway` places itself in a job that does not allow breakaway, then
//!   attempts a nested `Game_Launch` through the real `WindowsProcessRunner`
//!   and reports the resulting `LaunchError`.
//!
//! The binary is built by Cargo so the integration tests can copy it into a
//! temporary `probes/.venv/Scripts/pymhf.exe` path. It is never launched by
//! production code.

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    use std::path::PathBuf;

    let mut arguments = std::env::args().skip(1);
    let _command = arguments.next();
    let Some(mods) = arguments.next().map(PathBuf::from) else {
        return;
    };
    let config_path = mods.join("stand-in.toml");
    let Ok(text) = std::fs::read_to_string(&config_path) else {
        return;
    };
    let Ok(config) = toml::from_str::<StandInConfig>(&text) else {
        return;
    };
    match config.mode.as_str() {
        "console" => console_report(&config),
        "breakaway" => breakaway_report(&config),
        _ => {}
    }
}

#[cfg(windows)]
#[derive(Debug, serde::Deserialize)]
struct StandInConfig {
    mode: String,
    report: String,
    #[serde(default)]
    nested_repo: String,
    #[serde(default)]
    nested_session: String,
    #[serde(default)]
    user_step: String,
}

#[cfg(windows)]
fn console_report(config: &StandInConfig) {
    use std::io::Write;

    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_CHAR, GetFileType};
    use windows_sys::Win32::System::Console::{
        CONSOLE_SCREEN_BUFFER_INFO, GetConsoleMode, GetConsoleScreenBufferInfo, GetConsoleWindow,
        GetStdHandle, STD_OUTPUT_HANDLE,
    };
    use windows_sys::Win32::System::JobObjects::{
        IsProcessInJob, JOBOBJECT_BASIC_LIMIT_INFORMATION, JobObjectBasicLimitInformation,
        QueryInformationJobObject,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindowVisible};

    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "stand-in console stdout");
    let _ = stdout.flush();
    let mut stderr = std::io::stderr().lock();
    let _ = writeln!(stderr, "stand-in console stderr");
    let _ = stderr.flush();

    // SAFETY: the standard handle is owned by this process and remains valid
    // for the duration of these read-only queries. The output structures are
    // writable values with the documented sizes.
    let handle = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
    let valid = !handle.is_null() && handle != INVALID_HANDLE_VALUE;
    let mut mode = 0_u32;
    // SAFETY: see the standard-handle note above.
    let console_mode = valid && unsafe { GetConsoleMode(handle, &raw mut mode) } != 0;
    let mut information: CONSOLE_SCREEN_BUFFER_INFO = unsafe { std::mem::zeroed() };
    // SAFETY: see the standard-handle note above.
    let screen_buffer =
        valid && unsafe { GetConsoleScreenBufferInfo(handle, &raw mut information) } != 0;
    // SAFETY: see the standard-handle note above.
    let file_type = if valid {
        unsafe { GetFileType(handle) }
    } else {
        0
    };
    let mut in_job = 0_i32;
    // SAFETY: the current-process pseudo-handle is valid and `in_job` is
    // writable. A null job handle asks whether the process is in any job.
    let job_query =
        unsafe { IsProcessInJob(GetCurrentProcess(), std::ptr::null_mut(), &raw mut in_job) } != 0;
    let mut job_information = JOBOBJECT_BASIC_LIMIT_INFORMATION::default();
    let mut job_returned = 0_u32;
    let job_length =
        u32::try_from(std::mem::size_of::<JOBOBJECT_BASIC_LIMIT_INFORMATION>()).unwrap_or(u32::MAX);
    // SAFETY: `job_information` is a writable value with the documented size
    // and a null job handle queries the calling process's job.
    let job_info = unsafe {
        QueryInformationJobObject(
            std::ptr::null_mut(),
            JobObjectBasicLimitInformation,
            (&raw mut job_information).cast(),
            job_length,
            &raw mut job_returned,
        )
    } != 0;
    // SAFETY: the console window query is read-only.
    let console_window = unsafe { GetConsoleWindow() };
    let has_console_window = !console_window.is_null();
    // SAFETY: the window handle was returned by GetConsoleWindow.
    let console_minimized = has_console_window && unsafe { IsIconic(console_window) } != 0;
    // SAFETY: the window handle was returned by GetConsoleWindow.
    let console_visible = has_console_window && unsafe { IsWindowVisible(console_window) } != 0;

    let report = format!(
        "console_mode={console_mode}\nscreen_buffer={screen_buffer}\nfile_type_char={}\nin_job={}\njob_query={job_query}\njob_info={job_info}\njob_limit_flags={:#x}\nconsole_window={has_console_window}\nconsole_minimized={console_minimized}\nconsole_visible={console_visible}\n",
        file_type == FILE_TYPE_CHAR,
        in_job != 0,
        job_information.LimitFlags
    );
    let _ = std::fs::write(&config.report, report);
}

#[cfg(windows)]
fn breakaway_report(config: &StandInConfig) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    // A job with no JOB_OBJECT_LIMIT_BREAKAWAY_OK makes the nested
    // CREATE_BREAKAWAY_FROM_JOB fail with access denied. This is the real
    // operating-system refusal path, not an injected result.
    // SAFETY: a null name and attributes request an unnamed job.
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        let _ = std::fs::write(
            &config.report,
            format!(
                "setup=job-create-failed\nerror={}\n",
                std::io::Error::last_os_error()
            ),
        );
        return;
    }
    let mut information = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    information.BasicLimitInformation.LimitFlags = 0;
    let length = u32::try_from(std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>())
        .unwrap_or(u32::MAX);
    // SAFETY: `information` is a writable value with the documented size and
    // `job` is owned by this function.
    let configured = unsafe {
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw const information).cast(),
            length,
        )
    };
    if configured == 0 {
        let error = std::io::Error::last_os_error();
        // SAFETY: `job` is owned and has not been closed.
        unsafe { CloseHandle(job) };
        let _ = std::fs::write(
            &config.report,
            format!("setup=job-configure-failed\nerror={error}\n"),
        );
        return;
    }
    // SAFETY: the current-process pseudo-handle is valid.
    let assigned = unsafe { AssignProcessToJobObject(job, GetCurrentProcess()) };
    if assigned == 0 {
        let error = std::io::Error::last_os_error();
        // SAFETY: `job` is owned and has not been closed.
        unsafe { CloseHandle(job) };
        let _ = std::fs::write(
            &config.report,
            format!("setup=assign-failed\nerror={error}\n"),
        );
        return;
    }

    let report = nested_launch_report(config);
    // SAFETY: `job` is owned and has not been closed.
    unsafe { CloseHandle(job) };
    let _ = std::fs::write(&config.report, report);
}

#[cfg(windows)]
fn nested_launch_report(config: &StandInConfig) -> String {
    use std::path::PathBuf;
    use std::time::Duration;

    use iss_companion::platform::{
        GameLaunchRequest, LaunchError, ProcessRunner, WindowsProcessRunner,
    };
    use iss_logic::workbench_runner::GameLaunchSpec;

    let repo = PathBuf::from(&config.nested_repo);
    let session = PathBuf::from(&config.nested_session);
    let scripts = repo.join("probes").join(".venv").join("Scripts");
    let mods = session.join("mods");
    let nested_exe = scripts.join("pymhf.exe");
    if let Err(error) = std::fs::create_dir_all(&scripts)
        .and_then(|()| std::fs::create_dir_all(&mods))
        .and_then(|()| {
            std::env::current_exe()
                .and_then(|current| std::fs::copy(current, &nested_exe).map(|_| ()))
        })
    {
        return format!("setup=nested-tree-failed\nerror={error}\n");
    }
    if let Err(error) = std::fs::write(
        mods.join("pymhf.toml"),
        "[pymhf]\ninteractive_console = false\n",
    ) {
        return format!("setup=nested-config-failed\nerror={error}\n");
    }
    let nested_report = mods.join("nested-report.txt");
    let mut nested_config = toml::Table::new();
    nested_config.insert("mode".to_owned(), toml::Value::String("console".to_owned()));
    nested_config.insert(
        "report".to_owned(),
        toml::Value::String(nested_report.to_string_lossy().into_owned()),
    );
    if let Err(error) = std::fs::write(
        mods.join("stand-in.toml"),
        toml::to_string(&nested_config).unwrap_or_default(),
    ) {
        return format!("setup=nested-stand-in-config-failed\nerror={error}\n");
    }

    let spec = GameLaunchSpec {
        available: true,
        pymhf_exe: nested_exe.to_string_lossy().into_owned(),
        args: vec!["run".to_owned(), mods.to_string_lossy().into_owned()],
        path_prefix: scripts.to_string_lossy().into_owned(),
        user_step: config.user_step.clone(),
        reason: None,
    };
    let request = GameLaunchRequest::new(spec, repo, session, true, false);
    let runner = WindowsProcessRunner::new();
    match runner.spawn_game_launch(&request) {
        Err(LaunchError::JobBreakaway { reason, user_step }) => format!(
            "job_breakaway=true\nuser_step_matches={}\nreason_has_access={}\n",
            user_step == config.user_step,
            reason.to_ascii_lowercase().contains("access")
        ),
        Err(other) => format!(
            "job_breakaway=false\nother_error={}\n",
            other.to_string().replace(['\r', '\n'], " ")
        ),
        Ok(handle) => {
            let exit = wait_for_exit(&handle, Duration::from_secs(20));
            format!(
                "job_breakaway=false\nlaunched_pid={}\nexit_observed={}\n",
                handle.process_id(),
                exit.is_some()
            )
        }
    }
}

#[cfg(windows)]
fn wait_for_exit(
    handle: &iss_companion::platform::GameLaunchHandle,
    timeout: std::time::Duration,
) -> Option<iss_companion::platform::ProcessExit> {
    let start = std::time::Instant::now();
    loop {
        if let Some(exit) = handle.try_wait() {
            return Some(exit);
        }
        if start.elapsed() >= timeout {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}
