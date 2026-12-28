use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ,
};

const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const APP_VALUE_NAME: &str = "BrightTray";

fn to_wide(text: &str) -> Vec<u16> {
    OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub fn is_enabled() -> bool {
    let subkey = to_wide(RUN_SUBKEY);
    let value_name = to_wide(APP_VALUE_NAME);
    let mut hkey: HKEY = std::ptr::null_mut();

    let open_res = unsafe {
        RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey)
    };
    if open_res != ERROR_SUCCESS {
        return false;
    }

    let query_res = unsafe {
        RegQueryValueExW(
            hkey,
            value_name.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    unsafe { RegCloseKey(hkey) };
    query_res == ERROR_SUCCESS
}

pub fn set_enabled(enable: bool) -> bool {
    let subkey = to_wide(RUN_SUBKEY);
    let value_name = to_wide(APP_VALUE_NAME);
    let mut hkey: HKEY = std::ptr::null_mut();

    let open_res = unsafe {
        RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_WRITE, &mut hkey)
    };
    if open_res != ERROR_SUCCESS {
        return false;
    }

    let result = if enable {
        write_exe_path(hkey, &value_name)
    } else {
        unsafe { RegDeleteValueW(hkey, value_name.as_ptr()) == ERROR_SUCCESS }
    };
    unsafe { RegCloseKey(hkey) };
    result
}

fn write_exe_path(hkey: HKEY, value_name: &[u16]) -> bool {
    let Ok(exe_path) = std::env::current_exe() else {
        return false;
    };
    let quoted = format!("\"{}\"", exe_path.display());
    let wide = to_wide(&quoted);
    let byte_len = (wide.len() * std::mem::size_of::<u16>()) as u32;

    unsafe {
        RegSetValueExW(
            hkey,
            value_name.as_ptr(),
            0,
            REG_SZ,
            wide.as_ptr() as *const u8,
            byte_len,
        ) == ERROR_SUCCESS
    }
}
