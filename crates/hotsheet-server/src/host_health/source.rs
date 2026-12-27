//! Raw host readings (HS2-DTAVQA): the injected [`HostSource`] the sampler asks once per tick,
//! the real [`SystemSource`], and the pure parsers of each platform tool's output.
//!
//! A signal the platform has no reader for is [`Probe::Unsupported`]; a reader that failed this
//! tick (a missing tool, an unreadable file, unexpected output) is [`Probe::Unavailable`]. Neither
//! is ever replaced by a guessed value. macOS reads `statvfs`, `sysctl`, `ps`, `pmset`, `ioreg`,
//! and `route`; Linux reads `statvfs`, `/proc`, `/sys`, and `ps`; Windows uses kernel APIs and
//! system-tool readings (HS2-MEQ46T).

use super::Level;

/// One reading of one signal.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Probe<T> {
    /// This platform has no reader for the signal.
    #[cfg_attr(
        any(target_os = "macos", target_os = "linux"),
        allow(dead_code, reason = "HS2-DTAVQA: macOS and Linux read every signal")
    )]
    Unsupported,
    /// The reader failed this tick.
    Unavailable,
    Value(T),
}

impl<T> Probe<T> {
    fn from_option(value: Option<T>) -> Self {
        value.map_or(Self::Unavailable, Self::Value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DiskReading {
    pub(crate) free_bytes: u64,
    pub(crate) total_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct MemoryReading {
    /// The OS memory-pressure level (macOS `kern.memorystatus_vm_pressure_level`, Linux PSI).
    pub(crate) pressure: Option<Level>,
    pub(crate) swap_used_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CpuReading {
    /// Whole-machine utilisation, 0 to 100.
    pub(crate) busy_percent: f64,
    /// The busiest process's executable name (never its arguments or path).
    pub(crate) top_process: Option<String>,
    /// That process's share of one core, as `ps` reports it (may exceed 100).
    pub(crate) top_process_percent: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct PowerReading {
    pub(crate) on_battery: Option<bool>,
    pub(crate) battery_percent: Option<u64>,
    pub(crate) lid_closed: Option<bool>,
    /// Whether some process holds a system sleep-prevention assertion.
    pub(crate) sleep_prevented: Option<bool>,
    /// The idle system-sleep timer in minutes; `0` means the system never idle-sleeps.
    pub(crate) idle_sleep_minutes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NetworkReading {
    /// Whether a default route exists. No packet is sent to find out.
    pub(crate) reachable: bool,
    pub(crate) interface: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ThermalReading {
    pub(crate) throttled: bool,
    /// macOS `CPU_Speed_Limit` (100 = unthrottled) when the OS records one.
    pub(crate) cpu_speed_limit: Option<u64>,
}

/// One sample of every signal.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HostReading {
    pub(crate) disk: Probe<DiskReading>,
    pub(crate) memory: Probe<MemoryReading>,
    pub(crate) memory_amount: Option<MemoryAmount>,
    pub(crate) cpu: Probe<CpuReading>,
    pub(crate) power: Probe<PowerReading>,
    pub(crate) network: Probe<NetworkReading>,
    pub(crate) thermal: Probe<ThermalReading>,
}

impl HostReading {
    /// A reading in which no signal is supported.
    #[cfg_attr(any(target_os = "macos", target_os = "linux"), allow(dead_code))] // HS2-DTAVQA: macOS and Linux build every signal reading explicitly.
    pub(crate) fn unsupported() -> Self {
        Self {
            disk: Probe::Unsupported,
            memory: Probe::Unsupported,
            memory_amount: None,
            cpu: Probe::Unsupported,
            power: Probe::Unsupported,
            network: Probe::Unsupported,
            thermal: Probe::Unsupported,
        }
    }
}

/// A volume other than the store's that this sample saw (HS2-NHK8V8): detected, or added by path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VolumeReading {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) mount: String,
    pub(crate) free_bytes: u64,
    pub(crate) total_bytes: u64,
    /// Found only because it was added by path.
    pub(crate) manual: bool,
}

/// Where the sampler gets its readings. Tests inject a scripted source.
pub(crate) trait HostSource: Send {
    fn sample(&mut self) -> HostReading;

    /// The volumes other than the store's (HS2-NHK8V8): every detected one, plus each added
    /// `(id, mount)` that is mounted now.
    fn volumes(&mut self, _added: &[(String, std::path::PathBuf)]) -> Vec<VolumeReading> {
        Vec::new()
    }

    /// The name of the store's own volume (HS2-E335AQ), or `None` when this source has none.
    fn store_label(&mut self) -> Option<String> {
        None
    }
}

/// The real host.
pub(crate) struct SystemSource {
    disk_path: std::path::PathBuf,
    /// Linux `/proc/stat` busy and total jiffies from the previous tick.
    #[cfg(target_os = "linux")]
    last_cpu: Option<(u64, u64)>,
    /// Windows system-time counters (idle, kernel including idle, user).
    #[cfg(windows)]
    last_windows_cpu: Option<(u64, u64, u64)>,
    /// Linux thermal throttle counters from the preceding tick.
    #[cfg(target_os = "linux")]
    last_thermal: Option<std::collections::BTreeMap<String, u64>>,
    /// Volume ids already looked up (HS2-NHK8V8).
    volume_ids: hotsheet_ticketing::host_health_disks::VolumeIds,
    /// The store volume's name, looked up once (HS2-E335AQ).
    store_label: Option<String>,
}

impl SystemSource {
    /// Sample the volume holding `disk_path` (the primary store root).
    pub(crate) fn new(disk_path: impl Into<std::path::PathBuf>) -> Self {
        Self {
            disk_path: disk_path.into(),
            #[cfg(target_os = "linux")]
            last_cpu: None,
            #[cfg(target_os = "linux")]
            last_thermal: None,
            #[cfg(windows)]
            last_windows_cpu: None,
            volume_ids: hotsheet_ticketing::host_health_disks::VolumeIds::default(),
            store_label: None,
        }
    }
}

impl HostSource for SystemSource {
    fn sample(&mut self) -> HostReading {
        platform_sample(self)
    }

    fn store_label(&mut self) -> Option<String> {
        let path = &self.disk_path;
        Some(
            self.store_label
                .get_or_insert_with(|| hotsheet_ticketing::host_health_disks::volume_name(path))
                .clone(),
        )
    }

    fn volumes(&mut self, added: &[(String, std::path::PathBuf)]) -> Vec<VolumeReading> {
        use hotsheet_ticketing::host_health_disks::{detected_volumes, label_for, space};
        let store = space(&self.disk_path).map(|(_, _, device)| device);
        let mut volumes: Vec<VolumeReading> = Vec::new();
        for volume in detected_volumes(&mut self.volume_ids) {
            if Some(volume.device) == store || volumes.iter().any(|seen| seen.id == volume.id) {
                continue;
            }
            volumes.push(VolumeReading {
                id: volume.id,
                label: volume.label,
                mount: volume.mount.display().to_string(),
                free_bytes: volume.free_bytes,
                total_bytes: volume.total_bytes,
                manual: false,
            });
        }
        for (id, mount) in added {
            if volumes.iter().any(|volume| volume.id == *id) {
                continue;
            }
            // An added mount counts only while something is mounted there: its device differs
            // from its parent's, and it is not the store's volume.
            let Some((free_bytes, total_bytes, device)) = space(mount) else {
                continue;
            };
            let parent = mount.parent().and_then(space).map(|(_, _, device)| device);
            if Some(device) == store || (parent == Some(device) && mount.parent().is_some()) {
                continue;
            }
            volumes.push(VolumeReading {
                id: id.clone(),
                label: label_for(mount),
                mount: mount.display().to_string(),
                free_bytes,
                total_bytes,
                manual: true,
            });
        }
        volumes
    }
}

/// Run a tool and return its stdout, or `None` when it cannot run or fails.
///
/// HS2-31MEVY: on Windows the tool runs in the temporary directory, never in the server's own
/// working directory (the project it was started in). Windows cannot remove a directory that a
/// running process has as its working directory, and a probe outlives a terminated server: the
/// page-file PowerShell CIM query took 20-40 s on the arm64 runner, so the project stayed locked
/// that long after the server stopped. POSIX allows removing such a directory, so the Unix spawn
/// path (HS2-E5B0K0) is unchanged.
fn run(program: &str, args: &[&str]) -> Option<String> {
    let mut command = hotsheet_ticketing::git::launch(program);
    #[cfg(windows)]
    command.current_dir(std::env::temp_dir());
    let output = command
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(unix)]
fn statvfs_disk(path: &std::path::Path) -> Option<DiskReading> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `path` is a valid NUL-terminated string and `stat` is a writable statvfs buffer.
    let result = unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) };
    if result != 0 {
        return None;
    }
    // SAFETY: statvfs returned 0, so it initialised the buffer.
    let stat = unsafe { stat.assume_init() };
    #[allow(clippy::useless_conversion)] // HS2-DTAVQA: statvfs field widths differ by platform.
    let block = u64::from(stat.f_frsize);
    #[allow(clippy::useless_conversion)] // HS2-DTAVQA: statvfs field widths differ by platform.
    let (available, blocks) = (u64::from(stat.f_bavail), u64::from(stat.f_blocks));
    Some(DiskReading {
        free_bytes: available.saturating_mul(block),
        total_bytes: blocks.saturating_mul(block),
    })
}

#[cfg_attr(not(any(target_os = "macos", target_os = "linux")), allow(dead_code))] // HS2-MEQ46T: only macOS and Linux sample CPU.
fn logical_cpus() -> f64 {
    std::thread::available_parallelism().map_or(1.0, |count| count.get() as f64)
}

#[cfg(target_os = "macos")]
fn platform_sample(source: &mut SystemSource) -> HostReading {
    let memory = {
        let pressure = run("sysctl", &["-n", "kern.memorystatus_vm_pressure_level"])
            .and_then(|text| macos::parse_pressure_level(&text));
        let swap =
            run("sysctl", &["-n", "vm.swapusage"]).and_then(|text| macos::parse_swapusage(&text));
        if pressure.is_none() && swap.is_none() {
            Probe::Unavailable
        } else {
            Probe::Value(MemoryReading {
                pressure,
                swap_used_bytes: swap,
            })
        }
    };
    let power = {
        let battery = run("pmset", &["-g", "batt"]).map(|text| macos::parse_pmset_batt(&text));
        let assertions = run("pmset", &["-g", "assertions"])
            .and_then(|text| macos::parse_sleep_assertions(&text));
        let idle_sleep = run("pmset", &["-g"]).and_then(|text| macos::parse_pmset_sleep(&text));
        let lid = run("ioreg", &["-r", "-k", "AppleClamshellState", "-d", "1"])
            .and_then(|text| macos::parse_clamshell(&text));
        battery.map_or(Probe::Unavailable, |(on_battery, battery_percent)| {
            Probe::Value(PowerReading {
                on_battery,
                battery_percent,
                lid_closed: lid,
                sleep_prevented: assertions,
                idle_sleep_minutes: idle_sleep,
            })
        })
    };
    HostReading {
        disk: Probe::from_option(statvfs_disk(&source.disk_path)),
        memory,
        memory_amount: system_memory(),
        cpu: Probe::from_option(
            run("ps", &["-A", "-o", "%cpu=,comm="])
                .and_then(|text| parse_ps(&text, logical_cpus())),
        ),
        power,
        network: macos_default_route(),
        thermal: Probe::from_option(
            run("pmset", &["-g", "therm"]).and_then(|t| macos::parse_therm(&t)),
        ),
    }
}

/// `route -n get default`: a route is reachable; only the kernel's "not in table" answer means
/// there is none. Any other failure (a sandbox, a missing tool) is unavailable, not offline.
#[cfg(target_os = "macos")]
fn macos_default_route() -> Probe<NetworkReading> {
    let Ok(output) = hotsheet_ticketing::git::launch("route")
        .args(["-n", "get", "default"])
        .stdin(std::process::Stdio::null())
        .output()
    else {
        return Probe::Unavailable;
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    Probe::from_option(macos::route_verdict(
        output.status.success(),
        &stdout,
        &stderr,
    ))
}

#[cfg(target_os = "linux")]
fn platform_sample(source: &mut SystemSource) -> HostReading {
    let read = |path: &str| std::fs::read_to_string(path).ok();
    let meminfo = read("/proc/meminfo");
    let memory = {
        let pressure =
            read("/proc/pressure/memory").and_then(|text| linux::parse_proc_pressure(&text));
        let swap = meminfo.as_deref().and_then(linux::parse_meminfo_swap);
        if pressure.is_none() && swap.is_none() {
            Probe::Unavailable
        } else {
            Probe::Value(MemoryReading {
                pressure,
                swap_used_bytes: swap,
            })
        }
    };
    let cpu = read("/proc/stat")
        .and_then(|text| linux::parse_proc_stat(&text))
        .and_then(|now| {
            let previous = source.last_cpu.replace(now)?;
            let busy = now.0.saturating_sub(previous.0) as f64;
            let total = now.1.saturating_sub(previous.1) as f64;
            let top = run("ps", &["-A", "-o", "%cpu=,comm="])
                .and_then(|text| parse_ps(&text, logical_cpus()));
            (total > 0.0).then(|| CpuReading {
                busy_percent: (busy / total * 100.0).clamp(0.0, 100.0),
                top_process: top.as_ref().and_then(|top| top.top_process.clone()),
                top_process_percent: top.and_then(|top| top.top_process_percent),
            })
        });
    let mut power = linux::linux_power(
        std::path::Path::new("/sys/class/power_supply"),
        std::path::Path::new("/proc/acpi/button/lid"),
    );
    let inhibitors = run(
        "systemd-inhibit",
        &["--list", "--no-pager", "--no-legend", "--what=sleep:idle"],
    )
    .and_then(|text| linux::parse_inhibitors(&text));
    let idle = run(
        "loginctl",
        &["show-logind", "-p", "IdleAction", "-p", "IdleActionUSec"],
    )
    .and_then(|text| linux::parse_idle_sleep(&text));
    if inhibitors.is_some() || idle.is_some() {
        let reading = power.get_or_insert_with(PowerReading::default);
        reading.sleep_prevented = inhibitors;
        reading.idle_sleep_minutes = idle;
    }
    let thermal = linux::read_thermal_counters(
        std::path::Path::new("/sys/devices/system/cpu"),
        &mut source.last_thermal,
    );
    HostReading {
        disk: Probe::from_option(statvfs_disk(&source.disk_path)),
        memory,
        memory_amount: meminfo.as_deref().and_then(linux::parse_meminfo_memory),
        cpu: Probe::from_option(cpu),
        power: power.map_or(Probe::Unsupported, Probe::Value),
        network: read("/proc/net/route").map_or(Probe::Unavailable, |text| {
            let interface = linux::parse_proc_net_route(&text);
            Probe::Value(NetworkReading {
                reachable: interface.is_some(),
                interface,
            })
        }),
        thermal,
    }
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
fn platform_sample(source: &mut SystemSource) -> HostReading {
    HostReading {
        disk: Probe::from_option(statvfs_disk(&source.disk_path)),
        ..HostReading::unsupported()
    }
}

#[cfg(windows)]
fn platform_sample(source: &mut SystemSource) -> HostReading {
    let on_battery = windows::power_status().and_then(|status| status.on_battery);
    let idle = run(
        "powercfg.exe",
        &["/query", "SCHEME_CURRENT", "SUB_SLEEP", "STANDBYIDLE"],
    )
    .and_then(|text| windows::parse_idle_sleep(&text, on_battery));
    let sleep =
        run("powercfg.exe", &["/requests"]).and_then(|text| windows::parse_sleep_requests(&text));
    let power = windows::power_status().map(|mut reading| {
        reading.sleep_prevented = sleep;
        reading.idle_sleep_minutes = idle;
        reading
    });
    let swap = run(
        "powershell.exe",
        &["-NoProfile", "-NonInteractive", "-Command",
          "(Get-CimInstance Win32_PageFileUsage | Measure-Object -Property CurrentUsage -Sum).Sum"],
    ).and_then(|text| windows::parse_pagefile_mib(&text));
    HostReading {
        disk: Probe::from_option(windows::disk(&source.disk_path)),
        memory: windows::memory(swap).map_or(Probe::Unavailable, Probe::Value),
        memory_amount: system_memory(),
        cpu: windows::cpu(&mut source.last_windows_cpu).map_or(Probe::Unavailable, Probe::Value),
        power: power.map_or(Probe::Unavailable, Probe::Value),
        network: windows::default_route(),
        ..HostReading::unsupported()
    }
}

#[cfg(all(not(unix), not(windows)))]
fn platform_sample(_source: &mut SystemSource) -> HostReading {
    HostReading::unsupported()
}

/// The real per-core reader for the live CPU feed (HS2-CPFBWP): macOS `host_processor_info`, Linux
/// `/proc/stat` `cpuN` lines, Windows `NtQuerySystemInformation` processor performance entries
/// (HS2-EN52GE). Other platforms have none, so the feed answers `unsupported`.
pub(crate) struct SystemCoreSource;

impl super::live_cpu::CoreSource for SystemCoreSource {
    fn ticks(&mut self) -> Option<Vec<(u64, u64)>> {
        platform_core_ticks()
    }

    fn topology(&mut self) -> super::core_kind::CoreTopology {
        super::core_kind::system_topology()
    }
}

/// Whether this platform has a per-core reader.
pub(crate) const fn core_ticks_supported() -> bool {
    cfg!(any(target_os = "macos", target_os = "linux", windows))
}

#[cfg(target_os = "macos")]
fn platform_core_ticks() -> Option<Vec<(u64, u64)>> {
    // `processor_cpu_load_info` order: user, system, idle, nice.
    const USER: usize = 0;
    const SYSTEM: usize = 1;
    const IDLE: usize = 2;
    const NICE: usize = 3;
    let states = libc::CPU_STATE_MAX as usize;
    // libc marks its Mach port accessors deprecated; libSystem exports both as functions.
    unsafe extern "C" {
        fn mach_host_self() -> libc::host_t;
        fn mach_task_self() -> libc::vm_map_t;
    }
    // One host port for the process: `mach_host_self` adds a user reference per call.
    static HOST: std::sync::OnceLock<libc::host_t> = std::sync::OnceLock::new();
    // SAFETY: `mach_host_self` has no preconditions.
    let host = *HOST.get_or_init(|| unsafe { mach_host_self() });
    let mut count: libc::natural_t = 0;
    let mut info: libc::processor_info_array_t = std::ptr::null_mut();
    let mut info_count: libc::mach_msg_type_number_t = 0;
    // SAFETY: every out pointer is writable; on success the kernel hands back an allocation of
    // `info_count` integers that we release below.
    let result = unsafe {
        libc::host_processor_info(
            host,
            libc::PROCESSOR_CPU_LOAD_INFO,
            &mut count,
            &mut info,
            &mut info_count,
        )
    };
    if result != libc::KERN_SUCCESS || info.is_null() {
        return None;
    }
    // SAFETY: the kernel returned `info_count` initialised integers at `info`.
    let values = unsafe { std::slice::from_raw_parts(info, info_count as usize) };
    let cores = values
        .chunks_exact(states)
        .take(count as usize)
        .map(|core| {
            // The tick counters are unsigned 32-bit values carried in `integer_t`.
            let tick = |index: usize| u64::from(core[index] as u32);
            let busy = tick(USER) + tick(SYSTEM) + tick(NICE);
            (busy, busy + tick(IDLE))
        })
        .collect::<Vec<_>>();
    // SAFETY: `info` and its size are exactly what `host_processor_info` allocated in this task.
    unsafe {
        libc::vm_deallocate(
            mach_task_self(),
            info as libc::vm_address_t,
            (info_count as usize * std::mem::size_of::<libc::integer_t>()) as libc::vm_size_t,
        );
    }
    (!cores.is_empty()).then_some(cores)
}

#[cfg(target_os = "linux")]
fn platform_core_ticks() -> Option<Vec<(u64, u64)>> {
    std::fs::read_to_string("/proc/stat")
        .ok()
        .and_then(|text| linux::parse_proc_stat_cores(&text))
}

#[cfg(windows)]
fn platform_core_ticks() -> Option<Vec<(u64, u64)>> {
    windows::core_ticks()
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn platform_core_ticks() -> Option<Vec<(u64, u64)>> {
    None
}

// ---- Capacity readings (HS2-J8PRTV) ------------------------------------------------------
// Shared physical-memory readers and on-demand orchestration capacity readers.

/// Memory a new process could use without swapping, and the machine's physical memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MemoryAmount {
    pub(crate) free_bytes: u64,
    pub(crate) total_bytes: u64,
}

/// macOS: `vm_stat` pages that are free, speculative or inactive, and the physical memory
/// `sysconf` reports.
#[cfg(target_os = "macos")]
pub(crate) fn system_memory() -> Option<MemoryAmount> {
    Some(MemoryAmount {
        free_bytes: run("vm_stat", &[]).and_then(|text| macos::parse_vm_stat(&text))?,
        total_bytes: hotsheet_terminals::physical_memory_bytes()?,
    })
}

/// Linux: `/proc/meminfo` `MemAvailable` and `MemTotal`.
#[cfg(target_os = "linux")]
pub(crate) fn system_memory() -> Option<MemoryAmount> {
    std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|text| linux::parse_meminfo_memory(&text))
}

/// Windows (HS2-4A5AV7): `GlobalMemoryStatusEx` available and total physical memory.
#[cfg(windows)]
pub(crate) fn system_memory() -> Option<MemoryAmount> {
    windows::physical_memory()
}

/// No free-memory reader on this platform: the value stays unknown.
#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub(crate) fn system_memory() -> Option<MemoryAmount> {
    None
}

/// Whole-machine busy percent between two per-core tick readings `window` apart. `None`
/// where the platform has no tick reader or a reading failed.
#[cfg(not(windows))]
pub(crate) fn system_cpu_percent(window: std::time::Duration) -> Option<f64> {
    let before = platform_core_ticks()?;
    std::thread::sleep(window);
    let after = platform_core_ticks()?;
    super::live_cpu::frame_values(&before, &after).map(|(busy, _)| busy)
}

/// Windows (HS2-4A5AV7): whole-machine busy percent between two `GetSystemTimes`
/// readings `window` apart.
#[cfg(windows)]
pub(crate) fn system_cpu_percent(window: std::time::Duration) -> Option<f64> {
    let before = windows::system_times()?;
    std::thread::sleep(window);
    let after = windows::system_times()?;
    windows::cpu_delta(before, after)
}

/// Free and total bytes of the volume holding `path`.
pub(crate) fn system_disk(path: &std::path::Path) -> Option<DiskReading> {
    #[cfg(unix)]
    {
        statvfs_disk(path)
    }
    #[cfg(windows)]
    {
        windows::disk(path)
    }
    #[cfg(all(not(unix), not(windows)))]
    {
        let _ = path;
        None
    }
}

/// Resident bytes of each process tree rooted at one of `roots`, from one `ps` listing of
/// ids and sizes only. A root that is not running, or a platform without this `ps`, has no
/// entry.
/// On Windows (HS2-4A5AV7) the tree comes from a Toolhelp process snapshot and each
/// member's working set from `K32GetProcessMemoryInfo`.
pub(crate) fn system_resident_bytes(roots: &[u32]) -> std::collections::HashMap<u32, u64> {
    if roots.is_empty() {
        return std::collections::HashMap::new();
    }
    #[cfg(windows)]
    {
        windows::resident_bytes(roots)
    }
    #[cfg(not(windows))]
    {
        if !cfg!(any(target_os = "macos", target_os = "linux")) {
            return std::collections::HashMap::new();
        }
        run("ps", &["-A", "-o", "pid=,ppid=,rss="])
            .map(|text| parse_ps_resident(&text, roots))
            .unwrap_or_default()
    }
}

/// `ps -A -o pid=,ppid=,rss=`: each root's resident kilobytes summed over the root and
/// every descendant, in bytes.
#[cfg_attr(windows, allow(dead_code))] // HS2-4A5AV7: Windows reads the tree from Toolhelp.
pub(crate) fn parse_ps_resident(text: &str, roots: &[u32]) -> std::collections::HashMap<u32, u64> {
    let mut edges = Vec::new();
    let mut sizes = std::collections::HashMap::new();
    for line in text.lines() {
        let mut fields = line.split_whitespace().map(str::parse::<u64>);
        let (Some(Ok(pid)), Some(Ok(parent)), Some(Ok(rss_kib))) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let (Ok(pid), Ok(parent)) = (u32::try_from(pid), u32::try_from(parent)) else {
            continue;
        };
        sizes.insert(pid, rss_kib.saturating_mul(1024));
        edges.push((pid, parent));
    }
    sum_trees(&process_trees(&edges, roots), &sizes)
}

/// HS2-4A5AV7: the members of each process tree rooted at one of `roots`, from
/// `(pid, parent)` rows. A root that is not listed has no entry. Each pid is a member
/// once even when the rows are inconsistent: a process listed as its own parent (the
/// Windows System Idle process) or a cycle through a reused pid ends the walk.
pub(crate) fn process_trees(
    edges: &[(u32, u32)],
    roots: &[u32],
) -> std::collections::HashMap<u32, Vec<u32>> {
    let mut listed = std::collections::HashSet::new();
    let mut children: std::collections::HashMap<u32, Vec<u32>> = std::collections::HashMap::new();
    for &(pid, parent) in edges {
        listed.insert(pid);
        if pid != parent {
            children.entry(parent).or_default().push(pid);
        }
    }
    let mut trees = std::collections::HashMap::new();
    for root in roots {
        if !listed.contains(root) {
            continue;
        }
        let (mut members, mut pending) = (Vec::new(), vec![*root]);
        let mut seen = std::collections::HashSet::new();
        while let Some(pid) = pending.pop() {
            if !seen.insert(pid) {
                continue;
            }
            members.push(pid);
            pending.extend(children.get(&pid).into_iter().flatten());
        }
        trees.insert(*root, members);
    }
    trees
}

/// HS2-4A5AV7: each tree's bytes, summed over its members. A member without a size (it
/// exited, or could not be read) counts as 0 and does not drop its tree.
pub(crate) fn sum_trees(
    trees: &std::collections::HashMap<u32, Vec<u32>>,
    sizes: &std::collections::HashMap<u32, u64>,
) -> std::collections::HashMap<u32, u64> {
    trees
        .iter()
        .map(|(root, members)| {
            let total = members.iter().fold(0_u64, |total, pid| {
                total.saturating_add(sizes.get(pid).copied().unwrap_or(0))
            });
            (*root, total)
        })
        .collect()
}

#[cfg_attr(not(windows), allow(dead_code))] // HS2-MEQ46T: pure Windows parsers run in every host's unit suite.
pub(crate) mod windows {
    use super::MemoryReading;
    #[cfg(windows)]
    use super::{CpuReading, DiskReading, NetworkReading, PowerReading, Probe};
    #[cfg(windows)]
    use std::os::windows::ffi::OsStrExt;
    #[cfg(windows)]
    use windows_sys::Wdk::System::SystemInformation::{
        NtQuerySystemInformation, SystemProcessorPerformanceInformation,
    };
    #[cfg(windows)]
    use windows_sys::Win32::Foundation::FILETIME;
    #[cfg(windows)]
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetBestRoute2, MIB_IPFORWARD_ROW2};
    #[cfg(windows)]
    use windows_sys::Win32::Networking::WinSock::{
        AF_INET, IN_ADDR, IN_ADDR_0, SOCKADDR_IN, SOCKADDR_INET,
    };
    #[cfg(windows)]
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    #[cfg(windows)]
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    #[cfg(windows)]
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    #[cfg(windows)]
    use windows_sys::Win32::System::Threading::{
        ALL_PROCESSOR_GROUPS, GetActiveProcessorCount, GetSystemTimes,
    };
    #[cfg(windows)]
    use windows_sys::Win32::System::WindowsProgramming::SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION;

    /// HS2-4A5AV7: free and total physical memory, from the two `MEMORYSTATUSEX` fields.
    /// Zero total or more available than installed is not a reading.
    pub(crate) fn memory_amount(available: u64, total: u64) -> Option<super::MemoryAmount> {
        (total > 0 && available <= total).then_some(super::MemoryAmount {
            free_bytes: available,
            total_bytes: total,
        })
    }

    #[cfg(windows)]
    pub(super) fn physical_memory() -> Option<super::MemoryAmount> {
        let mut status = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: dwLength names the complete writable status structure.
        if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
            return None;
        }
        memory_amount(status.ullAvailPhys, status.ullTotalPhys)
    }

    /// HS2-4A5AV7: idle, kernel and user 100 ns ticks since boot.
    #[cfg(windows)]
    pub(super) fn system_times() -> Option<(u64, u64, u64)> {
        let (mut idle, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        // SAFETY: all three FILETIME buffers are writable.
        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
            return None;
        }
        Some((ticks(idle), ticks(kernel), ticks(user)))
    }

    /// HS2-EN52GE: cumulative `(busy, total)` 100 ns ticks of each logical processor, in OS
    /// order, from `SystemProcessorPerformanceInformation` (no subprocess).
    #[cfg(windows)]
    pub(super) fn core_ticks() -> Option<Vec<(u64, u64)>> {
        // SAFETY: GetActiveProcessorCount has no preconditions.
        let active = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) } as usize;
        if active == 0 {
            return None;
        }
        let entry = std::mem::size_of::<SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION>();
        // Room for every active processor: the call reports only the calling thread's group.
        let mut entries = vec![SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION::default(); active];
        let mut returned = 0_u32;
        // SAFETY: the buffer holds `active` writable entries and its byte length is passed.
        let status = unsafe {
            NtQuerySystemInformation(
                SystemProcessorPerformanceInformation,
                entries.as_mut_ptr().cast(),
                u32::try_from(entry * active).ok()?,
                &mut returned,
            )
        };
        if status < 0 {
            return None;
        }
        entries.truncate((returned as usize / entry).min(active));
        let times: Vec<_> = entries
            .iter()
            .map(|core| (core.IdleTime, core.KernelTime, core.UserTime))
            .collect();
        processor_ticks(&times, active)
    }

    /// HS2-EN52GE: each processor's `(busy, total)` from its cumulative `(idle, kernel, user)`
    /// times, where kernel time includes idle time. A machine with more processors than the
    /// reading covers (more than one processor group), or any negative or inconsistent entry,
    /// is no reading: a partial machine would misstate the whole-machine percent.
    pub(crate) fn processor_ticks(
        times: &[(i64, i64, i64)],
        active: usize,
    ) -> Option<Vec<(u64, u64)>> {
        if times.is_empty() || times.len() != active {
            return None;
        }
        times
            .iter()
            .map(|&(idle, kernel, user)| {
                let (idle, kernel, user) = (
                    u64::try_from(idle).ok()?,
                    u64::try_from(kernel).ok()?,
                    u64::try_from(user).ok()?,
                );
                let busy = (kernel.checked_sub(idle)?).checked_add(user)?;
                Some((busy, kernel.checked_add(user)?))
            })
            .collect()
    }

    /// HS2-4A5AV7: `(pid, parent)` of every process, from one Toolhelp snapshot. Ids only:
    /// the executable name the entry also carries is not read.
    #[cfg(windows)]
    fn process_edges() -> Option<Vec<(u32, u32)>> {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        };
        // SAFETY: a process snapshot takes no pointers; the handle is closed below.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
            return None;
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut edges = Vec::new();
        // SAFETY: the snapshot is open and dwSize names the writable entry.
        let mut more = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
        while more {
            edges.push((entry.th32ProcessID, entry.th32ParentProcessID));
            // SAFETY: as above.
            more = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
        }
        // SAFETY: the snapshot handle is owned here and closed once.
        unsafe { CloseHandle(snapshot) };
        Some(edges)
    }

    /// HS2-4A5AV7: one process's working set in bytes, `None` when it cannot be opened.
    #[cfg(windows)]
    fn working_set(pid: u32) -> Option<u64> {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::ProcessStatus::{
            K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        // SAFETY: OpenProcess takes no pointers; a null handle is checked.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if process.is_null() {
            return None;
        }
        let mut counters = PROCESS_MEMORY_COUNTERS {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            ..Default::default()
        };
        // SAFETY: the handle is open and cb names the writable counters structure.
        let ok = unsafe { K32GetProcessMemoryInfo(process, &mut counters, counters.cb) } != 0;
        // SAFETY: the process handle is owned here and closed once.
        unsafe { CloseHandle(process) };
        ok.then(|| u64::try_from(counters.WorkingSetSize).unwrap_or(u64::MAX))
    }

    /// HS2-4A5AV7: the working set of each process tree rooted at one of `roots`. Only the
    /// trees' members are opened.
    #[cfg(windows)]
    pub(super) fn resident_bytes(roots: &[u32]) -> std::collections::HashMap<u32, u64> {
        let Some(edges) = process_edges() else {
            return std::collections::HashMap::new();
        };
        let trees = super::process_trees(&edges, roots);
        let sizes = trees
            .values()
            .flatten()
            .filter_map(|pid| working_set(*pid).map(|bytes| (*pid, bytes)))
            .collect();
        super::sum_trees(&trees, &sizes)
    }

    #[cfg(windows)]
    pub(super) fn disk(path: &std::path::Path) -> Option<DiskReading> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let (mut available, mut total) = (0, 0);
        // SAFETY: the path is NUL-terminated and both output pointers are writable.
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut available,
                &mut total,
                std::ptr::null_mut(),
            )
        };
        (ok != 0).then_some(DiskReading {
            free_bytes: available,
            total_bytes: total,
        })
    }

    #[cfg(windows)]
    pub(super) fn memory(swap_used_bytes: Option<u64>) -> Option<MemoryReading> {
        let mut status = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: dwLength names the complete writable status structure.
        if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
            return None;
        }
        memory_reading(swap_used_bytes)
    }

    pub(crate) fn memory_reading(swap_used_bytes: Option<u64>) -> Option<MemoryReading> {
        // Without a pagefile reading, neither metric in MemoryReading is known.
        Some(MemoryReading {
            // Memory load is not the OS memory-pressure level; do not guess one from it.
            pressure: None,
            swap_used_bytes: Some(swap_used_bytes?),
        })
    }

    #[cfg(windows)]
    fn ticks(time: FILETIME) -> u64 {
        (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
    }

    #[cfg(windows)]
    pub(super) fn cpu(previous: &mut Option<(u64, u64, u64)>) -> Option<CpuReading> {
        let now = system_times()?;
        let before = previous.replace(now)?;
        cpu_delta(before, now).map(|busy_percent| CpuReading {
            busy_percent,
            top_process: None,
            top_process_percent: None,
        })
    }

    #[cfg(windows)]
    pub(super) fn power_status() -> Option<PowerReading> {
        let mut status = SYSTEM_POWER_STATUS::default();
        // SAFETY: status is a writable SYSTEM_POWER_STATUS buffer.
        if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
            return None;
        }
        Some(PowerReading {
            on_battery: match status.ACLineStatus {
                0 => Some(true),
                1 => Some(false),
                _ => None,
            },
            battery_percent: (status.BatteryLifePercent <= 100)
                .then_some(u64::from(status.BatteryLifePercent)),
            lid_closed: None,
            sleep_prevented: None,
            idle_sleep_minutes: None,
        })
    }

    #[cfg(windows)]
    pub(super) fn default_route() -> Probe<NetworkReading> {
        let destination = SOCKADDR_INET {
            Ipv4: SOCKADDR_IN {
                sin_family: AF_INET,
                sin_addr: IN_ADDR {
                    S_un: IN_ADDR_0 {
                        S_addr: u32::from_ne_bytes([1, 1, 1, 1]),
                    },
                },
                ..Default::default()
            },
        };
        let (mut route, mut source) = (MIB_IPFORWARD_ROW2::default(), SOCKADDR_INET::default());
        // SAFETY: the destination and output structures are initialized and valid for the call.
        let status = unsafe {
            GetBestRoute2(
                std::ptr::null(),
                0,
                std::ptr::null(),
                &destination,
                0,
                &mut route,
                &mut source,
            )
        };
        if status == 0 {
            // A more-specific selected route does not tell us whether a default also exists.
            if route.DestinationPrefix.PrefixLength != 0 {
                return Probe::Unavailable;
            }
            return Probe::Value(NetworkReading {
                reachable: true,
                interface: Some(format!("if#{}", route.InterfaceIndex)),
            });
        }
        // ERROR_NETWORK_UNREACHABLE and ERROR_HOST_UNREACHABLE mean there is no usable route.
        if matches!(status, 1231 | 1232) {
            return Probe::Value(NetworkReading {
                reachable: false,
                interface: None,
            });
        }
        Probe::Unavailable
    }

    pub(crate) fn parse_pagefile_mib(text: &str) -> Option<u64> {
        let text = text.trim();
        if text.is_empty() {
            return Some(0);
        }
        text.parse::<u64>().ok()?.checked_mul(1024 * 1024)
    }

    pub(crate) fn parse_sleep_requests(text: &str) -> Option<bool> {
        let mut in_sleep_section = false;
        let mut saw_system = false;
        let mut held = false;
        for line in text.lines().map(str::trim) {
            if line.ends_with(':') {
                in_sleep_section = matches!(line, "SYSTEM:" | "AWAYMODE:");
                saw_system |= line == "SYSTEM:";
            }
            if in_sleep_section
                && ["[PROCESS]", "[DRIVER]", "[SERVICE]"]
                    .iter()
                    .any(|tag| line.starts_with(tag))
            {
                held = true;
            }
        }
        saw_system.then_some(held)
    }

    pub(crate) fn parse_idle_sleep(text: &str, on_battery: Option<bool>) -> Option<u64> {
        let label = if on_battery? {
            "Current DC Power Setting Index:"
        } else {
            "Current AC Power Setting Index:"
        };
        let hex = text
            .lines()
            .find_map(|line| line.trim().strip_prefix(label))?
            .trim()
            .strip_prefix("0x")?;
        let seconds = u64::from(u32::from_str_radix(hex, 16).ok()?);
        Some(if seconds == 0 {
            0
        } else {
            seconds.div_ceil(60)
        })
    }

    pub(crate) fn cpu_delta(before: (u64, u64, u64), now: (u64, u64, u64)) -> Option<f64> {
        if now.0 < before.0 || now.1 < before.1 || now.2 < before.2 {
            return None;
        }
        let idle = now.0 - before.0;
        let total = (now.1 - before.1).checked_add(now.2 - before.2)?;
        (total > 0 && idle <= total)
            .then_some(((total - idle) as f64 / total as f64 * 100.0).clamp(0.0, 100.0))
    }
}

// ---- pure parsers ------------------------------------------------------------------------

/// `ps -A -o %cpu=,comm=`: whole-machine busy share and the busiest process's executable name.
#[cfg_attr(not(any(target_os = "macos", target_os = "linux")), allow(dead_code))] // HS2-MEQ46T: only macOS and Linux sample CPU.
pub(crate) fn parse_ps(text: &str, logical_cpus: f64) -> Option<CpuReading> {
    let mut total = 0.0;
    let mut top: Option<(f64, &str)> = None;
    let mut rows = 0;
    for line in text.lines() {
        let line = line.trim();
        let Some((percent, command)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let Ok(percent) = percent.parse::<f64>() else {
            continue;
        };
        rows += 1;
        total += percent;
        if top.is_none_or(|(best, _)| percent > best) {
            top = Some((percent, command.trim()));
        }
    }
    if rows == 0 {
        return None;
    }
    let name = top.map(|(_, command)| {
        command
            .rsplit('/')
            .next()
            .unwrap_or(command)
            .trim()
            .to_string()
    });
    Some(CpuReading {
        busy_percent: (total / logical_cpus.max(1.0)).clamp(0.0, 100.0),
        top_process: name.filter(|name| !name.is_empty()),
        top_process_percent: top.map(|(percent, _)| percent),
    })
}

/// macOS tool output. Parsed and unit-tested on every host; read only on macOS.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // HS2-DTAVQA: tested on every host.
pub(crate) mod macos {
    use super::{Level, ThermalReading};

    /// `sysctl -n kern.memorystatus_vm_pressure_level`: 1 normal, 2 warn, 4 critical.
    pub(crate) fn parse_pressure_level(text: &str) -> Option<Level> {
        match text.trim() {
            "1" => Some(Level::Normal),
            "2" => Some(Level::Warning),
            "4" => Some(Level::Critical),
            _ => None,
        }
    }

    /// A size such as `1334.38M` in bytes.
    fn parse_size(text: &str) -> Option<u64> {
        let text = text.trim();
        let (number, unit) = text.split_at(text.find(|c: char| c.is_ascii_alphabetic())?);
        let scale = match unit {
            "K" => 1024.0,
            "M" => 1024.0 * 1024.0,
            "G" => 1024.0 * 1024.0 * 1024.0,
            _ => return None,
        };
        let value = number.parse::<f64>().ok()?;
        (value >= 0.0).then_some((value * scale) as u64)
    }

    /// `vm_stat` (HS2-J8PRTV): the bytes a new process could use without swapping, which
    /// are the free, speculative and inactive pages at the page size the header states.
    pub(crate) fn parse_vm_stat(text: &str) -> Option<u64> {
        let header = text.lines().next()?;
        let page = header
            .split("page size of ")
            .nth(1)?
            .split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()?;
        let pages = |name: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(name))?
                .trim()
                .trim_end_matches('.')
                .parse::<u64>()
                .ok()
        };
        let available = pages("Pages free:")?
            .saturating_add(pages("Pages inactive:")?)
            .saturating_add(pages("Pages speculative:").unwrap_or(0));
        (page > 0).then(|| available.saturating_mul(page))
    }

    /// `sysctl -n vm.swapusage`: `total = 3072.00M  used = 1334.38M  free = …`.
    pub(crate) fn parse_swapusage(text: &str) -> Option<u64> {
        let rest = &text[text.find("used = ")? + "used = ".len()..];
        parse_size(rest.split_whitespace().next()?)
    }

    /// `pmset -g batt`: whether the Mac draws from its battery and the battery's charge. A desktop
    /// Mac reports AC power and no battery line.
    pub(crate) fn parse_pmset_batt(text: &str) -> (Option<bool>, Option<u64>) {
        let on_battery = if text.contains("'Battery Power'") {
            Some(true)
        } else if text.contains("'AC Power'") || text.contains("'UPS Power'") {
            Some(false)
        } else {
            None
        };
        let percent = text.lines().find_map(|line| {
            let (before, _) = line.split_once("%;")?;
            before
                .rsplit(|c: char| !c.is_ascii_digit())
                .next()?
                .parse::<u64>()
                .ok()
                .filter(|percent| *percent <= 100)
        });
        (on_battery, percent)
    }

    /// `pmset -g assertions`: whether a system-wide sleep-prevention assertion is held.
    pub(crate) fn parse_sleep_assertions(text: &str) -> Option<bool> {
        let mut seen = false;
        let mut held = false;
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            let (Some(name), Some(count), None) = (parts.next(), parts.next(), parts.next()) else {
                continue;
            };
            if matches!(name, "PreventUserIdleSystemSleep" | "PreventSystemSleep") {
                let Ok(count) = count.parse::<u64>() else {
                    continue;
                };
                seen = true;
                held |= count > 0;
            }
        }
        seen.then_some(held)
    }

    /// `pmset -g`: the `sleep` (idle system sleep) timer in minutes.
    pub(crate) fn parse_pmset_sleep(text: &str) -> Option<u64> {
        text.lines().find_map(|line| {
            let mut parts = line.split_whitespace();
            (parts.next()? == "sleep")
                .then(|| parts.next()?.parse::<u64>().ok())
                .flatten()
        })
    }

    /// `ioreg -r -k AppleClamshellState`: whether the lid is closed. A Mac without a lid has no key.
    pub(crate) fn parse_clamshell(text: &str) -> Option<bool> {
        text.lines().find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == "\"AppleClamshellState\"").then(|| value.trim() == "Yes")
        })
    }

    /// `pmset -g therm`: whether the OS records thermal or performance throttling.
    pub(crate) fn parse_therm(text: &str) -> Option<ThermalReading> {
        let speed_limit = text.lines().find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == "CPU_Speed_Limit")
                .then(|| value.trim().parse::<u64>().ok())
                .flatten()
        });
        let warning_recorded = text.lines().any(|line| {
            let line = line.to_ascii_lowercase();
            line.contains("warning level") && !line.contains("no ") && !line.contains("error")
        });
        let clear = text.contains("No thermal warning level has been recorded");
        if speed_limit.is_none() && !warning_recorded && !clear {
            return None;
        }
        Some(ThermalReading {
            throttled: warning_recorded || speed_limit.is_some_and(|limit| limit < 100),
            cpu_speed_limit: speed_limit,
        })
    }

    /// Classify a `route -n get default` run: success is a route, "not in table" is none, and
    /// anything else is unknown (`None`).
    pub(crate) fn route_verdict(
        success: bool,
        stdout: &str,
        stderr: &str,
    ) -> Option<super::NetworkReading> {
        if success {
            return Some(super::NetworkReading {
                reachable: true,
                interface: parse_route_interface(stdout),
            });
        }
        (stderr.contains("not in table") || stdout.contains("not in table")).then_some(
            super::NetworkReading {
                reachable: false,
                interface: None,
            },
        )
    }

    /// `route -n get default`: the default route's interface.
    pub(crate) fn parse_route_interface(text: &str) -> Option<String> {
        text.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            (key.trim() == "interface").then(|| value.trim().to_string())
        })
    }
}

/// Linux `/proc` and `/sys` files. Parsed and unit-tested on every host; read only on Linux.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))] // HS2-DTAVQA: tested on every host.
pub(crate) mod linux {
    use super::{Level, PowerReading, Probe, ThermalReading};
    use std::collections::BTreeMap;

    /// Linux `/proc/pressure/memory`: `full avg60` at or above 10 is critical, `some avg60` at or
    /// above 20 a warning.
    pub(crate) fn parse_proc_pressure(text: &str) -> Option<Level> {
        let avg60 = |kind: &str| {
            text.lines()
                .find(|line| line.starts_with(kind))?
                .split_whitespace()
                .find_map(|field| field.strip_prefix("avg60="))?
                .parse::<f64>()
                .ok()
        };
        let some = avg60("some")?;
        Some(if avg60("full").unwrap_or(0.0) >= 10.0 {
            Level::Critical
        } else if some >= 20.0 {
            Level::Warning
        } else {
            Level::Normal
        })
    }

    /// Linux `/proc/meminfo`: swap in use, in bytes.
    pub(crate) fn parse_meminfo_swap(text: &str) -> Option<u64> {
        let kib = |name: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(name))?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()
        };
        Some(
            kib("SwapTotal:")?
                .saturating_sub(kib("SwapFree:")?)
                .saturating_mul(1024),
        )
    }

    /// Linux `/proc/meminfo` (HS2-J8PRTV): `MemAvailable` and `MemTotal`, in bytes. A kernel
    /// without `MemAvailable` leaves the reading unknown rather than approximating it.
    pub(crate) fn parse_meminfo_memory(text: &str) -> Option<super::MemoryAmount> {
        let kib = |name: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(name))?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()
        };
        Some(super::MemoryAmount {
            free_bytes: kib("MemAvailable:")?.saturating_mul(1024),
            total_bytes: kib("MemTotal:")?.saturating_mul(1024),
        })
    }

    /// Linux `/proc/stat`: the aggregate `cpu` line's busy and total jiffies.
    pub(crate) fn parse_proc_stat(text: &str) -> Option<(u64, u64)> {
        parse_cpu_line(text.lines().find(|line| line.starts_with("cpu "))?)
    }

    /// Each `cpuN` line of `/proc/stat` (HS2-CPFBWP): every core's busy and total jiffies, in order.
    pub(crate) fn parse_proc_stat_cores(text: &str) -> Option<Vec<(u64, u64)>> {
        let cores = text
            .lines()
            .filter(|line| {
                line.strip_prefix("cpu")
                    .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
            })
            .map(parse_cpu_line)
            .collect::<Option<Vec<_>>>()?;
        (!cores.is_empty()).then_some(cores)
    }

    /// One `/proc/stat` CPU line as busy and total jiffies.
    fn parse_cpu_line(line: &str) -> Option<(u64, u64)> {
        let values: Vec<u64> = line
            .split_whitespace()
            .skip(1)
            .filter_map(|value| value.parse().ok())
            .collect();
        if values.len() < 4 {
            return None;
        }
        let total: u64 = values.iter().sum();
        // idle + iowait are not busy.
        let idle = values[3] + values.get(4).copied().unwrap_or(0);
        Some((total.saturating_sub(idle), total))
    }

    /// Linux `/proc/net/route`: the interface of an up default route (destination `00000000`).
    pub(crate) fn parse_proc_net_route(text: &str) -> Option<String> {
        text.lines().skip(1).find_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let (interface, destination, flags) = (fields.first()?, fields.get(1)?, fields.get(3)?);
            let up = u32::from_str_radix(flags, 16).ok()? & 0x1 != 0;
            (*destination == "00000000" && up).then(|| (*interface).to_string())
        })
    }

    /// Only a blocking sleep inhibitor prevents sleep. A delay inhibitor does not.
    pub(crate) fn parse_inhibitors(text: &str) -> Option<bool> {
        let mut blocked = false;
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let fields: Vec<_> = line.split_whitespace().collect();
            if fields.first() == Some(&"WHO") || line.contains("inhibitors listed") {
                continue;
            }
            let Some(mode) = fields.last() else { continue };
            if !matches!(*mode, "block" | "delay" | "block-weak") {
                return None;
            }
            blocked |= *mode != "delay";
        }
        Some(blocked)
    }

    /// `loginctl show-logind`: an explicit suspend action and its idle delay. Other desktop
    /// power managers may override this, so absent or unknown policy remains unavailable.
    pub(crate) fn parse_idle_sleep(text: &str) -> Option<u64> {
        let field = |key: &str| text.lines().find_map(|line| line.strip_prefix(key));
        let action = field("IdleAction=")?;
        let micros = field("IdleActionUSec=")?.parse::<u64>().ok()?;
        match action {
            "ignore" => Some(0),
            "sleep" | "suspend" | "hibernate" | "hybrid-sleep" | "suspend-then-hibernate" => {
                Some(micros.div_ceil(60_000_000).max(1))
            }
            _ => None,
        }
    }

    /// Throttle counters are cumulative. The first sample establishes a baseline; a later
    /// increase is evidence of throttling, while a reset re-baselines without a false alert.
    pub(crate) fn thermal_verdict(
        previous: &mut Option<BTreeMap<String, u64>>,
        now: BTreeMap<String, u64>,
    ) -> Probe<ThermalReading> {
        if now.is_empty() {
            *previous = None;
            return Probe::Unsupported;
        }
        let throttled = previous.as_ref().map(|before| {
            now.iter()
                .any(|(key, count)| before.get(key).is_some_and(|old| count > old))
        });
        *previous = Some(now);
        throttled.map_or(Probe::Unavailable, |throttled| {
            Probe::Value(ThermalReading {
                throttled,
                cpu_speed_limit: None,
            })
        })
    }

    pub(crate) fn read_thermal_counters(
        cpus: &std::path::Path,
        previous: &mut Option<BTreeMap<String, u64>>,
    ) -> Probe<ThermalReading> {
        let Ok(entries) = std::fs::read_dir(cpus) else {
            return Probe::Unavailable;
        };
        let mut now = BTreeMap::new();
        for entry in entries {
            let Ok(entry) = entry else {
                return Probe::Unavailable;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with("cpu") || !name[3..].bytes().all(|byte| byte.is_ascii_digit()) {
                continue;
            }
            for counter in ["core_throttle_count", "package_throttle_count"] {
                let path = entry.path().join("thermal_throttle").join(counter);
                match std::fs::read_to_string(&path) {
                    Ok(text) => {
                        let Ok(count) = text.trim().parse::<u64>() else {
                            return Probe::Unavailable;
                        };
                        now.insert(format!("{name}/{counter}"), count);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => return Probe::Unavailable,
                }
            }
        }
        thermal_verdict(previous, now)
    }

    /// Linux power from `/sys/class/power_supply` and the ACPI lid. `None` when the machine reports
    /// no power supply at all. Sleep policy is added by the platform sampler.
    pub(crate) fn linux_power(
        supplies: &std::path::Path,
        lids: &std::path::Path,
    ) -> Option<PowerReading> {
        let read = |path: std::path::PathBuf| {
            std::fs::read_to_string(path)
                .ok()
                .map(|text| text.trim().to_string())
        };
        let mut any = false;
        let mut mains_online = None;
        let mut battery_percent = None;
        let mut discharging = None;
        for entry in std::fs::read_dir(supplies).ok()?.flatten() {
            let path = entry.path();
            match read(path.join("type")).as_deref() {
                Some("Mains") => {
                    any = true;
                    mains_online = Some(read(path.join("online")).as_deref() == Some("1"));
                }
                Some("Battery") => {
                    any = true;
                    battery_percent =
                        read(path.join("capacity")).and_then(|value| value.parse().ok());
                    discharging = Some(read(path.join("status")).as_deref() == Some("Discharging"));
                }
                _ => {}
            }
        }
        if !any {
            return None;
        }
        let lid_closed = std::fs::read_dir(lids).ok().and_then(|entries| {
            entries
                .flatten()
                .find_map(|entry| read(entry.path().join("state")))
                .map(|state| state.contains("closed"))
        });
        Some(PowerReading {
            on_battery: match (mains_online, discharging) {
                (Some(true), _) => Some(false),
                (_, Some(discharging)) => Some(discharging),
                (Some(false), None) => None,
                (None, None) => None,
            },
            battery_percent,
            lid_closed,
            sleep_prevented: None,
            idle_sleep_minutes: None,
        })
    }
}

#[cfg(all(test, windows))]
#[path = "source_tests.rs"]
mod tests;
