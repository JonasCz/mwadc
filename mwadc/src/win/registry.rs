//! Driver settings in the registry (doc 11 §11.2): `EnableHPSyncMeter`, `InputSourceScan`,
//! `FrameDurationChangeThreshold`, ... under the service key, read once at device start.

use anyhow::{Context, Result};
use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE};
use winreg::RegKey;

use crate::say;

pub const SERVICE_KEY: &str = r"SYSTEM\CurrentControlSet\Services\ProCapture";

pub fn list(depth: usize) -> Result<()> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let key = hklm.open_subkey_with_flags(SERVICE_KEY, KEY_READ).with_context(|| format!("opening HKLM\\{SERVICE_KEY}"))?;
    walk(&key, SERVICE_KEY, depth);
    Ok(())
}

fn walk(key: &RegKey, path: &str, depth: usize) {
    say!("[HKLM\\{path}]");
    for (name, val) in key.enum_values().flatten() {
        say!("  {name} = {val}");
    }
    if depth == 0 {
        return;
    }
    for sub in key.enum_keys().flatten() {
        if let Ok(k) = key.open_subkey_with_flags(&sub, KEY_READ) {
            walk(&k, &format!("{path}\\{sub}"), depth - 1);
        }
    }
}

/// Set a DWORD under `HKLM\<service>\<subkey>`. Needs admin; takes effect at the next device start.
pub fn set_dword(subkey: &str, name: &str, value: u32) -> Result<()> {
    let path = if subkey.is_empty() { SERVICE_KEY.to_string() } else { format!("{SERVICE_KEY}\\{subkey}") };
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let key = hklm
        .open_subkey_with_flags(&path, KEY_READ | KEY_SET_VALUE)
        .with_context(|| format!("opening HKLM\\{path} for writing (run as administrator)"))?;
    let old: Option<u32> = key.get_value(name).ok();
    key.set_value(name, &value)?;
    say!("HKLM\\{path}\\{name}: {old:?} -> {value} (disable/enable the device or reboot to apply)");
    Ok(())
}
