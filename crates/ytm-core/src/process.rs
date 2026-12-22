use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// A command for the helper program `name`, such as yt-dlp, found by [`find`].
pub(crate) fn helper(name: &str) -> Command {
    match find(name) {
        Some(path) => helper_at(&path),
        None => helper_at(Path::new(name)),
    }
}

/// A command for a helper at a known path. On Windows it gets no console window, which would
/// otherwise flash up from a GUI app.
pub(crate) fn helper_at(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Runs a command to completion, or kills it after `timeout`. Standard input is closed, so a
/// runtime cannot wait on it.
pub(crate) fn output_with_timeout(command: &mut Command, timeout: Duration) -> std::io::Result<Output> {
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let out_reader = child.stdout.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            buf
        })
    });
    let err_reader = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            buf
        })
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(err);
            }
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("timed out after {} s", timeout.as_secs()),
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let stdout = out_reader.and_then(|reader| reader.join().ok()).unwrap_or_default();
    let stderr = err_reader.and_then(|reader| reader.join().ok()).unwrap_or_default();
    Ok(Output { status, stdout, stderr })
}

/// A helper next to ytm's executable wins over one on `PATH`, so a packaged build needs nothing
/// installed.
pub(crate) fn find(name: &str) -> Option<PathBuf> {
    bundled(name).or_else(|| on_path(name))
}

/// The helper `name` in the folder of ytm's executable.
pub(crate) fn bundled(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let path = exe.parent()?.join(executable(name));
    path.is_file().then_some(path)
}

pub(crate) fn on_path(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths).map(|dir| dir.join(executable(name))).find(|path| path.is_file())
}

fn executable(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn returns_output_before_the_timeout() {
        let mut command = Command::new("echo");
        command.arg("hello");
        let output = output_with_timeout(&mut command, Duration::from_secs(5)).unwrap();
        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "hello");
    }

    #[test]
    fn kills_a_command_that_times_out() {
        let mut command = Command::new("sleep");
        command.arg("5");
        let started = Instant::now();
        let err = output_with_timeout(&mut command, Duration::from_millis(150)).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(2), "took {:?}", started.elapsed());
    }
}
