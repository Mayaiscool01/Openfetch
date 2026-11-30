//! Windows probes.
//!
//! The parsers here are pure functions and are unit-tested on every platform.
//! The functions that run system tools (`reg`, `route`, `powershell`) are only
//! called when running on Windows. Most data comes from the registry, which is
//! fast; PowerShell is only started for displays and batteries, and only once.

use crate::desktop::{Appearance, Display};
use crate::gpu::GpuInfo;
use crate::os::{OsRelease, PackageCount};
use crate::system::{clean_dmi, BatteryInfo, Firmware};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// Standard output of a command, if it ran successfully.
fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

// --------------------------------------------------------------- registry

/// Values of one registry key: name -> value. `REG_DWORD`/`REG_QWORD` values
/// are turned from hex (`0x1a`) into decimal text.
pub type RegValues = HashMap<String, String>;

/// Parse `reg query` output into its keys and their values.
///
/// ```text
/// HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion
///     CurrentBuild    REG_SZ    26100
///     UBR    REG_DWORD    0x90a
/// ```
pub fn parse_reg(text: &str) -> Vec<(String, RegValues)> {
    let mut out: Vec<(String, RegValues)> = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.starts_with("HKEY_") {
            out.push((line.trim().to_string(), RegValues::new()));
            continue;
        }
        let Some(rest) = line.strip_prefix("    ") else {
            continue;
        };
        let mut parts = rest.splitn(3, "    ");
        let (Some(name), Some(kind)) = (parts.next(), parts.next()) else {
            continue;
        };
        if !kind.starts_with("REG_") {
            continue;
        }
        let raw = parts.next().unwrap_or("").trim();
        let value = match kind {
            "REG_DWORD" | "REG_QWORD" => raw
                .strip_prefix("0x")
                .and_then(|h| u64::from_str_radix(h, 16).ok())
                .map(|n| n.to_string())
                .unwrap_or_else(|| raw.to_string()),
            _ => raw.to_string(),
        };
        if let Some((_, values)) = out.last_mut() {
            values.insert(name.trim().to_string(), value);
        }
    }
    out
}

/// All values of one registry key.
fn reg_key(key: &str) -> RegValues {
    run("reg", &["query", key])
        .map(|t| parse_reg(&t))
        .and_then(|mut keys| (!keys.is_empty()).then(|| keys.swap_remove(0).1))
        .unwrap_or_default()
}

fn get<'a>(values: &'a RegValues, name: &str) -> Option<&'a str> {
    values.get(name).map(|s| s.trim()).filter(|s| !s.is_empty())
}

const CURRENT_VERSION: &str = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion";
const BIOS: &str = r"HKLM\HARDWARE\DESCRIPTION\System\BIOS";
const DISPLAY_CLASS: &str =
    r"HKLM\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";

fn current_version() -> &'static RegValues {
    static CACHE: OnceLock<RegValues> = OnceLock::new();
    CACHE.get_or_init(|| reg_key(CURRENT_VERSION))
}

fn bios() -> &'static RegValues {
    static CACHE: OnceLock<RegValues> = OnceLock::new();
    CACHE.get_or_init(|| reg_key(BIOS))
}

// ------------------------------------------------------------------- OS

fn build_number(v: &RegValues) -> Option<u32> {
    get(v, "CurrentBuildNumber")
        .or(get(v, "CurrentBuild"))?
        .parse()
        .ok()
}

/// Windows 11 still says "Windows 10" in `ProductName`; the build tells them apart.
pub fn product_name(v: &RegValues) -> String {
    let name = get(v, "ProductName").unwrap_or("Windows").to_string();
    match build_number(v) {
        Some(b) if b >= 22000 && name.contains("Windows 10") => {
            name.replacen("Windows 10", "Windows 11", 1)
        }
        _ => name,
    }
}

/// `Windows 11 Pro 24H2`, with `id = "windows"` so the Windows logo is picked.
pub fn os_release_from(v: &RegValues) -> OsRelease {
    let name = product_name(v);
    let display_version = get(v, "DisplayVersion").or(get(v, "ReleaseId"));
    let pretty_name = match display_version {
        Some(d) => format!("{name} {d}"),
        None => name.clone(),
    };
    OsRelease {
        name,
        pretty_name,
        version: display_version.map(str::to_string),
        id: "windows".to_string(),
        id_like: Vec::new(),
        arch: std::env::consts::ARCH.to_string(),
    }
}

pub fn os_release() -> OsRelease {
    os_release_from(current_version())
}

/// NT version with build and revision: `10.0.26100.2314`.
pub fn kernel_from(v: &RegValues) -> Option<String> {
    let build = build_number(v)?;
    let major = get(v, "CurrentMajorVersionNumber").unwrap_or("10");
    let minor = get(v, "CurrentMinorVersionNumber").unwrap_or("0");
    Some(match get(v, "UBR") {
        Some(ubr) => format!("{major}.{minor}.{build}.{ubr}"),
        None => format!("{major}.{minor}.{build}"),
    })
}

pub fn kernel() -> Option<String> {
    kernel_from(current_version())
}

/// Windows 11 uses the Fluent design, Windows 8 and 10 Metro.
pub fn desktop_name() -> Option<String> {
    let build = build_number(current_version())?;
    Some(if build >= 22000 { "Fluent" } else { "Metro" }.to_string())
}

/// Locale name such as `en-AU`.
pub fn locale() -> Option<String> {
    get(&reg_key(r"HKCU\Control Panel\International"), "LocaleName").map(str::to_string)
}

/// Light or Dark mode for apps.
pub fn appearance() -> Appearance {
    let v = reg_key(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    Appearance {
        theme: get(&v, "AppsUseLightTheme")
            .map(|l| if l == "0" { "Dark" } else { "Light" }.to_string()),
        ..Default::default()
    }
}

// --------------------------------------------------------------- processes

/// Names of the processes above this one, closest first (`pwsh.exe`, ...).
pub fn ancestors() -> &'static [String] {
    static CACHE: OnceLock<Vec<String>> = OnceLock::new();
    CACHE.get_or_init(|| {
        let mut sys = sysinfo::System::new();
        sys.refresh_processes(sysinfo::ProcessesToUpdate::All);
        let mut out = Vec::new();
        let Ok(mut pid) = sysinfo::get_current_pid() else {
            return out;
        };
        for _ in 0..12 {
            let Some(parent) = sys.process(pid).and_then(|p| p.parent()) else {
                break;
            };
            let Some(proc_) = sys.process(parent) else {
                break;
            };
            out.push(proc_.name().to_string_lossy().into_owned());
            pid = parent;
        }
        out
    })
}

pub fn process_count() -> Option<usize> {
    let mut sys = sysinfo::System::new();
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All);
    let n = sys.processes().len();
    (n > 0).then_some(n)
}

fn exe_stem(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

/// Friendly shell name for a process name.
pub fn shell_name(process: &str) -> Option<&'static str> {
    Some(match exe_stem(process).as_str() {
        "pwsh" => "PowerShell",
        "powershell" => "Windows PowerShell",
        "cmd" => "Command Prompt",
        "nu" => "nu",
        "bash" => "bash",
        "zsh" => "zsh",
        "fish" => "fish",
        "elvish" => "elvish",
        "xonsh" => "xonsh",
        _ => return None,
    })
}

/// The shell this was started from, found by walking up the process tree.
pub fn shell() -> Option<String> {
    ancestors()
        .iter()
        .find_map(|p| shell_name(p))
        .map(str::to_string)
}

/// Friendly terminal name for a process name (`WindowsTerminal.exe`).
pub fn terminal_name(process: &str) -> Option<&'static str> {
    Some(match exe_stem(process).as_str() {
        "windowsterminal" | "openconsole" => "Windows Terminal",
        "conhost" => "Windows Console Host",
        "alacritty" => "Alacritty",
        "wezterm-gui" | "wezterm" => "WezTerm",
        "code" => "VS Code",
        "mintty" => "mintty",
        "tabby" => "Tabby",
        "hyper" => "Hyper",
        "kitty" => "kitty",
        _ => return None,
    })
}

pub fn terminal() -> Option<String> {
    ancestors()
        .iter()
        .find_map(|p| terminal_name(p))
        .map(str::to_string)
}

// ---------------------------------------------------------------- packages

fn count_dirs(path: &Path) -> usize {
    std::fs::read_dir(path)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
                .count()
        })
        .unwrap_or(0)
}

fn env_path(k: &str) -> Option<PathBuf> {
    std::env::var_os(k)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Scoop and Chocolatey, counted from their install folders (no slow CLIs).
pub fn packages() -> Vec<PackageCount> {
    let scoop = env_path("SCOOP")
        .or_else(|| env_path("USERPROFILE").map(|h| h.join("scoop")))
        .map(|s| count_dirs(&s.join("apps")).saturating_sub(1)) // `scoop` itself
        .unwrap_or(0);
    let choco = env_path("ChocolateyInstall")
        .or_else(|| env_path("ProgramData").map(|p| p.join("chocolatey")))
        .map(|c| count_dirs(&c.join("lib")))
        .unwrap_or(0);
    [("scoop", scoop), ("choco", choco)]
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .map(|(manager, count)| PackageCount {
            manager: manager.to_string(),
            count,
        })
        .collect()
}

// ---------------------------------------------------------------- hardware

fn bios_value(v: &RegValues, name: &str) -> Option<String> {
    get(v, name).and_then(clean_dmi)
}

/// `Lenovo ThinkPad X1 Carbon Gen 9`, from the SMBIOS copy in the registry.
pub fn host_from(v: &RegValues) -> Option<String> {
    let vendor = bios_value(v, "SystemManufacturer");
    let product = bios_value(v, "SystemProductName");
    // Lenovo puts the readable name in SystemFamily / SystemVersion.
    if vendor
        .as_deref()
        .is_some_and(|m| m.to_ascii_lowercase().contains("lenovo"))
    {
        if let Some(family) = bios_value(v, "SystemVersion").or(bios_value(v, "SystemFamily")) {
            return Some(family);
        }
    }
    match (vendor, product) {
        (Some(m), Some(p)) if p.to_ascii_lowercase().starts_with(&m.to_ascii_lowercase()) => {
            Some(p)
        }
        (Some(m), Some(p)) => Some(format!("{m} {p}")),
        (None, Some(p)) => Some(p),
        _ => None,
    }
}

pub fn motherboard_from(v: &RegValues) -> Option<String> {
    match (
        bios_value(v, "BaseBoardManufacturer"),
        bios_value(v, "BaseBoardProduct"),
    ) {
        (Some(m), Some(p)) => Some(format!("{m} {p}")),
        (None, Some(p)) => Some(p),
        _ => None,
    }
}

/// Firmware from the BIOS key plus `PEFirmwareType` (1 = BIOS, 2 = UEFI) and
/// the Secure Boot state.
pub fn firmware_from(
    bios: &RegValues,
    fw_type: Option<&str>,
    secure: Option<&str>,
) -> Option<Firmware> {
    let vendor = bios_value(bios, "BIOSVendor");
    let version = bios_value(bios, "BIOSVersion");
    let date = bios_value(bios, "BIOSReleaseDate");
    // `PEFirmwareType` is missing on some systems; the Secure Boot state value
    // only exists on UEFI machines, so it decides then.
    let uefi = match fw_type {
        Some(t) => t == "2",
        None => secure.is_some(),
    };
    if vendor.is_none() && version.is_none() && fw_type.is_none() {
        return None;
    }
    Some(Firmware {
        vendor,
        version,
        date,
        mode: if uefi { "UEFI" } else { "BIOS" }.to_string(),
        secure_boot: if uefi { secure.map(|s| s == "1") } else { None },
    })
}

pub fn host_model() -> Option<String> {
    host_from(bios())
}

pub fn motherboard() -> Option<String> {
    motherboard_from(bios())
}

pub fn firmware() -> Option<Firmware> {
    let control = reg_key(r"HKLM\SYSTEM\CurrentControlSet\Control");
    let secure = reg_key(r"HKLM\SYSTEM\CurrentControlSet\Control\SecureBoot\State");
    firmware_from(
        bios(),
        get(&control, "PEFirmwareType"),
        get(&secure, "UEFISecureBootEnabled"),
    )
}

/// Placeholder adapters Windows adds that are not real GPUs.
fn is_fake_adapter(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.starts_with("microsoft basic")
        || l.starts_with("microsoft remote")
        || l.contains("indirect display")
        || l.contains("virtual display")
}

/// GPUs from the display adapter class key (`reg query ... /s /v DriverDesc`).
pub fn gpus_from(keys: &[(String, RegValues)]) -> Vec<GpuInfo> {
    let mut out: Vec<GpuInfo> = Vec::new();
    for (_, v) in keys {
        let Some(name) = get(v, "DriverDesc") else {
            continue;
        };
        if is_fake_adapter(name) || out.iter().any(|g| g.name == name) {
            continue;
        }
        out.push(GpuInfo {
            name: name.to_string(),
            driver: None,
        });
    }
    out
}

pub fn gpus() -> Vec<GpuInfo> {
    run("reg", &["query", DISPLAY_CLASS, "/s", "/v", "DriverDesc"])
        .map(|t| gpus_from(&parse_reg(&t)))
        .unwrap_or_default()
}

// ------------------------------------------------- displays and batteries

/// Display modes and batteries from CIM, fetched once (PowerShell is slow to
/// start, so this only runs when the resolution or battery module is shown).
fn cim() -> Option<&'static Value> {
    static CACHE: OnceLock<Option<Value>> = OnceLock::new();
    const SCRIPT: &str = "@{ \
        v = @(Get-CimInstance Win32_VideoController | Select-Object Name, \
              CurrentHorizontalResolution, CurrentVerticalResolution, CurrentRefreshRate); \
        b = @(Get-CimInstance Win32_Battery | Select-Object Name, \
              EstimatedChargeRemaining, BatteryStatus, EstimatedRunTime) \
        } | ConvertTo-Json -Compress -Depth 3";
    CACHE
        .get_or_init(|| {
            let text = run(
                "powershell",
                &[
                    "-NoLogo",
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    SCRIPT,
                ],
            )?;
            serde_json::from_str(text.trim()).ok()
        })
        .as_ref()
}

/// A JSON value that PowerShell may have written as one object or an array.
fn list(v: Option<&Value>) -> Vec<&Value> {
    match v {
        Some(Value::Array(a)) => a.iter().collect(),
        Some(Value::Null) | None => Vec::new(),
        Some(other) => vec![other],
    }
}

fn num(v: &Value, key: &str) -> Option<u64> {
    v.get(key)?.as_u64()
}

pub fn displays_from(json: &Value) -> Vec<Display> {
    list(json.get("v"))
        .into_iter()
        .filter_map(|c| {
            let (w, h) = (
                num(c, "CurrentHorizontalResolution")?,
                num(c, "CurrentVerticalResolution")?,
            );
            if w == 0 || h == 0 {
                return None;
            }
            Some(Display {
                name: c
                    .get("Name")
                    .and_then(Value::as_str)
                    .unwrap_or("Display")
                    .to_string(),
                monitor: None,
                resolution: format!("{w}x{h}"),
                refresh_hz: num(c, "CurrentRefreshRate")
                    .filter(|hz| *hz > 1)
                    .map(|hz| hz as f32),
            })
        })
        .collect()
}

/// `Win32_Battery.BatteryStatus` as the status words used elsewhere.
pub fn battery_status(code: u64, percent: Option<u8>) -> &'static str {
    match code {
        1 | 4 | 5 => "Discharging",
        3 => "Full",
        6..=9 => "Charging",
        // 2 means "on AC power", which may or may not be charging.
        2 if percent == Some(100) => "Full",
        2 | 11 => "AC connected",
        _ => "Unknown",
    }
}

pub fn batteries_from(json: &Value) -> Vec<BatteryInfo> {
    list(json.get("b"))
        .into_iter()
        .map(|b| {
            let percent = num(b, "EstimatedChargeRemaining").map(|p| p.min(100) as u8);
            let status = battery_status(num(b, "BatteryStatus").unwrap_or(0), percent);
            BatteryInfo {
                name: b
                    .get("Name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|n| !n.is_empty())
                    .unwrap_or("Battery")
                    .to_string(),
                percent,
                status: status.to_string(),
                health_percent: None,
                cycles: None,
                // Windows reports 71582788 when there is no estimate.
                minutes_remaining: (status == "Discharging")
                    .then(|| num(b, "EstimatedRunTime"))
                    .flatten()
                    .filter(|m| *m > 0 && *m < 100_000)
                    .map(|m| m as u32),
            }
        })
        .collect()
}

pub fn displays() -> Vec<Display> {
    cim().map(displays_from).unwrap_or_default()
}

pub fn batteries() -> Vec<BatteryInfo> {
    cim().map(batteries_from).unwrap_or_default()
}

// ----------------------------------------------------------------- network

/// Local address of the default route with the lowest metric, from
/// `route print -4 0.0.0.0`.
pub fn parse_default_route_ip(text: &str) -> Option<String> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            // Network Destination, Netmask, Gateway, Interface, Metric
            (f.len() == 5 && f[0] == "0.0.0.0" && f[1] == "0.0.0.0")
                .then(|| Some((f[4].parse::<u32>().ok()?, f[3].to_string())))
                .flatten()
        })
        .min_by_key(|(metric, _)| *metric)
        .map(|(_, ip)| ip)
}

pub fn default_route_ip() -> Option<String> {
    run("route", &["print", "-4", "0.0.0.0"]).and_then(|t| parse_default_route_ip(&t))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CURRENT: &str = "\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\r\n    SystemRoot    REG_SZ    C:\\WINDOWS\r\n    CurrentBuild    REG_SZ    26100\r\n    CurrentBuildNumber    REG_SZ    26100\r\n    CurrentMajorVersionNumber    REG_DWORD    0xa\r\n    CurrentMinorVersionNumber    REG_DWORD    0x0\r\n    DisplayVersion    REG_SZ    24H2\r\n    EditionID    REG_SZ    Professional\r\n    ProductName    REG_SZ    Windows 10 Pro\r\n    UBR    REG_DWORD    0x90a\r\n    Empty    REG_SZ    \r\n\r\n";

    fn current() -> RegValues {
        parse_reg(CURRENT).remove(0).1
    }

    #[test]
    fn parses_reg_output() {
        let keys = parse_reg(CURRENT);
        assert_eq!(keys.len(), 1);
        assert!(keys[0].0.ends_with("CurrentVersion"));
        let v = &keys[0].1;
        assert_eq!(v["SystemRoot"], "C:\\WINDOWS");
        assert_eq!(v["CurrentMajorVersionNumber"], "10");
        assert_eq!(v["UBR"], "2314");
        assert_eq!(get(v, "Empty"), None);
        assert!(parse_reg(
            "ERROR: The system was unable to find the specified registry key or value."
        )
        .is_empty());
    }

    #[test]
    fn names_windows_11_correctly() {
        let os = os_release_from(&current());
        assert_eq!(os.name, "Windows 11 Pro");
        assert_eq!(os.pretty_name, "Windows 11 Pro 24H2");
        assert_eq!(os.id, "windows");
        assert_eq!(kernel_from(&current()).as_deref(), Some("10.0.26100.2314"));

        let mut win10 = current();
        win10.insert("CurrentBuildNumber".into(), "19045".into());
        win10.insert("DisplayVersion".into(), "22H2".into());
        assert_eq!(os_release_from(&win10).pretty_name, "Windows 10 Pro 22H2");

        let empty = RegValues::new();
        assert_eq!(os_release_from(&empty).pretty_name, "Windows");
        assert_eq!(kernel_from(&empty), None);
    }

    #[test]
    fn reads_hardware_from_bios_key() {
        let text = "HKEY_LOCAL_MACHINE\\HARDWARE\\DESCRIPTION\\System\\BIOS\n    BaseBoardManufacturer    REG_SZ    ASUSTeK COMPUTER INC.\n    BaseBoardProduct    REG_SZ    ROG STRIX B550-F GAMING\n    BIOSVendor    REG_SZ    American Megatrends Inc.\n    BIOSVersion    REG_SZ    2803\n    BIOSReleaseDate    REG_SZ    04/27/2022\n    SystemManufacturer    REG_SZ    System manufacturer\n    SystemProductName    REG_SZ    System Product Name\n";
        let desktop = parse_reg(text).remove(0).1;
        assert_eq!(host_from(&desktop), None, "placeholder names are dropped");
        assert_eq!(
            motherboard_from(&desktop).as_deref(),
            Some("ASUSTeK COMPUTER INC. ROG STRIX B550-F GAMING")
        );
        let fw = firmware_from(&desktop, Some("2"), Some("1")).unwrap();
        assert_eq!(fw.mode, "UEFI");
        assert_eq!(fw.secure_boot, Some(true));
        assert_eq!(fw.version.as_deref(), Some("2803"));
        assert_eq!(
            firmware_from(&desktop, Some("1"), None).unwrap().mode,
            "BIOS"
        );
        let no_type = firmware_from(&desktop, None, Some("0")).unwrap();
        assert_eq!(
            (no_type.mode.as_str(), no_type.secure_boot),
            ("UEFI", Some(false))
        );
        assert_eq!(firmware_from(&desktop, None, None).unwrap().mode, "BIOS");
        assert!(firmware_from(&RegValues::new(), None, None).is_none());

        let mut laptop = RegValues::new();
        laptop.insert("SystemManufacturer".into(), "Dell Inc.".into());
        laptop.insert("SystemProductName".into(), "XPS 13 9310".into());
        assert_eq!(host_from(&laptop).as_deref(), Some("Dell Inc. XPS 13 9310"));
        laptop.insert("SystemManufacturer".into(), "LENOVO".into());
        laptop.insert("SystemProductName".into(), "20XW0055US".into());
        laptop.insert("SystemVersion".into(), "ThinkPad X1 Carbon Gen 9".into());
        assert_eq!(
            host_from(&laptop).as_deref(),
            Some("ThinkPad X1 Carbon Gen 9")
        );
    }

    #[test]
    fn lists_real_gpus_once() {
        let text = "\nHKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0000\n    DriverDesc    REG_SZ    NVIDIA GeForce RTX 3060\n\nHKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0001\n    DriverDesc    REG_SZ    Microsoft Basic Display Adapter\n\nHKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0002\n    DriverDesc    REG_SZ    AMD Radeon(TM) Graphics\n\nHKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0003\n    DriverDesc    REG_SZ    NVIDIA GeForce RTX 3060\n\nEnd of search: 4 match(es) found.\n";
        let names: Vec<String> = gpus_from(&parse_reg(text))
            .into_iter()
            .map(|g| g.name)
            .collect();
        assert_eq!(
            names,
            vec!["NVIDIA GeForce RTX 3060", "AMD Radeon(TM) Graphics"]
        );
    }

    #[test]
    fn reads_displays_and_batteries_from_cim() {
        let laptop = serde_json::json!({
            "v": [{ "Name": "Intel(R) Iris(R) Xe Graphics", "CurrentHorizontalResolution": 2560,
                    "CurrentVerticalResolution": 1600, "CurrentRefreshRate": 60 },
                  { "Name": "Idle", "CurrentHorizontalResolution": null,
                    "CurrentVerticalResolution": null, "CurrentRefreshRate": null }],
            "b": { "Name": "DELL 7FHWG23", "EstimatedChargeRemaining": 85,
                   "BatteryStatus": 1, "EstimatedRunTime": 272 }
        });
        let d = displays_from(&laptop);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].resolution, "2560x1600");
        assert_eq!(d[0].refresh_hz, Some(60.0));
        let b = batteries_from(&laptop);
        assert_eq!(b.len(), 1, "a single object is a list of one");
        assert_eq!(b[0].percent, Some(85));
        assert_eq!(b[0].status, "Discharging");
        assert_eq!(b[0].minutes_remaining, Some(272));

        let plugged = serde_json::json!({ "v": [], "b": [{ "EstimatedChargeRemaining": 60,
            "BatteryStatus": 2, "EstimatedRunTime": 71582788 }] });
        let b = batteries_from(&plugged);
        assert_eq!(b[0].status, "AC connected");
        assert_eq!(b[0].minutes_remaining, None);
        assert_eq!(b[0].name, "Battery");

        let desktop = serde_json::json!({ "v": [], "b": [] });
        assert!(batteries_from(&desktop).is_empty() && displays_from(&desktop).is_empty());
        assert_eq!(battery_status(2, Some(100)), "Full");
        assert_eq!(battery_status(6, Some(40)), "Charging");
    }

    #[test]
    fn recognises_shells_and_terminals() {
        assert_eq!(shell_name("pwsh.exe"), Some("PowerShell"));
        assert_eq!(shell_name("PowerShell.exe"), Some("Windows PowerShell"));
        assert_eq!(shell_name("cmd.exe"), Some("Command Prompt"));
        assert_eq!(shell_name("explorer.exe"), None);
        assert_eq!(
            terminal_name("WindowsTerminal.exe"),
            Some("Windows Terminal")
        );
        assert_eq!(terminal_name("wezterm-gui.exe"), Some("WezTerm"));
        assert_eq!(terminal_name("Code.exe"), Some("VS Code"));
        assert_eq!(terminal_name("svchost.exe"), None);
    }

    #[test]
    fn finds_default_route() {
        let text = "===========================================================================\r\nIPv4 Route Table\r\n===========================================================================\r\nActive Routes:\r\nNetwork Destination        Netmask          Gateway       Interface  Metric\r\n          0.0.0.0          0.0.0.0      192.168.1.1     192.168.1.23     35\r\n          0.0.0.0          0.0.0.0         10.0.0.1        10.0.0.57     25\r\n===========================================================================\r\nPersistent Routes:\r\n  None\r\n";
        assert_eq!(parse_default_route_ip(text).as_deref(), Some("10.0.0.57"));
        assert_eq!(parse_default_route_ip("Active Routes:\r\n  None\r\n"), None);
    }
}
