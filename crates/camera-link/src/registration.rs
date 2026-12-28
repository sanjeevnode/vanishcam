//! Telling Windows where the camera part lives.
//!
//! A camera source has to be registered for the whole machine
//! (`HKEY_LOCAL_MACHINE`), because the camera service that loads it does not
//! run as the user. Writing there needs administrator rights.

use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegGetValueW, RegSetValueExW, HKEY,
    HKEY_LOCAL_MACHINE, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ,
};

use crate::{CAMERA_NAME, CLSID};

fn class_key() -> String {
    format!("SOFTWARE\\Classes\\CLSID\\{CLSID}")
}

fn server_key() -> String {
    format!("{}\\InprocServer32", class_key())
}

fn create_key(path: &str) -> Result<HKEY> {
    let path = HSTRING::from(path);
    let mut key = HKEY::default();
    unsafe {
        RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            &path,
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        )
        .ok()?
    };
    Ok(key)
}

fn set_string(key: HKEY, name: PCWSTR, value: &str) -> Result<()> {
    let wide: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
    let bytes = unsafe { core::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2) };
    unsafe { RegSetValueExW(key, name, None, REG_SZ, Some(bytes)).ok() }
}

/// Registers the camera part at `dll_path`. Needs administrator rights.
pub fn register(dll_path: &str) -> Result<()> {
    let class = create_key(&class_key())?;
    let named = set_string(
        class,
        PCWSTR::null(),
        &format!("{CAMERA_NAME} camera source"),
    );
    unsafe {
        let _ = RegCloseKey(class);
    }
    named?;

    let server = create_key(&server_key())?;
    let result = set_string(server, PCWSTR::null(), dll_path)
        .and_then(|()| set_string(server, w!("ThreadingModel"), "Both"));
    unsafe {
        let _ = RegCloseKey(server);
    }
    result
}

/// Removes the registration. Succeeds if it was not there. Needs
/// administrator rights.
pub fn unregister() -> Result<()> {
    let status = unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, &HSTRING::from(class_key())) };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    status.ok()
}

/// Where the registered camera part is, if it is registered. Anyone may ask.
pub fn registered_path() -> Option<String> {
    let key = HSTRING::from(server_key());
    let mut buffer = vec![0u16; 1024];
    let mut bytes = (buffer.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &key,
            PCWSTR::null(),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status.is_err() {
        return None;
    }
    let length = (bytes as usize / 2).min(buffer.len());
    let text = String::from_utf16_lossy(&buffer[..length]);
    let text = text.trim_end_matches('\0');
    (!text.is_empty()).then(|| text.to_string())
}
