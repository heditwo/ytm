//! Process diagnostics in `<data dir>/ytm.log`.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const LOG_NAME: &str = "ytm.log";
const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;

static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

pub(crate) fn path() -> Option<PathBuf> {
    dirs::data_local_dir().map(|dir| dir.join("ytm").join(LOG_NAME))
}

pub(crate) fn init() {
    let Some(path) = path() else { return };
    let _ = LOG_PATH.set(path.clone());
    install_panic_hook();
    match prepare(&path) {
        Ok(file) => {
            if let Err(err) = redirect(file) {
                eprintln!("ytm: couldn't redirect diagnostics to {}: {err}", path.display());
            }
        }
        Err(err) => eprintln!("ytm: couldn't open log {}: {err}", path.display()),
    }
}

fn prepare(path: &Path) -> io::Result<File> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
    }
    rotate_if_needed(path, MAX_LOG_BYTES)?;
    let mut file = open_append(path)?;
    let header = format!(
        "--- ytm {} started {}, {} {} (pid {}) ---\n",
        env!("CARGO_PKG_VERSION"),
        local_timestamp(),
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::process::id(),
    );
    file.write_all(header.as_bytes())?;
    Ok(file)
}

fn open_append(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

fn rotate_if_needed(path: &Path, max_bytes: u64) -> io::Result<()> {
    let len = match fs::metadata(path) {
        Ok(meta) => meta.len(),
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    if len <= max_bytes {
        return Ok(());
    }
    let rotated = path.with_extension("log.1");
    match fs::remove_file(&rotated) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    fs::rename(path, rotated)
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("non-string panic payload");
        let location = info
            .location()
            .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()))
            .unwrap_or_else(|| "unknown location".into());
        let name = std::thread::current().name().unwrap_or("unnamed").to_owned();
        let block = format!(
            "--- panic in thread '{name}' at {location}: {message}\n{}\n--- end panic ---\n",
            std::backtrace::Backtrace::force_capture(),
        );
        if let Some(path) = LOG_PATH.get()
            && let Ok(mut file) = open_append(path)
        {
            let _ = file.write_all(block.as_bytes());
        }
        previous(info);
    }));
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn redirect(file: File) -> io::Result<()> {
    use std::io::IsTerminal;
    use std::os::fd::AsRawFd;
    if io::stderr().is_terminal() {
        return Ok(());
    }
    // SAFETY: `file` owns a valid descriptor open for appending; dup2 replaces fd 2.
    let result = unsafe { libc::dup2(file.as_raw_fd(), libc::STDERR_FILENO) };
    if result < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn redirect(file: File) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, SetStdHandle};

    // SAFETY: GetStdHandle has no preconditions; invalid handles are ignored.
    let original: HANDLE = unsafe { GetStdHandle(STD_ERROR_HANDLE) };
    if !original.is_null() && original != INVALID_HANDLE_VALUE && tee_to_stderr(&file, original).is_ok() {
        std::mem::forget(file);
        return Ok(());
    }
    let handle = file.as_raw_handle();
    // SAFETY: `handle` stays open because `file` is leaked below.
    let ok = unsafe { SetStdHandle(STD_ERROR_HANDLE, handle) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    std::mem::forget(file);
    Ok(())
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn tee_to_stderr(file: &File, original: windows_sys::Win32::Foundation::HANDLE) -> io::Result<()> {
    use std::io::Read;
    use std::mem::ManuallyDrop;
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use windows_sys::Win32::System::Console::{STD_ERROR_HANDLE, SetStdHandle};

    let mut log = file.try_clone()?;
    let (mut reader, writer) = io::pipe()?;
    // SAFETY: the standard handle stays owned by the process; ManuallyDrop avoids closing it.
    let mut console = Some(unsafe { ManuallyDrop::new(File::from_raw_handle(original)) });
    std::thread::Builder::new().name("ytm-log".into()).spawn(move || {
        let mut buf = [0u8; 4096];
        loop {
            let n = match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            let _ = log.write_all(&buf[..n]);
            if let Some(console) = &mut console {
                let _ = (**console).write_all(&buf[..n]);
            }
        }
    })?;
    let handle = writer.as_raw_handle();
    // SAFETY: the writer is leaked below so the handle remains valid for the process lifetime.
    let ok = unsafe { SetStdHandle(STD_ERROR_HANDLE, handle) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    std::mem::forget(writer);
    Ok(())
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn local_timestamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as libc::time_t)
        .unwrap_or_default();
    // SAFETY: zeroed tm is valid for localtime_r, which writes into it.
    let mut tm = unsafe { std::mem::zeroed::<libc::tm>() };
    // SAFETY: both pointers are valid for the duration of the call.
    let ok = unsafe { libc::localtime_r(&secs, &mut tm) };
    if ok.is_null() {
        return format!("{secs}");
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn local_timestamp() -> String {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: GetLocalTime writes all fields of SYSTEMTIME.
    let mut time = unsafe { std::mem::zeroed::<SYSTEMTIME>() };
    // SAFETY: `time` is a valid writable pointer.
    unsafe { GetLocalTime(&mut time) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        time.wYear, time.wMonth, time.wDay, time.wHour, time.wMinute, time.wSecond
    )
}

#[cfg(not(any(unix, windows)))]
fn local_timestamp() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs().to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_log(name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("ytm-log-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(LOG_NAME);
        (dir, path)
    }

    #[test]
    fn rotates_only_when_over_limit_and_keeps_one_backup() {
        let (dir, path) = temp_log("rotate");
        fs::write(&path, b"small").unwrap();
        rotate_if_needed(&path, 10).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"small");
        assert!(!dir.join("ytm.log.1").exists());

        fs::write(&path, b"0123456789").unwrap();
        rotate_if_needed(&path, 10).unwrap();
        assert!(path.exists());

        fs::write(&path, b"01234567890").unwrap();
        rotate_if_needed(&path, 10).unwrap();
        assert!(!path.exists());
        assert_eq!(fs::read(dir.join("ytm.log.1")).unwrap(), b"01234567890");

        fs::write(&path, b"new generation over limit").unwrap();
        rotate_if_needed(&path, 10).unwrap();
        assert!(!path.exists());
        assert_eq!(fs::read(dir.join("ytm.log.1")).unwrap(), b"new generation over limit");
        assert!(!dir.join("ytm.log.2").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
