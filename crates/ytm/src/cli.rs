//! CLI subcommands.

#![allow(clippy::print_stdout)]

use std::io::Write;

use ytm_core::{Client, Error, InstallMode, Result, Updates, current_version, install_mode};

const USAGE: &str = "Usage:
  ytm                       Start ytm
  ytm login [cookies.txt]   Sign in with a browser, or with a cookies.txt file
  ytm logout                Sign out
  ytm update                Install the latest release
  ytm install               Add ytm to the Start menu or app launcher
  ytm uninstall [--purge]   Remove ytm; --purge also removes your data";

/// Runs a subcommand and returns its exit code; `None` starts the app.
pub(crate) fn run(args: &[String]) -> Option<i32> {
    ytm_core::cleanup_old_files();
    let result: std::result::Result<String, String> = match args.first()?.as_str() {
        "login" => login(&args[1..]).map_err(|err| err.to_string()),
        "logout" => Client::open()
            .and_then(|client| client.sign_out())
            .map(|()| "Signed out.".into())
            .map_err(|err| err.to_string()),
        "update" => update(&args[1..]).map_err(|err| err.to_string()),
        "install" => crate::install::install(&args[1..]),
        "uninstall" => crate::install::uninstall(&args[1..]),
        "help" | "--help" | "-h" => Ok(USAGE.into()),
        _ => return None,
    };
    Some(match result {
        Ok(message) => {
            println!("{message}");
            0
        }
        Err(err) => {
            eprintln!("ytm: {err}");
            1
        }
    })
}

fn update(args: &[String]) -> Result<String> {
    if let Some(extra) = args.first() {
        return Err(Error::Update(format!("usage: ytm update (unexpected argument \"{extra}\")")));
    }
    let updates = Updates::new();
    let Some(release) = updates.check()? else {
        return Ok(format!("ytm {} is up to date.", current_version()));
    };
    if install_mode() == InstallMode::NotifyOnly {
        return Ok(format!("Update {} available: {}", release.version, release.notes_url));
    }
    println!("Updating ytm {} to {}…", current_version(), release.version);
    let mut last_percent = u64::MAX;
    let result = updates.download_and_install(&release, |done, total| {
        if let Some(total) = total.filter(|total| *total > 0) {
            let percent = (done * 100 / total).min(100);
            if percent != last_percent {
                last_percent = percent;
                print!("\rDownloading {percent}%");
                let _ = std::io::stdout().flush();
            }
        }
    });
    println!();
    result?;
    Ok(format!("Update {} installed. Restart ytm.", release.version))
}

fn login(args: &[String]) -> Result<String> {
    let client = Client::open()?;
    match args {
        [] => {
            println!("Sign in with Google in the browser window.");
            client.sign_in_with_window()?;
        }
        [path] if !path.starts_with('-') => client.sign_in_with_cookies_txt(&std::fs::read_to_string(path)?)?,
        _ => return Err(Error::SignIn("usage: ytm login [cookies.txt]".into())),
    }
    Ok("Signed in.".into())
}
