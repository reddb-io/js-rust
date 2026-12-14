pub fn os_tmpdir() -> JsString {
    let value = std::env::var_os("TMPDIR")
        .or_else(|| std::env::var_os("TMP"))
        .or_else(|| std::env::var_os("TEMP"))
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| {
            if cfg!(target_os = "windows") {
                "."
            } else {
                "/tmp"
            }
            .to_owned()
        });
    let trimmed = if value.len() > 1 {
        value.trim_end_matches(['/', '\\'])
    } else {
        value.as_str()
    };
    JsString::from(trimmed)
}

fn os_command_output(command: &str, arguments: &[&str]) -> Option<String> {
    let output = std::process::Command::new(command)
        .args(arguments)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn os_passwd_field(index: usize) -> Option<String> {
    if cfg!(target_os = "windows") {
        return None;
    }
    let uid = format_number(process_getuid());
    let record = os_command_output("getent", &["passwd", &uid])
        .or_else(|| os_command_output("id", &["-P", &uid]))
        .or_else(|| {
            std::fs::read_to_string("/etc/passwd")
                .ok()?
                .lines()
                .find(|line| line.split(':').nth(2) == Some(uid.as_str()))
                .map(str::to_owned)
        })?;
    record.split(':').nth(index).map(str::to_owned)
}

pub fn os_homedir() -> JsString {
    let variable = if cfg!(target_os = "windows") {
        "USERPROFILE"
    } else {
        "HOME"
    };
    if let Some(home) = process_env_get(&string(variable)).filter(|value| !value.is_empty()) {
        return home;
    }
    if cfg!(target_os = "windows") {
        let drive = process_env_get(&string("HOMEDRIVE")).unwrap_or_else(empty_string);
        let path = process_env_get(&string("HOMEPATH")).unwrap_or_else(empty_string);
        if !drive.is_empty() || !path.is_empty() {
            return string(&format!("{drive}{path}"));
        }
    } else {
        if let Some(home) = os_passwd_field(5).filter(|home| !home.is_empty()) {
            return string(&home);
        }
    }
    // Last-resort fallback; if even the cwd is unreadable, Node throws a
    // catchable system error — never abort the process for this.
    match std::env::current_dir() {
        Ok(dir) => JsString::from(dir.to_string_lossy().as_ref()),
        Err(error) => throw_error_code(format!("os.homedir() failed: {error}"), "ERR_SYSTEM_ERROR"),
    }
}

pub fn os_hostname() -> JsString {
    let value = if cfg!(target_os = "windows") {
        #[cfg(windows)]
        {
            use winapi_util::sysinfo::{ComputerNameKind, get_computer_name};
            get_computer_name(ComputerNameKind::DnsHostname)
                .ok()
                .map(|value| value.to_string_lossy().into_owned())
        }
        #[cfg(not(windows))]
        {
            None
        }
    } else if cfg!(target_os = "linux") || cfg!(target_os = "android") {
        std::fs::read_to_string("/proc/sys/kernel/hostname")
            .ok()
            .map(|value| value.trim_end_matches(['\r', '\n']).to_owned())
    } else if cfg!(target_os = "wasi") {
        None
    } else {
        os_command_output("hostname", &[])
    };
    value.map_or_else(empty_string, |value| string(&value))
}

pub fn os_user_name() -> JsString {
    os_passwd_field(0)
        .or_else(|| {
            std::env::var_os(if cfg!(target_os = "windows") {
                "USERNAME"
            } else {
                "USER"
            })
            .map(|value| value.to_string_lossy().into_owned())
        })
        .map_or_else(empty_string, |value| string(&value))
}

pub fn os_user_shell() -> JsString {
    if cfg!(target_os = "windows") {
        empty_string()
    } else {
        os_passwd_field(6).map_or_else(empty_string, |value| string(&value))
    }
}

pub fn os_user_homedir() -> JsString {
    os_passwd_field(5)
        .filter(|home| !home.is_empty())
        .map_or_else(os_homedir, |value| string(&value))
}

pub fn os_type() -> JsString {
    string(if cfg!(target_os = "windows") {
        "Windows_NT"
    } else if cfg!(target_os = "macos") {
        "Darwin"
    } else if cfg!(target_os = "linux") || cfg!(target_os = "android") {
        "Linux"
    } else if cfg!(target_os = "wasi") {
        "WASI"
    } else {
        return os_command_output("uname", &["-s"])
            .map_or_else(empty_string, |value| string(&value));
    })
}

pub fn os_release() -> JsString {
    let value = if cfg!(target_os = "windows") {
        os_command_output(
            "powershell",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "[System.Environment]::OSVersion.Version.ToString()",
            ],
        )
    } else if cfg!(target_os = "wasi") {
        None
    } else {
        os_command_output("uname", &["-r"])
    };
    value.map_or_else(empty_string, |value| string(&value))
}

/// Logical processor times in milliseconds, in the order used by node:os.
pub struct OsCpuRow {
    pub model: JsString,
    pub speed: f64,
    pub times: [f64; 5],
}

#[cfg(windows)]
pub fn os_cpus() -> Vec<OsCpuRow> {
    use std::os::windows::process::CommandExt;
    // GetSystemTimes only exposes machine totals. CIM exposes one set of
    // cumulative 100 ns counters per logical CPU. Use a fixed query with
    // no user arguments and no profile or interactive window.
    let Some(root) = std::env::var_os("SystemRoot") else {
        return Vec::new();
    };
    let program =
        std::path::Path::new(&root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let query = r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$info = Get-CimInstance Win32_Processor | Select-Object -First 1
Get-CimInstance Win32_PerfRawData_PerfOS_Processor |
    Where-Object { $_.Name -match '^[0-9]+$' } |
    Sort-Object { [int]$_.Name } |
    ForEach-Object {
        @($_.PercentUserTime, $_.PercentPrivilegedTime, $_.PercentIdleTime, $_.PercentInterruptTime, $info.CurrentClockSpeed, $info.Name) -join "`t"
    }
"#;
    let Ok(output) = std::process::Command::new(program)
        .creation_flags(0x08000000)
        .args(["-NoProfile", "-NonInteractive", "-Command", query])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(6, '\t');
            let mut ms = || Some((fields.next()?.parse::<u64>().ok()? / 10_000) as f64);
            let user = ms()?;
            let sys = ms()?;
            let idle = ms()?;
            let irq = ms()?;
            Some(OsCpuRow {
                speed: fields.next()?.parse().ok()?,
                model: string(fields.next()?.trim()),
                times: [user, 0.0, sys, idle, irq],
            })
        })
        .collect()
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn os_cpus() -> Vec<OsCpuRow> {
    let details = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let mut metadata = HashMap::new();
    for cpu in details.split("\n\n") {
        let fields = cpu
            .lines()
            .filter_map(|s| s.split_once(':'))
            .map(|(key, value)| (key.trim(), value.trim()))
            .collect::<HashMap<_, _>>();
        if let Some(id) = fields.get("processor") {
            let model = fields
                .get("model name")
                .or_else(|| fields.get("Processor"))
                .copied()
                .unwrap_or("unknown");
            let speed = fields
                .get("cpu MHz")
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or_default();
            metadata.insert(*id, (model, speed));
        }
    }
    let hz = os_command_output("getconf", &["CLK_TCK"])
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|hz| *hz > 0)
        .unwrap_or(100);
    std::fs::read_to_string("/proc/stat")
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let id = fields.next()?.strip_prefix("cpu")?;
            id.parse::<usize>().ok()?;
            let mut ms = || Some((fields.next()?.parse::<u64>().ok()? * 1000 / hz) as f64);
            let (user, nice, sys, idle) = (ms()?, ms()?, ms()?, ms()?);
            let _iowait = ms()?;
            let irq = ms()?;
            let (model, speed) = metadata.get(id).copied().unwrap_or(("unknown", 0.0));
            Some(OsCpuRow {
                model: string(model),
                speed: speed.trunc(),
                times: [user, nice, sys, idle, irq],
            })
        })
        .collect()
}

#[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
pub fn os_cpus() -> Vec<OsCpuRow> {
    Vec::new()
}

pub fn os_freemem() -> f64 {
    #[cfg(windows)]
    {
        let mut status = winsafe::MEMORYSTATUSEX::default();
        winsafe::GlobalMemoryStatusEx(&mut status).map_or(0.0, |_| status.ullAvailPhys as f64)
    }
    #[cfg(not(windows))]
    {
        if cfg!(target_os = "macos") {
            let vm = os_command_output("vm_stat", &[]).unwrap_or_default();
            let page = vm
                .split_once("page size of ")
                .and_then(|(_, s)| s.split_whitespace().next()?.parse::<f64>().ok());
            let free = vm.lines().find_map(|line| {
                line.strip_prefix("Pages free:")?
                    .trim()
                    .trim_end_matches('.')
                    .parse::<f64>()
                    .ok()
            });
            return page.zip(free).map_or(0.0, |(size, count)| size * count);
        }
        std::fs::read_to_string("/proc/meminfo")
            .unwrap_or_default()
            .lines()
            .find_map(|line| {
                line.strip_prefix("MemFree:")?
                    .split_whitespace()
                    .next()?
                    .parse::<f64>()
                    .ok()
            })
            .map_or(0.0, |kb| kb * 1024.0)
    }
}

pub fn os_totalmem() -> f64 {
    if cfg!(target_os = "linux") || cfg!(target_os = "android") {
        return std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|info| {
                info.lines().find_map(|line| {
                    line.strip_prefix("MemTotal:")?
                        .split_whitespace()
                        .next()?
                        .parse::<f64>()
                        .ok()
                })
            })
            .map_or(0.0, |kibibytes| kibibytes * 1024.0);
    }
    if cfg!(target_os = "windows") {
        #[cfg(windows)]
        {
            let mut status = winsafe::MEMORYSTATUSEX::default();
            return winsafe::GlobalMemoryStatusEx(&mut status)
                .map_or(0.0, |_| status.ullTotalPhys as f64);
        }
        #[cfg(not(windows))]
        {
            return 0.0;
        }
    }
    let output = if cfg!(target_os = "wasi") {
        None
    } else {
        os_command_output("sysctl", &["-n", "hw.memsize"])
    };
    output.and_then(|value| value.parse().ok()).unwrap_or(0.0)
}

#[derive(Clone)]
pub struct OsNetworkInterfaceRow {
    pub name: JsString,
    pub address: JsString,
    pub netmask: JsString,
    pub family: JsString,
    pub mac: JsString,
    pub internal: bool,
    pub cidr: Option<JsString>,
    pub ipv6: bool,
    pub scopeid: f64,
}

fn os_netmask_prefix(bytes: &[u8]) -> Option<usize> {
    let mut ones = 0;
    let mut zero_seen = false;
    for byte in bytes {
        for bit in (0..8).rev() {
            if byte & (1 << bit) != 0 {
                if zero_seen {
                    return None;
                }
                ones += 1;
            } else {
                zero_seen = true;
            }
        }
    }
    Some(ones)
}

#[cfg(windows)]
fn os_interface_name(interface: &getifaddrs::Interface) -> &str {
    &interface.description
}

#[cfg(all(
    not(windows),
    any(
        target_os = "linux",
        target_os = "android",
        target_vendor = "apple",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd"
    )
))]
fn os_interface_name(interface: &getifaddrs::Interface) -> &str {
    &interface.name
}

#[cfg(any(
    windows,
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd"
))]
pub fn os_network_interfaces() -> Vec<OsNetworkInterfaceRow> {
    use getifaddrs::{Address, InterfaceFlags};

    let interfaces: Vec<_> = match getifaddrs::getifaddrs() {
        Ok(interfaces) => interfaces.collect(),
        Err(_) => return Vec::new(),
    };
    let active = |flags: InterfaceFlags| {
        flags.contains(InterfaceFlags::UP) && flags.contains(InterfaceFlags::RUNNING)
    };
    let mut macs = HashMap::<String, [u8; 6]>::new();
    for interface in &interfaces {
        if active(interface.flags)
            && let Address::Mac(mac) = &interface.address
        {
            macs.insert(os_interface_name(interface).to_owned(), *mac);
        }
    }
    let zero_mac = [0_u8; 6];
    interfaces
        .into_iter()
        .filter_map(|interface| {
            if !active(interface.flags) {
                return None;
            }
            let name = os_interface_name(&interface).to_owned();
            let internal = interface.flags.contains(InterfaceFlags::LOOPBACK);
            let mac = macs.get(&name).unwrap_or(&zero_mac);
            let mac = string(&format!(
                "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
                mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
            ));
            let (address, netmask, ipv6, scopeid, prefix) = match interface.address {
                Address::V4(value) => {
                    let netmask = value.netmask.unwrap_or(std::net::Ipv4Addr::UNSPECIFIED);
                    let prefix = os_netmask_prefix(&netmask.octets());
                    (
                        value.address.to_string(),
                        netmask.to_string(),
                        false,
                        0.0,
                        prefix,
                    )
                }
                Address::V6(value) => {
                    let netmask = value.netmask.unwrap_or(std::net::Ipv6Addr::UNSPECIFIED);
                    let prefix = os_netmask_prefix(&netmask.octets());
                    let scoped =
                        value.address.is_unicast_link_local() || value.address.is_multicast();
                    let scopeid = if scoped {
                        interface.index.unwrap_or(0) as f64
                    } else {
                        0.0
                    };
                    (
                        value.address.to_string(),
                        netmask.to_string(),
                        true,
                        scopeid,
                        prefix,
                    )
                }
                Address::Mac(_) => return None,
            };
            let cidr = prefix.map(|prefix| string(&format!("{address}/{prefix}")));
            Some(OsNetworkInterfaceRow {
                name: string(&name),
                address: string(&address),
                netmask: string(&netmask),
                family: string(if ipv6 { "IPv6" } else { "IPv4" }),
                mac,
                internal,
                cidr,
                ipv6,
                scopeid,
            })
        })
        .collect()
}

#[cfg(not(any(
    windows,
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd"
)))]
pub fn os_network_interfaces() -> Vec<OsNetworkInterfaceRow> {
    Vec::new()
}
