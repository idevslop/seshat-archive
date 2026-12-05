use std::cell::RefCell;
use std::ffi::{CString, c_char, c_int, c_void};
use std::fs;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::{CloseHandle, FreeLibrary, HANDLE, UNICODE_STRING};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    TerminateProcess,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EnumWindows, GetWindowThreadProcessId, IsWindowVisible, MSG, PM_REMOVE,
    PeekMessageW, SW_HIDE, ShowWindow,
};

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationProcess(
        process: HANDLE,
        information_class: u32,
        information: *mut c_void,
        information_length: u32,
        return_length: *mut u32,
    ) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn SetWinEventHook(
        event_min: u32,
        event_max: u32,
        module: *mut c_void,
        callback: Option<
            unsafe extern "system" fn(
                hook: isize,
                event: u32,
                window: windows_sys::Win32::Foundation::HWND,
                object_id: i32,
                child_id: i32,
                thread_id: u32,
                time: u32,
            ),
        >,
        process_id: u32,
        thread_id: u32,
        flags: u32,
    ) -> isize;
    fn UnhookWinEvent(hook: isize) -> i32;
}

thread_local! {
    static HIDE_NEEDLE: RefCell<String> = const { RefCell::new(String::new()) };
}

const EVENT_OBJECT_SHOW: u32 = 0x8002;
const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;

unsafe extern "system" fn hide_on_show(
    _hook: isize,
    _event: u32,
    window: windows_sys::Win32::Foundation::HWND,
    _object_id: i32,
    _child_id: i32,
    _thread_id: u32,
    _time: u32,
) {
    if unsafe { IsWindowVisible(window) } == 0 {
        return;
    }
    let needle = HIDE_NEEDLE.with(|needle| needle.borrow().clone());
    if needle.is_empty() {
        return;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(window, &mut pid);
    }
    if let Some(command_line) = process_command_line(pid) {
        if command_line.to_lowercase().contains(&needle) {
            unsafe {
                ShowWindow(window, SW_HIDE);
            }
        }
    }
}

#[allow(dead_code)]
pub struct BrowserSession {
    child: Child,
    job: HANDLE,
    pub address: String,
}

impl Drop for BrowserSession {
    fn drop(&mut self) {
        let _ = self.child.kill();
        if !self.job.is_null() {
            unsafe {
                CloseHandle(self.job);
            }
        }
    }
}

pub fn profile_dir() -> PathBuf {
    if let Some(app_data) = std::env::var_os("APPDATA") {
        PathBuf::from(app_data)
            .join("SeshatArchive")
            .join("browser-profile")
    } else {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("browser-profile")
    }
}

pub fn downloader_profile_dir() -> Option<PathBuf> {
    let app_data = std::env::var_os("APPDATA")?;
    let tools = PathBuf::from(app_data)
        .join("SeshatArchive")
        .join("tools")
        .join("PatreonDownloader");
    find_named_directory(&tools, "chromedata", 5)
}

pub fn prepare_downloader_profile(exe: &Path) -> Option<PathBuf> {
    let destination = exe
        .parent()
        .map(|parent| parent.join("chromedata"))
        .or_else(downloader_profile_dir)?;
    let source = profile_dir();
    if !source.is_dir() || !saved_login_state().unwrap_or(false) {
        return Some(destination);
    }
    cleanup_profile(destination.clone(), false);
    let _ = fs::create_dir_all(destination.join("Default").join("Network"));
    for relative in [
        "Local State",
        "Default/Network/Cookies",
        "Default/Network/Cookies-journal",
        "Default/Network/Cookies-wal",
        "Default/Network/Cookies-shm",
        "Default/Cookies",
        "Default/Preferences",
    ] {
        let from = source.join(relative);
        if !from.is_file() {
            continue;
        }
        let to = destination.join(relative);
        if let Some(parent) = to.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::copy(from, to);
    }
    Some(destination)
}

struct HideContext {
    needle: String,
}

unsafe extern "system" fn hide_chrome_window(
    window: windows_sys::Win32::Foundation::HWND,
    context: windows_sys::Win32::Foundation::LPARAM,
) -> i32 {
    if unsafe { IsWindowVisible(window) } == 0 {
        return 1;
    }
    let context = unsafe { &*(context as *const HideContext) };
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(window, &mut pid);
    }
    if let Some(command_line) = process_command_line(pid) {
        if command_line.to_lowercase().contains(&context.needle) {
            unsafe {
                ShowWindow(window, SW_HIDE);
            }
        }
    }
    1
}

pub struct ChromeWindowHider {
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl ChromeWindowHider {
    pub fn start(needle: String) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let handle = thread::spawn(move || {
            let needle = needle.to_lowercase();
            HIDE_NEEDLE.with(|slot| {
                *slot.borrow_mut() = needle.clone();
            });
            let hook = unsafe {
                SetWinEventHook(
                    EVENT_OBJECT_SHOW,
                    EVENT_OBJECT_SHOW,
                    std::ptr::null_mut(),
                    Some(hide_on_show),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            };
            let mut last_sweep = Instant::now()
                .checked_sub(Duration::from_secs(1))
                .unwrap_or_else(Instant::now);
            while !flag.load(Ordering::Relaxed) {
                let mut message: MSG = unsafe { std::mem::zeroed() };
                while unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) }
                    != 0
                {
                    unsafe {
                        DispatchMessageW(&message);
                    }
                }
                if last_sweep.elapsed() >= Duration::from_millis(20) {
                    let context = HideContext {
                        needle: needle.clone(),
                    };
                    unsafe {
                        EnumWindows(
                            Some(hide_chrome_window),
                            &context as *const _ as windows_sys::Win32::Foundation::LPARAM,
                        );
                    }
                    last_sweep = Instant::now();
                }
                thread::sleep(Duration::from_millis(1));
            }
            if hook != 0 {
                unsafe {
                    UnhookWinEvent(hook);
                }
            }
        });
        Self {
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for ChromeWindowHider {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn copy_directory(source: &Path, destination: &Path) -> Result<(), String> {
    fs::create_dir_all(destination)
        .map_err(|error| format!("Could not create browser profile: {error}"))?;
    for entry in fs::read_dir(source)
        .map_err(|error| format!("Could not read browser profile: {error}"))?
        .flatten()
    {
        let path = entry.path();
        let target = destination.join(entry.file_name());
        if path.is_dir() {
            copy_directory(&path, &target)?;
        } else {
            fs::copy(&path, &target)
                .map_err(|error| format!("Could not copy browser profile: {error}"))?;
        }
    }
    Ok(())
}

fn find_named_directory(root: &Path, name: &str, depth: usize) -> Option<PathBuf> {
    if depth == 0 || !root.is_dir() {
        return None;
    }
    let entries = fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            continue;
        }
        if path
            .file_name()
            .map(|file_name| file_name.eq_ignore_ascii_case(name))
            .unwrap_or(false)
        {
            return Some(path);
        }
        if let Some(found) = find_named_directory(&path, name, depth - 1) {
            return Some(found);
        }
    }
    None
}

fn ensure_profile() -> Result<PathBuf, String> {
    let profile = profile_dir();
    if profile.join("Local State").is_file() || profile.join("Default").is_dir() {
        return Ok(profile);
    }
    if let Some(app_data) = std::env::var_os("APPDATA") {
        let tools = PathBuf::from(app_data)
            .join("SeshatArchive")
            .join("tools")
            .join("PatreonDownloader");
        if let Some(existing) = find_named_directory(&tools, "chromedata", 5) {
            let temporary = profile.with_extension("migrating");
            let _ = fs::remove_dir_all(&temporary);
            if copy_directory(&existing, &temporary).is_ok() {
                if profile.exists() {
                    let _ = fs::remove_dir_all(&profile);
                }
                if fs::rename(&temporary, &profile).is_ok() {
                    return Ok(profile);
                }
            }
            let _ = fs::remove_dir_all(&temporary);
        }
    }
    fs::create_dir_all(&profile)
        .map_err(|error| format!("Could not create browser profile: {error}"))?;
    Ok(profile)
}

fn find_chrome() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("CHROME_PATH") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    for variable in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(program_files) = std::env::var_os(variable) {
            let candidate = PathBuf::from(program_files)
                .join("Google")
                .join("Chrome")
                .join("Application")
                .join("chrome.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let candidate = PathBuf::from(&local)
            .join("Google")
            .join("Chrome")
            .join("Application")
            .join("chrome.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
        let root = PathBuf::from(local).join("PuppeteerSharp").join("Chrome");
        if let Ok(entries) = fs::read_dir(root) {
            let mut versions = entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect::<Vec<_>>();
            versions.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
            for version in versions {
                let candidate = version.join("chrome-win64").join("chrome.exe");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn find_headless_shell() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("CHROME_HEADLESS_SHELL_PATH") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let root = PathBuf::from(local)
            .join("PuppeteerSharp")
            .join("ChromeHeadlessShell");
        if let Ok(entries) = fs::read_dir(root) {
            let mut versions = entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect::<Vec<_>>();
            versions.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
            for version in versions {
                let candidate = version
                    .join("chrome-headless-shell-win64")
                    .join("chrome-headless-shell.exe");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

pub fn headless_shell_path() -> Option<PathBuf> {
    find_headless_shell()
}

fn windows_no_console(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
}

fn process_command_line(pid: u32) -> Option<String> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return None;
    }
    let mut buffer = vec![0u8; 32 * 1024];
    let mut length = 0u32;
    let status = unsafe {
        NtQueryInformationProcess(
            process,
            60,
            buffer.as_mut_ptr() as *mut c_void,
            buffer.len() as u32,
            &mut length,
        )
    };
    let command_line = if status >= 0 {
        let unicode = unsafe { &*(buffer.as_ptr() as *const UNICODE_STRING) };
        if unicode.Buffer.is_null() || unicode.Length == 0 {
            None
        } else {
            let characters = unsafe {
                std::slice::from_raw_parts(unicode.Buffer, (unicode.Length / 2) as usize)
            };
            Some(String::from_utf16_lossy(characters))
        }
    } else {
        None
    };
    unsafe {
        CloseHandle(process);
    }
    command_line
}

fn terminate_process(pid: u32) {
    let process = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE,
            0,
            pid,
        )
    };
    if process.is_null() {
        return;
    }
    unsafe {
        TerminateProcess(process, 0);
        CloseHandle(process);
    }
}

fn process_alive(pid: u32) -> bool {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return false;
    }
    let mut exit_code = 0u32;
    let queried = unsafe { GetExitCodeProcess(process, &mut exit_code) };
    unsafe {
        CloseHandle(process);
    }
    queried != 0 && exit_code == 259
}

fn terminate_process_tree(pid: u32) {
    let mut command = Command::new("taskkill");
    command
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    windows_no_console(&mut command);
    match command.status() {
        Ok(status) if status.success() => {}
        _ => terminate_process(pid),
    }
}

fn cleanup_profile(profile_path: PathBuf, headless_only: bool) -> bool {
    let profile = profile_path.to_string_lossy().to_lowercase();
    if profile.is_empty() {
        return false;
    }
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot.is_null() || snapshot == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
        return false;
    }
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut has_entry = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
    let mut killed = Vec::new();
    while has_entry {
        let name_length = entry
            .szExeFile
            .iter()
            .position(|character| *character == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..name_length]);
        let is_headless_shell = name.eq_ignore_ascii_case("chrome-headless-shell.exe");
        let is_chrome = name.eq_ignore_ascii_case("chrome.exe");
        if is_headless_shell || is_chrome {
            if let Some(command_line) = process_command_line(entry.th32ProcessID) {
                let command_line = command_line.to_lowercase();
                if command_line.contains(&profile)
                    && (!headless_only || is_headless_shell || command_line.contains("--headless"))
                {
                    terminate_process_tree(entry.th32ProcessID);
                    killed.push(entry.th32ProcessID);
                }
            }
        }
        has_entry = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
    }
    unsafe {
        CloseHandle(snapshot);
    }
    if killed.is_empty() {
        return false;
    }
    for pid in killed {
        for _ in 0..40 {
            if !process_alive(pid) {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
    let _ = fs::remove_file(profile_path.join("DevToolsActivePort"));
    let _ = fs::remove_file(profile_path.join("lockfile"));
    true
}

fn cleanup_stale_headless() -> bool {
    cleanup_profile(profile_dir(), true)
}

fn create_job() -> HANDLE {
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return job;
        }
        let mut information: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        information.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let configured = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &information as *const _ as *const c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if configured == 0 {
            CloseHandle(job);
            return std::ptr::null_mut();
        }
        job
    }
}

#[allow(dead_code)]
pub fn start_headless() -> Result<BrowserSession, String> {
    let profile = ensure_profile()?;
    let _ = cleanup_stale_headless();
    let headless_shell = find_headless_shell();
    let is_headless_shell = headless_shell.is_some();
    let chrome = headless_shell.or_else(find_chrome).ok_or_else(|| {
        "Chrome was not found. Run PatreonDownloader once or install Google Chrome.".to_owned()
    })?;
    let port_file = profile.join("DevToolsActivePort");
    let _ = fs::remove_file(&port_file);

    let mut command = Command::new(&chrome);
    if !is_headless_shell {
        command.arg("--headless=new").arg("--no-startup-window");
    }
    command
        .arg("--remote-debugging-port=0")
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-background-networking")
        .arg("--disable-component-update")
        .arg("--disable-default-apps")
        .arg("--disable-extensions")
        .arg("--disable-sync")
        .arg("--disable-gpu")
        .arg("--mute-audio")
        .arg("about:blank")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    windows_no_console(&mut command);
    let mut child = command
        .spawn()
        .map_err(|error| format!("Could not start background Chrome: {error}"))?;
    let mut job = create_job();
    if !job.is_null() {
        let assigned = unsafe { AssignProcessToJobObject(job, child.as_raw_handle() as HANDLE) };
        if assigned == 0 {
            unsafe {
                CloseHandle(job);
            }
            job = std::ptr::null_mut();
        }
    }

    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if let Ok(text) = fs::read_to_string(&port_file) {
            let mut lines = text.lines();
            if let (Some(port), Some(path)) = (lines.next(), lines.next()) {
                if let Ok(port) = port.trim().parse::<u16>() {
                    return Ok(BrowserSession {
                        child,
                        job,
                        address: format!("ws://127.0.0.1:{port}{}", path.trim()),
                    });
                }
            }
        }
        if child.try_wait().ok().flatten().is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    if !job.is_null() {
        unsafe {
            CloseHandle(job);
        }
    }
    Err("Background Chrome did not start in time.".to_owned())
}

pub fn open_login() -> Result<(), String> {
    let profile = ensure_profile()?;
    if cleanup_stale_headless() {
        thread::sleep(Duration::from_millis(200));
    }
    let chrome = find_chrome().ok_or_else(|| {
        "Chrome was not found. Install Google Chrome or run PatreonDownloader once.".to_owned()
    })?;
    let mut command = Command::new(chrome);
    command
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--start-maximized")
        .arg("--new-window")
        .arg("https://www.patreon.com/login")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
        .spawn()
        .map_err(|error| format!("Could not open Chrome: {error}"))?;
    Ok(())
}

pub fn forget_login() -> Result<(), String> {
    let profile = profile_dir();
    if profile.exists() {
        fs::remove_dir_all(&profile)
            .map_err(|error| format!("Could not clear the saved sign-in: {error}"))?;
    }
    Ok(())
}

const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const SQLITE_OPEN_READONLY: c_int = 1;

type SqliteHandle = *mut c_void;
type SqliteStatement = *mut c_void;
type FnSqliteOpen =
    unsafe extern "system" fn(*const c_char, *mut SqliteHandle, c_int, *const c_char) -> c_int;
type FnSqlitePrepare = unsafe extern "system" fn(
    SqliteHandle,
    *const c_char,
    c_int,
    *mut SqliteStatement,
    *mut *const c_char,
) -> c_int;
type FnSqliteStep = unsafe extern "system" fn(SqliteStatement) -> c_int;
type FnSqliteColumnInt = unsafe extern "system" fn(SqliteStatement, c_int) -> c_int;
type FnSqliteFinalize = unsafe extern "system" fn(SqliteStatement) -> c_int;
type FnSqliteClose = unsafe extern "system" fn(SqliteHandle) -> c_int;

struct SqliteLibrary {
    module: *mut c_void,
    open: FnSqliteOpen,
    prepare: FnSqlitePrepare,
    step: FnSqliteStep,
    column_int: FnSqliteColumnInt,
    finalize: FnSqliteFinalize,
    close: FnSqliteClose,
}

impl SqliteLibrary {
    fn load() -> Option<Self> {
        let name: Vec<u16> = "winsqlite3.dll"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let module = unsafe { LoadLibraryW(name.as_ptr()) };
        if module.is_null() {
            return None;
        }
        unsafe {
            let result = (|| {
                Some(Self {
                    module,
                    open: sqlite_symbol(module, b"sqlite3_open_v2\0")?,
                    prepare: sqlite_symbol(module, b"sqlite3_prepare_v2\0")?,
                    step: sqlite_symbol(module, b"sqlite3_step\0")?,
                    column_int: sqlite_symbol(module, b"sqlite3_column_int\0")?,
                    finalize: sqlite_symbol(module, b"sqlite3_finalize\0")?,
                    close: sqlite_symbol(module, b"sqlite3_close\0")?,
                })
            })();
            if result.is_none() {
                FreeLibrary(module);
            }
            result
        }
    }
}

impl Drop for SqliteLibrary {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.module);
        }
    }
}

unsafe fn sqlite_symbol<T: Copy>(module: *mut c_void, name: &[u8]) -> Option<T> {
    let procedure = unsafe { GetProcAddress(module, name.as_ptr()) }?;
    Some(unsafe { std::mem::transmute_copy(&procedure) })
}

fn cookie_database_path() -> PathBuf {
    let profile = profile_dir();
    let network = profile.join("Default").join("Network").join("Cookies");
    if network.is_file() {
        network
    } else {
        profile.join("Default").join("Cookies")
    }
}

fn chrome_time_now() -> i64 {
    let unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    (unix + 11_644_473_600) * 1_000_000
}

fn count_saved_sessions(database: &Path) -> Result<c_int, String> {
    let library =
        SqliteLibrary::load().ok_or_else(|| "winsqlite3.dll is unavailable".to_owned())?;
    let path =
        CString::new(database.to_string_lossy().as_bytes()).map_err(|error| error.to_string())?;
    let mut handle: SqliteHandle = std::ptr::null_mut();
    let code = unsafe {
        (library.open)(
            path.as_ptr(),
            &mut handle,
            SQLITE_OPEN_READONLY,
            std::ptr::null(),
        )
    };
    if code != SQLITE_OK || handle.is_null() {
        if !handle.is_null() {
            unsafe {
                (library.close)(handle);
            }
        }
        return Err(format!("could not open the cookie database ({code})"));
    }

    let now = chrome_time_now();
    let query = CString::new(format!(
        "SELECT COUNT(*) FROM cookies WHERE name = 'session_id' AND host_key IN ('www.patreon.com', '.patreon.com', 'patreon.com') AND (expires_utc = 0 OR expires_utc > {now})"
    ))
    .map_err(|error| error.to_string())?;
    let mut statement: SqliteStatement = std::ptr::null_mut();
    let code = unsafe {
        (library.prepare)(
            handle,
            query.as_ptr(),
            -1,
            &mut statement,
            std::ptr::null_mut(),
        )
    };
    if code != SQLITE_OK || statement.is_null() {
        unsafe {
            (library.close)(handle);
        }
        return Err(format!("could not read the cookie database ({code})"));
    }

    let step = unsafe { (library.step)(statement) };
    let count = if step == SQLITE_ROW {
        unsafe { (library.column_int)(statement, 0) }
    } else {
        -1
    };
    unsafe {
        (library.finalize)(statement);
        (library.close)(handle);
    }
    if step == SQLITE_ROW {
        Ok(count)
    } else {
        Err(format!("could not query the cookie database ({step})"))
    }
}

fn snapshot_cookies(source: &Path) -> Result<(PathBuf, PathBuf), String> {
    let file_name = source
        .file_name()
        .ok_or_else(|| "cookie database has no file name".to_owned())?
        .to_string_lossy()
        .into_owned();
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let directory = std::env::temp_dir()
        .join("SeshatArchive")
        .join(format!("cookies-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&directory)
        .map_err(|error| format!("Could not create a cookie snapshot: {error}"))?;
    for suffix in ["", "-wal", "-shm"] {
        let from = source.with_file_name(format!("{file_name}{suffix}"));
        if from.is_file() {
            let to = directory.join(format!("{file_name}{suffix}"));
            fs::copy(&from, &to)
                .map_err(|error| format!("Could not snapshot the cookie database: {error}"))?;
        }
    }
    Ok((directory.join(file_name), directory))
}

/// Returns whether the saved Chrome profile contains a live Patreon session cookie.
/// An error means the cookie database could not be read; callers should keep their
/// previous state instead of treating it as signed out.
pub fn saved_login_state() -> Result<bool, String> {
    let path = cookie_database_path();
    if !path.is_file() {
        return Ok(false);
    }
    if let Ok(count) = count_saved_sessions(&path) {
        return Ok(count > 0);
    }
    let (snapshot, directory) = snapshot_cookies(&path)?;
    let result = count_saved_sessions(&snapshot);
    let _ = fs::remove_dir_all(directory);
    result.map(|count| count > 0)
}

pub fn start_saved_login_check() -> Receiver<Result<bool, String>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let _ = sender.send(saved_login_state());
    });
    receiver
}
