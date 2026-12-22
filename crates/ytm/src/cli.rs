//! `ytm login` and `ytm logout`, for signing in from a terminal.

#![allow(clippy::print_stdout)]

use ytm_core::{Client, Error, Result};

const USAGE: &str = "Usage:
  ytm                       Start the app
  ytm login                 Sign in with Google in a browser window
  ytm login <cookies.txt>   Sign in with a Netscape cookies.txt file
  ytm logout                Sign out and forget the session
  ytm install               Add ytm to the Start menu or app launcher
  ytm uninstall [--purge]   Remove ytm, and with --purge your data";

/// Runs a subcommand if the arguments name one, and returns its exit code. `None` means start
/// the app.
pub(crate) fn run(args: &[String]) -> Option<i32> {
    let result: std::result::Result<String, String> = match args.first()?.as_str() {
        "login" => login(&args[1..]).map_err(|err| err.to_string()),
        "logout" => Client::open()
            .and_then(|client| client.sign_out())
            .map(|()| "Signed out.".into())
            .map_err(|err| err.to_string()),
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

fn login(args: &[String]) -> Result<String> {
    let client = Client::open()?;
    match args {
        [] => {
            println!("Sign in with Google in the window that opens.");
            client.sign_in_with_window()?;
        }
        [path] if !path.starts_with('-') => client.sign_in_with_cookies_txt(&std::fs::read_to_string(path)?)?,
        _ => return Err(Error::SignIn(USAGE.into())),
    }
    Ok("Signed in. Start ytm to see your liked songs.".into())
}
