use std::ffi::{CString, c_char, c_int, c_void};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::FreeLibrary;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

pub struct BrowserSession {
    child: Child,
    pub address: String,
}

impl Drop for BrowserSession {
    fn drop(&mut self) {
        let _ = self.child.kill();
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
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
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
    None
}

fn windows_no_console(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
}

pub fn start_headless() -> Result<BrowserSession, String> {
    let profile = ensure_profile()?;
    let chrome = find_chrome().ok_or_else(|| {
        "Chrome was not found. Run PatreonDownloader once or install Google Chrome.".to_owned()
    })?;
    let port_file = profile.join("DevToolsActivePort");
    let _ = fs::remove_file(&port_file);

    let mut command = Command::new(&chrome);
    command
        .arg("--headless=new")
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

    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if let Ok(text) = fs::read_to_string(&port_file) {
            let mut lines = text.lines();
            if let (Some(port), Some(path)) = (lines.next(), lines.next()) {
                if let Ok(port) = port.trim().parse::<u16>() {
                    return Ok(BrowserSession {
                        child,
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
    Err("Background Chrome did not start in time.".to_owned())
}

pub fn open_login() -> Result<(), String> {
    let profile = ensure_profile()?;
    let chrome = find_chrome().ok_or_else(|| {
        "Chrome was not found. Install Google Chrome or run PatreonDownloader once.".to_owned()
    })?;
    let mut command = Command::new(chrome);
    command
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--new-window")
        .arg("https://www.patreon.com/login")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    windows_no_console(&mut command);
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

pub fn has_saved_login() -> bool {
    saved_login_state().unwrap_or(false)
}
