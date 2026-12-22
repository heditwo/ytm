//! Windows install and uninstall: copy the runtime files to `%LOCALAPPDATA%\\Programs\\ytm`, make a
//! Start menu shortcut that carries the AppUserModelID, and register an uninstall entry under HKCU.
#![allow(unsafe_code)]

use std::fs;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, PROPERTYKEY};
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemAlloc, CoUninitialize,
    IPersistFile,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteTreeW,
    RegSetValueExW,
};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{HSTRING, Interface, PCWSTR, PWSTR};

use super::plan::{APP_ID, DISPLAY_NAME, PUBLISHER, RUNTIME_FILES, WindowsPaths};

const INSTALL_USAGE: &str = "usage: ytm install";
const UNINSTALL_USAGE: &str = "usage: ytm uninstall [--purge]";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub(crate) fn install(args: &[String]) -> Result<String, String> {
    if let Some(extra) = args.first() {
        return Err(format!("{INSTALL_USAGE} (unexpected argument \"{extra}\")"));
    }
    let paths = WindowsPaths::from_env()?;
    let exe = std::env::current_exe().map_err(|err| format!("cannot find ytm.exe: {err}"))?;
    install_at(&paths, &exe)?;
    Ok(format!("Installed {DISPLAY_NAME} in {}. Open it from the Start menu.", paths.install_dir.display()))
}

pub(crate) fn uninstall(args: &[String]) -> Result<String, String> {
    let mut purge = false;
    for arg in args {
        match arg.as_str() {
            "--purge" => purge = true,
            other => return Err(format!("{UNINSTALL_USAGE} (unexpected argument \"{other}\")")),
        }
    }
    let paths = WindowsPaths::from_env()?;
    let current_exe = std::env::current_exe().ok();
    remove_shortcut(&paths)?;
    remove_uninstall_entry(&paths)?;
    let deferred = remove_install_dir(&paths, current_exe.as_deref())?;
    if purge {
        remove_dir_if_exists(&paths.data_dir)?;
    }
    Ok(match (purge, deferred) {
        (true, true) => "Uninstalled ytm and removed your data. The install folder is removed in a few seconds.".into(),
        (false, true) => "Uninstalled ytm. Your data is kept. The install folder is removed in a few seconds.".into(),
        (true, false) => "Uninstalled ytm and removed your data.".into(),
        (false, false) => "Uninstalled ytm. Your data is kept.".into(),
    })
}

fn install_at(paths: &WindowsPaths, current_exe: &Path) -> Result<(), String> {
    let source_dir = current_exe.parent().ok_or_else(|| format!("{} has no parent folder", current_exe.display()))?;
    let mut missing = Vec::new();
    for name in RUNTIME_FILES {
        let source = runtime_source(name, source_dir, current_exe);
        if !source.is_file() {
            missing.push(name);
        }
    }
    if !missing.is_empty() {
        return Err(format!("cannot install: {} not found in {}", missing.join(", "), source_dir.display()));
    }

    fs::create_dir_all(&paths.install_dir)
        .map_err(|err| format!("cannot create {}: {err}", paths.install_dir.display()))?;
    for name in RUNTIME_FILES {
        let source = runtime_source(name, source_dir, current_exe);
        let dest = paths.install_dir.join(name);
        if same_file(&source, &dest) {
            continue;
        }
        fs::copy(&source, &dest)
            .map_err(|err| format!("cannot copy {} to {}: {err}", source.display(), dest.display()))?;
    }
    let _com = Com::init()?;
    create_shortcut(paths)?;
    write_uninstall_entry(paths)?;
    Ok(())
}

fn runtime_source(name: &str, source_dir: &Path, current_exe: &Path) -> PathBuf {
    if name == "ytm.exe" { current_exe.to_path_buf() } else { source_dir.join(name) }
}

fn create_shortcut(paths: &WindowsPaths) -> Result<(), String> {
    let parent = paths.shortcut.parent().ok_or_else(|| format!("{} has no parent folder", paths.shortcut.display()))?;
    fs::create_dir_all(parent).map_err(|err| format!("cannot create {}: {err}", parent.display()))?;

    let link: IShellLinkW =
        unsafe { CoCreateInstance(&ShellLink, None::<&windows::core::IUnknown>, CLSCTX_INPROC_SERVER) }
            .map_err(|err| format!("CoCreateInstance(ShellLink): {err}"))?;
    let target = HSTRING::from(paths.exe.as_path());
    let working_dir = HSTRING::from(paths.install_dir.as_path());
    let description = HSTRING::from(DISPLAY_NAME);
    unsafe {
        link.SetPath(&target).map_err(|err| format!("IShellLinkW::SetPath: {err}"))?;
        link.SetWorkingDirectory(&working_dir).map_err(|err| format!("IShellLinkW::SetWorkingDirectory: {err}"))?;
        link.SetDescription(&description).map_err(|err| format!("IShellLinkW::SetDescription: {err}"))?;
        link.SetIconLocation(&target, 0).map_err(|err| format!("IShellLinkW::SetIconLocation: {err}"))?;
    }
    let store: IPropertyStore = link.cast().map_err(|err| format!("IShellLinkW -> IPropertyStore: {err}"))?;
    set_property_string(&store, &PKEY_AppUserModel_ID, APP_ID)?;
    unsafe { store.Commit() }.map_err(|err| format!("IPropertyStore::Commit: {err}"))?;
    let file: IPersistFile = link.cast().map_err(|err| format!("IShellLinkW -> IPersistFile: {err}"))?;
    let shortcut = HSTRING::from(paths.shortcut.as_path());
    unsafe { file.Save(&shortcut, true) }.map_err(|err| format!("IPersistFile::Save: {err}"))?;
    Ok(())
}

fn set_property_string(store: &IPropertyStore, key: &PROPERTYKEY, value: &str) -> Result<(), String> {
    let wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    // PROPVARIANT's Drop calls PropVariantClear, which frees the string with CoTaskMemFree.
    let ptr = unsafe { CoTaskMemAlloc(wide.len() * std::mem::size_of::<u16>()) } as *mut u16;
    if ptr.is_null() {
        return Err("cannot allocate memory for the shortcut property".into());
    }
    unsafe { std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len()) };
    let propvar = PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_LPWSTR,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: PROPVARIANT_0_0_0 { pwszVal: PWSTR(ptr) },
            }),
        },
    };
    unsafe { store.SetValue(key, &propvar) }.map_err(|err| format!("IPropertyStore::SetValue: {err}"))
}

fn write_uninstall_entry(paths: &WindowsPaths) -> Result<(), String> {
    let subkey = HSTRING::from(paths.registry_key.as_str());
    let mut key = HKEY(std::ptr::null_mut());
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &subkey,
            Some(0),
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(format!("cannot create HKCU\\{}: {:?} (0x{:08X})", paths.registry_key, status, status.0));
    }
    let key = RegKey(key);
    let install_location = paths.install_dir.display().to_string();
    let entries = [
        ("DisplayName", DISPLAY_NAME.to_owned()),
        ("DisplayIcon", paths.display_icon()),
        ("UninstallString", paths.uninstall_string()),
        ("InstallLocation", install_location),
        ("Publisher", PUBLISHER.to_owned()),
        ("DisplayVersion", paths.version.clone()),
    ];
    for (name, value) in entries {
        set_reg_string(key.0, name, &value)?;
    }
    Ok(())
}

fn set_reg_string(key: HKEY, name: &str, value: &str) -> Result<(), String> {
    let wide_name = HSTRING::from(name);
    let bytes = wide_bytes(value);
    let status = unsafe { RegSetValueExW(key, &wide_name, None, REG_SZ, Some(&bytes)) };
    if status != ERROR_SUCCESS {
        return Err(format!("cannot set registry value {name}: {:?} (0x{:08X})", status, status.0));
    }
    Ok(())
}

fn wide_bytes(value: &str) -> Vec<u8> {
    let units: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    let mut bytes = Vec::with_capacity(units.len() * 2);
    for unit in units {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

fn remove_uninstall_entry(paths: &WindowsPaths) -> Result<(), String> {
    let subkey = HSTRING::from(paths.registry_key.as_str());
    let status = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &subkey) };
    if status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND {
        Ok(())
    } else {
        Err(format!("cannot remove HKCU\\{}: {:?} (0x{:08X})", paths.registry_key, status, status.0))
    }
}

fn remove_shortcut(paths: &WindowsPaths) -> Result<(), String> {
    match fs::remove_file(&paths.shortcut) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("cannot remove {}: {err}", paths.shortcut.display())),
    }
}

/// Removes the install folder. When uninstall runs from the installed executable, the executable
/// itself is locked, so a detached command removes the folder after this process exits.
fn remove_install_dir(paths: &WindowsPaths, current_exe: Option<&Path>) -> Result<bool, String> {
    if !paths.install_dir.exists() {
        return Ok(false);
    }
    let install_dir = fs::canonicalize(&paths.install_dir).unwrap_or_else(|_| paths.install_dir.clone());
    let running_exe = current_exe.and_then(|exe| fs::canonicalize(exe).ok());
    let running_from_install =
        running_exe.as_deref().and_then(Path::parent).is_some_and(|parent| parent == install_dir);

    if !running_from_install {
        fs::remove_dir_all(&paths.install_dir)
            .map_err(|err| format!("cannot remove {}: {err}", paths.install_dir.display()))?;
        return Ok(false);
    }

    if let Ok(entries) = fs::read_dir(&paths.install_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let canonical = fs::canonicalize(&path).ok();
            if canonical.is_some() && canonical == running_exe {
                continue;
            }
            if path.is_dir() {
                let _ = fs::remove_dir_all(&path);
            } else {
                let _ = fs::remove_file(&path);
            }
        }
    }
    schedule_rmdir(&paths.install_dir)?;
    Ok(true)
}

fn schedule_rmdir(dir: &Path) -> Result<(), String> {
    Command::new("cmd.exe")
        .raw_arg(format!("/C {}", super::plan::delayed_rmdir_command(dir)))
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("cannot schedule removal of {}: {err}", dir.display()))
}

fn remove_dir_if_exists(path: &Path) -> Result<(), String> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("cannot remove {}: {err}", path.display())),
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

struct RegKey(HKEY);

impl Drop for RegKey {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

struct Com;

impl Com {
    fn init() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        hr.ok().map_err(|err| format!("CoInitializeEx: {err}"))?;
        Ok(Self)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}
