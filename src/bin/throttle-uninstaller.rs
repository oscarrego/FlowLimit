#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use windows::Win32::Foundation::{ERROR_SUCCESS, HKEY};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ, REG_VALUE_TYPE, RegCloseKey,
    RegOpenKeyExW, RegQueryValueExW,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW, SW_SHOWNORMAL};
use windows::core::{PCWSTR, w};

const UNINSTALL_REGISTRY_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{0B9DE0B5-4491-41F5-BD53-5BBCA4B80034}_is1";

fn main() {
    let Some(uninstaller) = registered_uninstaller() else {
        show_error("Throttle is not installed, or its uninstaller entry is missing.");
        return;
    };

    let uninstaller: Vec<u16> = uninstaller.encode_utf16().chain(Some(0)).collect();
    let arguments: Vec<u16> = "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("runas"),
            PCWSTR(uninstaller.as_ptr()),
            PCWSTR(arguments.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as isize <= 32 {
        show_error("Windows could not start the Throttle uninstaller.");
    }
}

fn registered_uninstaller() -> Option<String> {
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        if let Some(path) = read_uninstall_string(root) {
            return Some(path);
        }
    }
    None
}

fn read_uninstall_string(root: HKEY) -> Option<String> {
    let key_name: Vec<u16> = UNINSTALL_REGISTRY_KEY
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let value_name: Vec<u16> = "UninstallString".encode_utf16().chain(Some(0)).collect();
    let mut key = HKEY(std::ptr::null_mut());

    unsafe {
        if RegOpenKeyExW(
            root,
            PCWSTR(key_name.as_ptr()),
            None,
            KEY_READ,
            &mut key as *mut HKEY,
        ) != ERROR_SUCCESS
        {
            return None;
        }

        let mut value_type = REG_VALUE_TYPE::default();
        let mut byte_count = 0u32;
        let size_result = RegQueryValueExW(
            key,
            PCWSTR(value_name.as_ptr()),
            None,
            Some(&mut value_type as *mut REG_VALUE_TYPE),
            None,
            Some(&mut byte_count as *mut u32),
        );
        if size_result != ERROR_SUCCESS || value_type != REG_SZ || byte_count < 2 {
            let _ = RegCloseKey(key);
            return None;
        }

        let mut bytes = vec![0u8; byte_count as usize];
        let read_result = RegQueryValueExW(
            key,
            PCWSTR(value_name.as_ptr()),
            None,
            Some(&mut value_type as *mut REG_VALUE_TYPE),
            Some(bytes.as_mut_ptr()),
            Some(&mut byte_count as *mut u32),
        );
        let _ = RegCloseKey(key);
        if read_result != ERROR_SUCCESS || byte_count < 2 {
            return None;
        }

        let units =
            std::slice::from_raw_parts(bytes.as_ptr().cast::<u16>(), byte_count as usize / 2);
        let end = units
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(units.len());
        let command = String::from_utf16_lossy(&units[..end]);
        Some(uninstaller_path(&command))
    }
}

fn uninstaller_path(command: &str) -> String {
    let command = command.trim();
    if let Some(quoted) = command.strip_prefix('"') {
        quoted
            .split_once('"')
            .map(|(path, _)| path.to_string())
            .unwrap_or_else(|| command.trim_matches('"').to_string())
    } else {
        command
            .split_once(" /")
            .map(|(path, _)| path.to_string())
            .unwrap_or_else(|| command.to_string())
    }
}

fn show_error(message: &str) {
    let message: Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(message.as_ptr()),
            w!("Throttle Uninstaller"),
            MB_OK | MB_ICONERROR,
        );
    }
}
