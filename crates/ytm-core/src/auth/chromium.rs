//! Reads the YouTube cookies of a Chromium-family browser profile on Linux.
//!
//! Chromium encrypts each cookie with AES-128-CBC. The key comes from a password it keeps in the
//! Secret Service (GNOME keyring, or KWallet through its bridge): "v11" values use that password,
//! "v10" values the fixed password "peanuts". From database version 24 the plaintext starts with
//! the SHA-256 of the cookie's host, which is dropped here.

use std::path::PathBuf;
use std::process::Command;

use aes::Aes128;
use aes::cipher::{BlockDecrypt, KeyInit, generic_array::GenericArray};
use rusqlite::{Connection, OpenFlags};

use super::cookies::{Cookie, is_youtube};
use crate::{Error, Result};

struct Browser {
    name: &'static str,
    config_dir: &'static str,
    keyring_application: &'static str,
}

const BROWSERS: &[Browser] = &[
    Browser { name: "chromium", config_dir: "chromium", keyring_application: "chromium" },
    Browser { name: "chrome", config_dir: "google-chrome", keyring_application: "chrome" },
    Browser { name: "brave", config_dir: "BraveSoftware/Brave-Browser", keyring_application: "brave" },
    Browser { name: "edge", config_dir: "microsoft-edge", keyring_application: "chromium" },
];

const HOST_HASH_LEN: usize = 32;
const HOST_HASH_SINCE_DB_VERSION: i64 = 24;
/// Chromium counts time from 1601-01-01.
const UNIX_EPOCH_IN_CHROMIUM_SECONDS: i64 = 11_644_473_600;

/// `spec` is a browser name with an optional profile, as yt-dlp takes it: `chromium`,
/// `chrome:Profile 1`.
pub(super) fn youtube_cookies(spec: &str) -> Result<Vec<Cookie>> {
    let (name, profile) = spec.split_once(':').unwrap_or((spec, "Default"));
    let browser = BROWSERS.iter().find(|b| b.name == name).ok_or_else(|| {
        let names: Vec<_> = BROWSERS.iter().map(|b| b.name).collect();
        Error::SignIn(format!("unknown browser {name}; use one of {}", names.join(", ")))
    })?;
    // immutable=1 reads the database while the browser holds it open, without taking a lock.
    let db = Connection::open_with_flags(
        format!("file:{}?immutable=1", cookie_db(browser, profile)?.display()),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    let db_version: i64 = db
        .query_row("SELECT value FROM meta WHERE key = 'version'", [], |row| row.get::<_, String>(0))?
        .parse()
        .unwrap_or(0);
    let v11_key = derive_key(&keyring_password(browser)?);
    let v10_key = derive_key(b"peanuts");

    let mut stmt = db.prepare(
        "SELECT host_key, path, is_secure, expires_utc, name, value, encrypted_value
         FROM cookies WHERE host_key LIKE '%youtube.com'",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, bool>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, Vec<u8>>(6)?,
        ))
    })?;
    let mut cookies = Vec::new();
    for row in rows {
        let (domain, path, secure, expires_utc, name, plain, encrypted) = row?;
        if !is_youtube(&domain) {
            continue;
        }
        let value = match encrypted.split_at_checked(3) {
            None => plain,
            Some((b"v11", data)) => decrypt(&v11_key, data, db_version)?,
            Some((b"v10", data)) => decrypt(&v10_key, data, db_version)?,
            Some(_) => return Err(Error::SignIn(format!("cookie {name} uses an unknown encryption"))),
        };
        cookies.push(Cookie { domain, path, secure, expires: chromium_time_to_unix(expires_utc), name, value });
    }
    Ok(cookies)
}

fn cookie_db(browser: &Browser, profile: &str) -> Result<PathBuf> {
    let dir = dirs::config_dir().ok_or(Error::NoDirectory("config"))?.join(browser.config_dir).join(profile);
    [dir.join("Network/Cookies"), dir.join("Cookies")]
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| Error::SignIn(format!("no {} profile named {profile}", browser.name)))
}

fn keyring_password(browser: &Browser) -> Result<Vec<u8>> {
    let output = Command::new("secret-tool").args(["lookup", "application", browser.keyring_application]).output()?;
    let password = output.stdout.trim_ascii().to_vec();
    if password.is_empty() {
        return Err(Error::SignIn(format!("the keyring has no password for {}; is it unlocked?", browser.name)));
    }
    Ok(password)
}

fn derive_key(password: &[u8]) -> [u8; 16] {
    let mut key = [0; 16];
    pbkdf2::pbkdf2_hmac::<sha1::Sha1>(password, b"saltysalt", 1, &mut key);
    key
}

fn decrypt(key: &[u8; 16], data: &[u8], db_version: i64) -> Result<String> {
    let wrong_key = || Error::SignIn("could not decrypt the browser's cookies; wrong keyring password?".into());
    let (blocks, rest) = data.as_chunks::<16>();
    if blocks.is_empty() || !rest.is_empty() {
        return Err(wrong_key());
    }
    let cipher = Aes128::new(GenericArray::from_slice(key));
    // Chromium's IV is sixteen spaces.
    let mut previous = [b' '; 16];
    let mut plain = Vec::with_capacity(data.len());
    for chunk in blocks {
        let mut block = GenericArray::clone_from_slice(chunk);
        cipher.decrypt_block(&mut block);
        plain.extend(block.iter().zip(previous).map(|(b, p)| b ^ p));
        previous = *chunk;
    }
    let pad = usize::from(*plain.last().unwrap_or(&0));
    if pad == 0 || pad > 16 || pad > plain.len() {
        return Err(wrong_key());
    }
    plain.truncate(plain.len() - pad);
    if db_version >= HOST_HASH_SINCE_DB_VERSION {
        plain.drain(..HOST_HASH_LEN.min(plain.len()));
    }
    String::from_utf8(plain).map_err(|_| wrong_key())
}

fn chromium_time_to_unix(micros: i64) -> i64 {
    if micros == 0 { 0 } else { (micros / 1_000_000 - UNIX_EPOCH_IN_CHROMIUM_SECONDS).max(0) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes::cipher::BlockEncrypt;

    fn encrypt(key: &[u8; 16], plain: &[u8]) -> Vec<u8> {
        let cipher = Aes128::new(GenericArray::from_slice(key));
        let pad = 16 - plain.len() % 16;
        let mut data = plain.to_vec();
        data.extend(std::iter::repeat_n(pad as u8, pad));
        let mut previous = [b' '; 16];
        let mut out = Vec::new();
        for chunk in data.as_chunks::<16>().0 {
            let mut block = GenericArray::clone_from_slice(chunk);
            block.iter_mut().zip(previous).for_each(|(b, p)| *b ^= p);
            cipher.encrypt_block(&mut block);
            previous.copy_from_slice(&block);
            out.extend_from_slice(&block);
        }
        out
    }

    #[test]
    fn decrypts_chromium_cookie_values() {
        let key = derive_key(b"peanuts");
        let mut plain = vec![7; HOST_HASH_LEN];
        plain.extend_from_slice(b"a cookie value longer than one block");
        let data = encrypt(&key, &plain);
        assert_eq!(decrypt(&key, &data, 24).unwrap(), "a cookie value longer than one block");
        assert!(decrypt(&derive_key(b"wrong"), &data, 24).is_err());
    }

    #[test]
    fn converts_chromium_times() {
        assert_eq!(chromium_time_to_unix(0), 0);
        assert_eq!(chromium_time_to_unix(13_400_000_000_000_000), 1_755_526_400);
    }
}
