//! Small, one-time read of device and Windows labels for the app header.

#[cfg(windows)]
pub fn detect() -> (String, String) {
    use windows::core::w;

    fn value(key: windows::core::PCWSTR, name: windows::core::PCWSTR) -> Option<String> {
        use windows::Win32::Foundation::ERROR_SUCCESS;
        use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};

        let mut bytes = 0u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key,
                name,
                RRF_RT_REG_SZ,
                None,
                None,
                Some(&mut bytes),
            )
        };
        if status != ERROR_SUCCESS || bytes < 2 {
            return None;
        }
        let mut text = vec![0u16; bytes.div_ceil(2) as usize];
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key,
                name,
                RRF_RT_REG_SZ,
                None,
                Some(text.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let value = String::from_utf16_lossy(&text)
            .trim_end_matches('\0')
            .trim()
            .to_string();
        (!value.is_empty()).then_some(value)
    }

    let model = value(
        w!("HARDWARE\\DESCRIPTION\\System\\BIOS"),
        w!("SystemProductName"),
    )
    .filter(|name| !name.eq_ignore_ascii_case("system product name"))
    .or_else(|| std::env::var("COMPUTERNAME").ok())
    .unwrap_or_else(|| "This device".to_string());

    let key = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
    let mut name = value(key, w!("ProductName")).unwrap_or_else(|| "Windows".to_string());
    let build = value(key, w!("CurrentBuildNumber")).and_then(|build| build.parse::<u32>().ok());
    if build.is_some_and(|build| build >= 22_000) {
        name = name.replacen("Windows 10", "Windows 11", 1);
    }
    let version = value(key, w!("DisplayVersion"));
    let windows = version.map_or(name.clone(), |version| format!("{name} · {version}"));

    (model, windows)
}

#[cfg(not(windows))]
pub fn detect() -> (String, String) {
    ("This device".to_string(), std::env::consts::OS.to_string())
}
