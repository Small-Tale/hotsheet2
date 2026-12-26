//! HS2-DTAVQA: parsers over captured tool output, the evaluator's transition matrix and
//! hysteresis, and the routes plus cursor replay through the real router.

use super::source::{
    self, CpuReading, DiskReading, HostReading, HostSource, MemoryReading, NetworkReading,
    PowerReading, Probe, ThermalReading,
};
use super::{Emission, HostIdentity, Level, Monitor, RECOVERY_SAMPLES, SNAPSHOT_MIN_INTERVAL_MS};
use hotsheet_ticketing::host_health::{HostHealthThresholds, default_thresholds};

const GIB: u64 = 1024 * 1024 * 1024;
const MINUTE: u64 = 60_000;
const T0: u64 = 1_793_000_000_000;

fn host() -> HostIdentity {
    HostIdentity {
        name: "studio".into(),
        os: "macos",
        arch: "aarch64",
    }
}

/// A healthy Mac on AC power: plenty of disk, no pressure, idle CPU, network up.
fn healthy() -> HostReading {
    HostReading {
        disk: Probe::Value(DiskReading {
            free_bytes: 500 * GIB,
            total_bytes: 1000 * GIB,
        }),
        memory: Probe::Value(MemoryReading {
            pressure: Some(Level::Normal),
            swap_used_bytes: Some(GIB),
        }),
        memory_amount: None,
        cpu: Probe::Value(CpuReading {
            busy_percent: 12.0,
            top_process: Some("node".into()),
            top_process_percent: Some(30.0),
        }),
        power: Probe::Value(PowerReading {
            on_battery: Some(false),
            battery_percent: Some(100),
            lid_closed: Some(false),
            sleep_prevented: Some(true),
            idle_sleep_minutes: Some(0),
        }),
        network: Probe::Value(NetworkReading {
            reachable: true,
            interface: Some("en0".into()),
        }),
        thermal: Probe::Value(ThermalReading {
            throttled: false,
            cpu_speed_limit: None,
        }),
    }
}

fn with_disk(free_gib: u64) -> HostReading {
    HostReading {
        disk: Probe::Value(DiskReading {
            free_bytes: free_gib * GIB,
            total_bytes: 1000 * GIB,
        }),
        ..healthy()
    }
}

fn crossings(emissions: &[Emission]) -> Vec<(&'static str, &'static str)> {
    emissions
        .iter()
        .filter(|emission| emission.id != "snapshot")
        .map(|emission| (emission.id, emission.status))
        .collect()
}

// ---- parsers -----------------------------------------------------------------------------

#[test]
fn windows_host_health_parsers_preserve_unknown_and_changed_values() {
    use source::windows;
    assert_eq!(
        windows::memory_reading(None),
        None,
        "missing pagefile data is unavailable, not normal"
    );
    assert_eq!(
        windows::memory_reading(Some(0)),
        Some(MemoryReading {
            pressure: None,
            swap_used_bytes: Some(0)
        })
    );
    assert_eq!(windows::parse_pagefile_mib("1024\r\n"), Some(GIB));
    assert_eq!(windows::parse_pagefile_mib("\r\n"), Some(0));
    assert_eq!(windows::parse_pagefile_mib("not a number"), None);
    assert_eq!(windows::parse_pagefile_mib("18446744073709551615"), None);

    let clear = "DISPLAY:\r\nNone.\r\nSYSTEM:\r\nNone.\r\nAWAYMODE:\r\nNone.\r\n";
    let held = "DISPLAY:\r\nNone.\r\nSYSTEM:\r\n[PROCESS] \\Device\\HarddiskVolume1\\agent.exe\r\nAWAYMODE:\r\nNone.\r\n";
    assert_eq!(windows::parse_sleep_requests(clear), Some(false));
    assert_eq!(windows::parse_sleep_requests(held), Some(true));
    assert_eq!(
        windows::parse_sleep_requests("SYSTEM:\r\n[SERVICE] synthetic-service\r\n"),
        Some(true),
        "Windows services can hold sleep assertions"
    );
    assert_eq!(
        windows::parse_sleep_requests(
            "SYSTEM:\r\nNone.\r\nAWAYMODE:\r\n[DRIVER] synthetic-driver\r\n"
        ),
        Some(true)
    );
    assert_eq!(windows::parse_sleep_requests("unrecognized output"), None);

    let timer = "Current AC Power Setting Index: 0x00000708\r\nCurrent DC Power Setting Index: 0x00000384\r\n";
    assert_eq!(windows::parse_idle_sleep(timer, Some(false)), Some(30));
    assert_eq!(windows::parse_idle_sleep(timer, Some(true)), Some(15));
    assert_eq!(windows::parse_idle_sleep(timer, None), None);
    assert_eq!(
        windows::parse_idle_sleep("Current AC Power Setting Index: 0x0000001e", Some(false)),
        Some(1)
    );
    assert_eq!(
        windows::parse_idle_sleep("Current AC Power Setting Index: 0x00000000", Some(false)),
        Some(0)
    );
    assert_eq!(windows::parse_idle_sleep("malformed", Some(false)), None);
    assert_eq!(windows::cpu_delta((1, 10, 10), (3, 20, 20)), Some(90.0));
    assert_eq!(windows::cpu_delta((1, 10, 10), (1, 10, 10)), None);
    assert_eq!(windows::cpu_delta((3, 10, 10), (1, 20, 20)), None);
}

#[test]
fn linux_sleep_and_thermal_readers_rebaseline_and_fail_closed() {
    use std::collections::BTreeMap;
    assert_eq!(
        source::linux::parse_inhibitors("0 inhibitors listed.\n"),
        Some(false)
    );
    assert_eq!(
        source::linux::parse_inhibitors("sleep 1000 agent 1000 app block\n"),
        Some(true)
    );
    assert_eq!(
        source::linux::parse_inhibitors("sleep 1000 agent 1000 app delay\n"),
        Some(false)
    );
    assert_eq!(source::linux::parse_inhibitors("sleep garbled\n"), None);
    assert_eq!(
        source::linux::parse_idle_sleep("IdleAction=ignore\nIdleActionUSec=0\n"),
        Some(0)
    );
    assert_eq!(
        source::linux::parse_idle_sleep("IdleAction=suspend\nIdleActionUSec=900000000\n"),
        Some(15)
    );
    assert_eq!(
        source::linux::parse_idle_sleep("IdleAction=sleep\nIdleActionUSec=30000000\n"),
        Some(1)
    );
    assert_eq!(
        source::linux::parse_idle_sleep("IdleAction=lock\nIdleActionUSec=900000000\n"),
        None
    );

    let root = tempfile::tempdir().unwrap();
    let cpu = root.path().join("cpu0/thermal_throttle");
    std::fs::create_dir_all(&cpu).unwrap();
    let counter = cpu.join("core_throttle_count");
    std::fs::write(&counter, "3\n").unwrap();
    let mut last = None;
    assert_eq!(
        source::linux::read_thermal_counters(root.path(), &mut last),
        Probe::Unavailable
    );
    std::fs::write(&counter, "4\n").unwrap();
    assert_eq!(
        source::linux::read_thermal_counters(root.path(), &mut last),
        Probe::Value(ThermalReading {
            throttled: true,
            cpu_speed_limit: None
        })
    );
    std::fs::write(&counter, "1\n").unwrap();
    assert_eq!(
        source::linux::read_thermal_counters(root.path(), &mut last),
        Probe::Value(ThermalReading {
            throttled: false,
            cpu_speed_limit: None
        })
    );
    std::fs::write(&counter, "bad\n").unwrap();
    assert_eq!(
        source::linux::read_thermal_counters(root.path(), &mut last),
        Probe::Unavailable
    );
    std::fs::remove_file(&counter).unwrap();
    assert_eq!(
        source::linux::read_thermal_counters(root.path(), &mut last),
        Probe::Unsupported
    );
    assert_eq!(last, None::<BTreeMap<String, u64>>);
}

#[test]
fn macos_tool_output_parses_into_readings() {
    assert_eq!(
        source::macos::parse_pressure_level("1\n"),
        Some(Level::Normal)
    );
    assert_eq!(
        source::macos::parse_pressure_level("2"),
        Some(Level::Warning)
    );
    assert_eq!(
        source::macos::parse_pressure_level("4"),
        Some(Level::Critical)
    );
    assert_eq!(source::macos::parse_pressure_level("7"), None);
    assert_eq!(
        source::macos::parse_swapusage(
            "total = 3072.00M  used = 1334.38M  free = 1737.62M  (encrypted)"
        ),
        Some((1334.38 * 1024.0 * 1024.0) as u64)
    );
    assert_eq!(
        source::macos::parse_swapusage("total = 0.00M  used = 0.00M  free = 0.00M"),
        Some(0)
    );
    assert_eq!(source::macos::parse_swapusage("garbage"), None);

    let ps = " 56.0 /System/Library/Frameworks/ATS.framework/Support/fontd\n 31.3 node\n  0.0 /usr/sbin/cron\nnot-a-row\n";
    let cpu = source::parse_ps(ps, 10.0).unwrap();
    assert!((cpu.busy_percent - 8.73).abs() < 0.01, "{cpu:?}");
    assert_eq!(
        cpu.top_process.as_deref(),
        Some("fontd"),
        "basename only, no path"
    );
    assert_eq!(cpu.top_process_percent, Some(56.0));
    assert_eq!(source::parse_ps("", 8.0), None);
    // A saturated machine clamps at 100.
    assert_eq!(
        source::parse_ps("900.0 cc\n", 4.0).unwrap().busy_percent,
        100.0
    );

    let laptop_ac = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=25493603)\t100%; charged; 0:00 remaining present: true\n";
    assert_eq!(
        source::macos::parse_pmset_batt(laptop_ac),
        (Some(false), Some(100))
    );
    let laptop_battery = "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=1)\t17%; discharging; 0:41 remaining present: true\n";
    assert_eq!(
        source::macos::parse_pmset_batt(laptop_battery),
        (Some(true), Some(17))
    );
    assert_eq!(
        source::macos::parse_pmset_batt("Now drawing from 'AC Power'\n"),
        (Some(false), None),
        "a desktop Mac has no battery line"
    );
    assert_eq!(source::macos::parse_pmset_batt(""), (None, None));

    let assertions = "Assertion status system-wide:\n   BackgroundTask                 0\n   PreventSystemSleep             0\n   PreventUserIdleSystemSleep     1\nListed by owning process:\n   pid 37408(caffeinate): [0x1] 00:02:05 PreventUserIdleSystemSleep named: \"caffeinate\"\n";
    assert_eq!(
        source::macos::parse_sleep_assertions(assertions),
        Some(true)
    );
    assert_eq!(
        source::macos::parse_sleep_assertions(
            "   PreventSystemSleep             0\n   PreventUserIdleSystemSleep     0\n"
        ),
        Some(false)
    );
    assert_eq!(source::macos::parse_sleep_assertions("nothing"), None);

    let pmset = " standby              1\n sleep                0 (sleep prevented by caffeinate, powerd)\n displaysleep         10\n";
    assert_eq!(source::macos::parse_pmset_sleep(pmset), Some(0));
    assert_eq!(source::macos::parse_pmset_sleep(" sleep 15\n"), Some(15));
    assert_eq!(source::macos::parse_pmset_sleep(" displaysleep 10\n"), None);

    let ioreg = "      \"AppleClamshellCausesSleep\" = Yes\n      \"AppleClamshellState\" = Yes\n";
    assert_eq!(source::macos::parse_clamshell(ioreg), Some(true));
    assert_eq!(
        source::macos::parse_clamshell("      \"AppleClamshellState\" = No\n"),
        Some(false)
    );
    assert_eq!(source::macos::parse_clamshell(""), None, "no lid (desktop)");

    let clear = "Note: No thermal warning level has been recorded\nNote: No performance warning level has been recorded\n";
    assert_eq!(
        source::macos::parse_therm(clear),
        Some(ThermalReading {
            throttled: false,
            cpu_speed_limit: None
        })
    );
    let limited = "CPU_Scheduler_Limit \t= 100\nCPU_Available_CPUs \t= 8\nCPU_Speed_Limit \t= 70\n";
    assert_eq!(
        source::macos::parse_therm(limited),
        Some(ThermalReading {
            throttled: true,
            cpu_speed_limit: Some(70)
        })
    );
    assert_eq!(
        source::macos::parse_therm("Thermal warning level set to 2.\n").map(|t| t.throttled),
        Some(true)
    );
    // A sandboxed or failing pmset reports errors only: unavailable, not "normal".
    assert_eq!(
        source::macos::parse_therm(
            "Error:Failed to get thermal warning level with error code 0xe00002bc\n"
        ),
        None
    );

    let route =
        "   route to: default\ndestination: default\n    gateway: 192.168.1.1\n  interface: en0\n";
    assert_eq!(
        source::macos::parse_route_interface(route).as_deref(),
        Some("en0")
    );
    assert_eq!(
        source::macos::route_verdict(true, route, ""),
        Some(NetworkReading {
            reachable: true,
            interface: Some("en0".into())
        })
    );
    assert_eq!(
        source::macos::route_verdict(
            false,
            "",
            "route: writing to routing socket: not in table\n"
        ),
        Some(NetworkReading {
            reachable: false,
            interface: None
        }),
        "only the kernel's answer means offline"
    );
    assert_eq!(
        source::macos::route_verdict(false, "", "route: socket: Operation not permitted\n"),
        None,
        "a sandboxed or failing tool is unavailable, never offline"
    );
}

#[test]
fn linux_proc_and_sys_files_parse_into_readings() {
    let pressure = "some avg10=0.00 avg60=1.50 avg300=0.00 total=0\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n";
    assert_eq!(
        source::linux::parse_proc_pressure(pressure),
        Some(Level::Normal)
    );
    assert_eq!(
        source::linux::parse_proc_pressure(
            "some avg10=1 avg60=25.0 avg300=1 total=1\nfull avg10=0 avg60=2.0 avg300=0 total=0\n"
        ),
        Some(Level::Warning)
    );
    assert_eq!(
        source::linux::parse_proc_pressure(
            "some avg10=1 avg60=40.0 avg300=1 total=1\nfull avg10=0 avg60=12.0 avg300=0 total=0\n"
        ),
        Some(Level::Critical)
    );
    assert_eq!(source::linux::parse_proc_pressure(""), None);

    let meminfo = "MemTotal: 100 kB\nSwapTotal:       2048 kB\nSwapFree:        1024 kB\n";
    assert_eq!(
        source::linux::parse_meminfo_swap(meminfo),
        Some(1024 * 1024)
    );
    assert_eq!(source::linux::parse_meminfo_swap("MemTotal: 1 kB\n"), None);

    assert_eq!(
        source::linux::parse_proc_stat("cpu  10 0 10 70 10 0 0 0 0 0\ncpu0 1 1 1 1\n"),
        Some((20, 100))
    );
    assert_eq!(source::linux::parse_proc_stat("intr 1\n"), None);

    let route = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\nlo\t0000007F\t00000000\t0001\t0\t0\t0\t000000FF\neth0\t00000000\t0101A8C0\t0003\t0\t0\t100\t00000000\n";
    assert_eq!(
        source::linux::parse_proc_net_route(route).as_deref(),
        Some("eth0")
    );
    let down = "Iface\tDestination\tGateway \tFlags\neth0\t00000000\t0101A8C0\t0002\n";
    assert_eq!(
        source::linux::parse_proc_net_route(down),
        None,
        "a down route"
    );

    let root = tempfile::tempdir().unwrap();
    let supplies = root.path().join("power_supply");
    let lids = root.path().join("lid");
    std::fs::create_dir_all(supplies.join("AC")).unwrap();
    std::fs::create_dir_all(supplies.join("BAT0")).unwrap();
    std::fs::create_dir_all(lids.join("LID0")).unwrap();
    std::fs::write(supplies.join("AC/type"), "Mains\n").unwrap();
    std::fs::write(supplies.join("AC/online"), "0\n").unwrap();
    std::fs::write(supplies.join("BAT0/type"), "Battery\n").unwrap();
    std::fs::write(supplies.join("BAT0/capacity"), "42\n").unwrap();
    std::fs::write(supplies.join("BAT0/status"), "Discharging\n").unwrap();
    std::fs::write(lids.join("LID0/state"), "state:      closed\n").unwrap();
    let power = source::linux::linux_power(&supplies, &lids).unwrap();
    assert_eq!(power.on_battery, Some(true));
    assert_eq!(power.battery_percent, Some(42));
    assert_eq!(power.lid_closed, Some(true));
    assert_eq!(
        power.sleep_prevented, None,
        "no Linux reader: unknown, not false"
    );
    std::fs::write(supplies.join("AC/online"), "1\n").unwrap();
    assert_eq!(
        source::linux::linux_power(&supplies, &lids)
            .unwrap()
            .on_battery,
        Some(false)
    );
    let empty = root.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    assert_eq!(
        source::linux::linux_power(&empty, &lids),
        None,
        "no supplies: unsupported"
    );
}

// ---- evaluator ---------------------------------------------------------------------------

#[test]
fn a_healthy_first_sample_is_all_normal_and_announces_one_snapshot() {
    let mut monitor = Monitor::new(host());
    let emissions = monitor.observe(healthy(), T0, &default_thresholds());
    assert_eq!(
        emissions,
        vec![Emission {
            id: "snapshot",
            status: "normal",
            reason: None
        }]
    );
    let snapshot = monitor.snapshot();
    assert_eq!(snapshot.level, Level::Normal);
    assert_eq!(snapshot.host.name, "studio");
    assert!(snapshot.sampled_at.is_some());
    assert_eq!(snapshot.signals.disk.free_bytes, Some(500 * GIB));
    assert_eq!(snapshot.signals.cpu.top_process.as_deref(), Some("node"));
    // The same coarse values again announce nothing (dark cockpit, quiet bus).
    assert!(
        monitor
            .observe(healthy(), T0 + MINUTE, &default_thresholds())
            .is_empty()
    );
}

#[test]
fn disk_crossings_escalate_at_once_and_recover_only_after_a_margin_and_three_samples() {
    // Free-space thresholds only (warn < 20 GiB, critical < 5 GiB): these synthetic jumps would
    // otherwise also fit a time-to-full projection.
    let thresholds = HostHealthThresholds {
        disk_warning_hours_to_full: 0,
        disk_critical_hours_to_full: 0,
        ..default_thresholds()
    };
    let mut monitor = Monitor::new(host());
    let mut now = T0;
    let mut step = |monitor: &mut Monitor, free: u64| {
        now += MINUTE;
        crossings(&monitor.observe(with_disk(free), now, &thresholds))
    };
    assert!(step(&mut monitor, 100).is_empty());
    assert_eq!(step(&mut monitor, 19), vec![("disk", "warning")]);
    assert_eq!(monitor.snapshot().level, Level::Warning);
    assert_eq!(
        monitor.snapshot().signals.disk.header.reason,
        Some("low_free_space")
    );
    // Normal -> critical skips nothing: escalation is immediate.
    assert_eq!(step(&mut monitor, 4), vec![("disk", "critical")]);
    // Oscillating around the critical line (5 GiB, margin to 5.5) never flaps.
    for free in [5, 4, 5, 4, 5] {
        assert!(step(&mut monitor, free).is_empty(), "flapped at {free} GiB");
    }
    assert_eq!(
        monitor.snapshot().signals.disk.header.status,
        super::Status::Critical
    );
    // Recovered past the margin: three consecutive samples before it drops to warning.
    for _ in 1..RECOVERY_SAMPLES {
        assert!(step(&mut monitor, 10).is_empty());
    }
    assert_eq!(step(&mut monitor, 10), vec![("disk", "warning")]);
    // A relapse during recovery resets the count.
    assert!(step(&mut monitor, 30).is_empty());
    assert!(step(&mut monitor, 19).is_empty());
    assert!(step(&mut monitor, 30).is_empty());
    assert!(step(&mut monitor, 30).is_empty());
    assert_eq!(step(&mut monitor, 30), vec![("disk", "normal")]);
    assert_eq!(monitor.snapshot().level, Level::Normal);
    // Empty-then-refill: it can cross again.
    assert_eq!(step(&mut monitor, 3), vec![("disk", "critical")]);
}

#[test]
fn disk_projection_fits_the_trend_and_calls_out_time_to_full() {
    let thresholds = default_thresholds(); // warn under 24 h, critical under 2 h
    let mut monitor = Monitor::new(host());
    // 100 GiB free, losing 2 GiB per minute (120 GiB/h): full in well under an hour.
    let mut emissions = Vec::new();
    for minute in 0..=12 {
        emissions.extend(crossings(&monitor.observe(
            with_disk(100 - 2 * minute),
            T0 + minute * MINUTE,
            &thresholds,
        )));
    }
    let disk = &monitor.snapshot().signals.disk;
    let rate = disk.consumption_bytes_per_hour.unwrap() as f64 / GIB as f64;
    assert!((rate - 120.0).abs() < 1.0, "{rate}");
    let hours = disk.hours_to_full.unwrap();
    assert!((hours - 76.0 / 120.0).abs() < 0.1, "{hours}");
    assert_eq!(emissions, vec![("disk", "critical")]);
    assert_eq!(disk.header.reason, Some("projected_full"));

    // Too short a span projects nothing.
    let mut fresh = Monitor::new(host());
    fresh.observe(with_disk(100), T0, &thresholds);
    fresh.observe(with_disk(90), T0 + MINUTE, &thresholds);
    assert_eq!(fresh.snapshot().signals.disk.hours_to_full, None);
    assert_eq!(
        fresh.snapshot().signals.disk.consumption_bytes_per_hour,
        None
    );

    // Growing free space consumes nothing; a zero projection threshold disables it.
    let mut growing = Monitor::new(host());
    for minute in 0..=12 {
        growing.observe(with_disk(100 + minute), T0 + minute * MINUTE, &thresholds);
    }
    assert_eq!(
        growing.snapshot().signals.disk.consumption_bytes_per_hour,
        Some(0)
    );
    assert_eq!(growing.snapshot().signals.disk.hours_to_full, None);
    let disabled = HostHealthThresholds {
        disk_warning_hours_to_full: 0,
        disk_critical_hours_to_full: 0,
        ..thresholds
    };
    let mut quiet = Monitor::new(host());
    let mut emitted = Vec::new();
    for minute in 0..=12 {
        emitted.extend(crossings(&quiet.observe(
            with_disk(100 - 2 * minute),
            T0 + minute * MINUTE,
            &disabled,
        )));
    }
    assert!(emitted.is_empty(), "{emitted:?}");
}

/// Free bytes for a fractional GiB amount.
fn disk_gib(free_gib: f64) -> HostReading {
    HostReading {
        disk: Probe::Value(DiskReading {
            free_bytes: (free_gib * GIB as f64) as u64,
            total_bytes: 1000 * GIB,
        }),
        ..healthy()
    }
}

/// A deterministic ±`amplitude` GiB wobble, standing in for temp-file churn.
fn wobble(minute: u64, amplitude: f64) -> f64 {
    match minute % 4 {
        0 => amplitude,
        1 => -amplitude,
        2 => amplitude / 2.0,
        _ => -amplitude / 2.0,
    }
}

#[test]
fn disk_trend_stays_steady_through_bursty_writes_hs2_y2hgy9() {
    // 60 GiB free, really losing 3 GiB/h (full in ~20 h, a warning), while a build writes and
    // then deletes 20 GiB every 45 minutes. The old one-hour least-squares fit swung the
    // estimate between a few hours and a day; the robust trend holds it near the truth.
    let thresholds = default_thresholds();
    let mut monitor = Monitor::new(host());
    let mut statuses = Vec::new();
    let mut worst_ratio: f64 = 1.0;
    for minute in 0..=8 * 60_u64 {
        let trend = 60.0 - 3.0 * minute as f64 / 60.0;
        let burst = if minute % 45 >= 30 && minute % 45 < 34 {
            20.0
        } else {
            0.0
        };
        let free = trend - burst + wobble(minute, 0.3);
        monitor.observe(disk_gib(free), T0 + minute * MINUTE, &thresholds);
        let disk = &monitor.snapshot().signals.disk;
        statuses.push(disk.header.status);
        if minute >= 60 && burst == 0.0 {
            let truth = trend / 3.0;
            let hours = disk.hours_to_full.expect("a projection after an hour");
            let ratio = (hours / truth).max(truth / hours);
            worst_ratio = worst_ratio.max(ratio);
        }
    }
    assert!(
        worst_ratio < 1.3,
        "estimate strayed {worst_ratio:.2}x from the truth"
    );
    let rate = monitor
        .snapshot()
        .signals
        .disk
        .consumption_bytes_per_hour
        .unwrap() as f64;
    assert!((rate / GIB as f64 - 3.0).abs() < 0.3, "{rate}");
    // Warning once the trend settles, never critical, and no flapping back to normal.
    assert!(!statuses.contains(&super::Status::Critical), "{statuses:?}");
    let first_warning = statuses
        .iter()
        .position(|status| *status == super::Status::Warning)
        .expect("a 20-hour projection warns");
    assert!(
        statuses[first_warning..]
            .iter()
            .all(|status| *status == super::Status::Warning),
        "the warning flapped"
    );
}

#[test]
fn disk_trend_ignores_idle_periods_and_kept_steps_but_catches_a_sustained_fill_hs2_y2hgy9() {
    let thresholds = default_thresholds();
    // Idle for eight hours with churn: no consumption worth projecting, no callout.
    let mut idle = Monitor::new(host());
    for minute in 0..=8 * 60_u64 {
        let emitted = crossings(&idle.observe(
            disk_gib(200.0 + wobble(minute, 0.5)),
            T0 + minute * MINUTE,
            &thresholds,
        ));
        assert!(
            emitted.is_empty(),
            "idle disk called out at minute {minute}"
        );
        let disk = &idle.snapshot().signals.disk;
        if let Some(hours) = disk.hours_to_full {
            assert!(hours > 24.0 * 30.0, "idle projected full in {hours} h");
        }
    }

    // One 30 GiB write that stays (a checkout or a download) on an otherwise idle disk is not
    // an emergency, whenever it lands in the window.
    let mut step = Monitor::new(host());
    for minute in 0..=8 * 60_u64 {
        let free = if minute < 3 * 60 { 200.0 } else { 170.0 };
        step.observe(disk_gib(free), T0 + minute * MINUTE, &thresholds);
        assert_ne!(
            step.snapshot().signals.disk.header.status,
            super::Status::Critical,
            "a kept step went critical at minute {minute}"
        );
    }

    // Four idle hours, then a sustained fill of 1 GiB a minute with 80 GiB free: the six-hour
    // trend is still mostly idle, but the recent rate projects full in under two hours, so it
    // goes critical within half an hour of the fill starting.
    let mut filling = Monitor::new(host());
    let mut critical_at = None;
    for minute in 0..=5 * 60_u64 {
        let free = if minute < 4 * 60 {
            80.0
        } else {
            80.0 - (minute - 4 * 60) as f64
        };
        let emitted =
            crossings(&filling.observe(disk_gib(free), T0 + minute * MINUTE, &thresholds));
        if emitted.contains(&("disk", "critical")) && critical_at.is_none() {
            critical_at = Some(minute - 4 * 60);
        }
    }
    let critical_at = critical_at.expect("a sustained fill goes critical");
    assert!(
        critical_at <= 30,
        "critical only after {critical_at} minutes"
    );
    assert_eq!(
        filling.snapshot().signals.disk.header.reason,
        Some("projected_full")
    );
}

#[test]
fn disk_trend_keeps_one_point_a_minute_whatever_the_cadence_hs2_y2hgy9() {
    let mut history = std::collections::VecDeque::new();
    // Ten-second samples for seven hours: one point per minute inside six hours survives.
    for tick in 0..=(7 * 60 * 6_u64) {
        super::push_disk_point(&mut history, T0 + tick * 10_000, tick as f64);
    }
    assert!(history.len() <= 6 * 60 + 2, "{}", history.len());
    let newest = history.back().unwrap().0;
    assert_eq!(newest, T0 + 7 * 60 * 6 * 10_000);
    assert!(newest - history.front().unwrap().0 <= 6 * 60 * MINUTE);
    // An even and an odd number of slopes both take the median.
    let points = |values: &[f64]| {
        values
            .iter()
            .enumerate()
            .map(|(index, value)| (T0 + index as u64 * 5 * MINUTE, *value))
            .collect::<std::collections::VecDeque<_>>()
    };
    let odd = super::robust_slope_per_hour(&points(&[0.0, 1.0, 2.0]), u64::MAX).unwrap();
    assert!((odd - 12.0).abs() < 1e-9, "{odd}");
    let even = super::robust_slope_per_hour(&points(&[0.0, 1.0, 2.0, 3.0]), u64::MAX).unwrap();
    assert!((even - 12.0).abs() < 1e-9, "{even}");
}

#[test]
fn cpu_must_stay_busy_for_the_sustain_window_and_a_dip_restarts_it() {
    let thresholds = HostHealthThresholds {
        cpu_sustain_minutes: 3,
        ..default_thresholds()
    };
    let busy = |percent: f64| HostReading {
        cpu: Probe::Value(CpuReading {
            busy_percent: percent,
            top_process: Some("cargo".into()),
            top_process_percent: Some(780.0),
        }),
        ..healthy()
    };
    let mut monitor = Monitor::new(host());
    let mut at = T0;
    let mut tick = |monitor: &mut Monitor, percent: f64| {
        let out = crossings(&monitor.observe(busy(percent), at, &thresholds));
        at += MINUTE;
        out
    };
    assert!(tick(&mut monitor, 95.0).is_empty()); // busy since T0
    assert!(tick(&mut monitor, 95.0).is_empty()); // 1 min
    assert!(tick(&mut monitor, 50.0).is_empty()); // dip resets
    assert!(tick(&mut monitor, 95.0).is_empty());
    assert!(tick(&mut monitor, 95.0).is_empty());
    assert!(tick(&mut monitor, 95.0).is_empty()); // 2 min
    assert_eq!(tick(&mut monitor, 95.0), vec![("cpu", "warning")]); // 3 min
    let cpu = &monitor.snapshot().signals.cpu;
    assert_eq!(cpu.top_process.as_deref(), Some("cargo"));
    assert_eq!(cpu.busy_for_seconds, Some(180));
    assert_eq!(cpu.header.reason, Some("sustained_cpu"));
    // 87% is inside the 5-point margin: still busy, no flap.
    assert!(tick(&mut monitor, 87.0).is_empty());
    for _ in 1..RECOVERY_SAMPLES {
        assert!(tick(&mut monitor, 20.0).is_empty());
    }
    assert_eq!(tick(&mut monitor, 20.0), vec![("cpu", "normal")]);
}

#[test]
fn rbfr94_cpu_history_keeps_twelve_aligned_five_minute_averages_with_gaps() {
    let thresholds = default_thresholds();
    let busy = |percent: f64| HostReading {
        cpu: Probe::Value(CpuReading {
            busy_percent: percent,
            top_process: None,
            top_process_percent: None,
        }),
        ..healthy()
    };
    let bucket = super::CPU_HISTORY_BUCKET_MS;
    let base = T0 - T0 % bucket;
    let mut monitor = Monitor::new(host());
    assert_eq!(
        monitor.snapshot().signals.cpu.history.average_percent,
        vec![None; super::CPU_HISTORY_BUCKETS],
        "empty before the first sample"
    );
    assert_eq!(monitor.snapshot().signals.cpu.history.ends_at, None);
    // Two samples in the first bucket average; the next bucket holds one.
    monitor.observe(busy(10.0), base, &thresholds);
    monitor.observe(busy(30.0), base + MINUTE, &thresholds);
    monitor.observe(busy(50.0), base + bucket, &thresholds);
    let cpu = &monitor.snapshot().signals.cpu.history;
    assert_eq!(cpu.bucket_seconds, 300);
    assert_eq!(cpu.average_percent.len(), 12);
    assert_eq!(cpu.average_percent[10], Some(20.0));
    assert_eq!(cpu.average_percent[11], Some(50.0));
    assert!(cpu.average_percent[..10].iter().all(Option::is_none));
    assert_eq!(cpu.ends_at, super::rfc3339(base + 2 * bucket));

    // A gap (the server was down for 20 minutes) leaves null buckets, not guesses.
    monitor.observe(busy(70.0), base + 5 * bucket, &thresholds);
    let cpu = &monitor.snapshot().signals.cpu.history;
    assert_eq!(
        cpu.average_percent[6..],
        [Some(20.0), Some(50.0), None, None, None, Some(70.0)]
    );

    // An unavailable reader keeps the past and adds nothing.
    monitor.observe(
        HostReading {
            cpu: Probe::Unavailable,
            ..healthy()
        },
        base + 6 * bucket,
        &thresholds,
    );
    assert_eq!(
        monitor.snapshot().signals.cpu.history.average_percent[11],
        Some(70.0)
    );

    // Older than the hour drops off the front.
    monitor.observe(busy(90.0), base + 16 * bucket, &thresholds);
    let cpu = &monitor.snapshot().signals.cpu.history;
    assert_eq!(cpu.average_percent[11], Some(90.0));
    assert_eq!(
        cpu.average_percent[0],
        Some(70.0),
        "the bucket an hour back still shows"
    );
    assert!(cpu.average_percent[1..11].iter().all(Option::is_none));

    // A wall clock stepped backwards restarts the window instead of misplacing buckets.
    monitor.observe(busy(40.0), base, &thresholds);
    let cpu = &monitor.snapshot().signals.cpu.history;
    assert_eq!(cpu.average_percent[11], Some(40.0));
    assert!(cpu.average_percent[..11].iter().all(Option::is_none));
}

// ---- live CPU feed (HS2-CPFBWP) ---------------------------------------------------------

#[test]
fn cpfbwp_frame_values_give_per_core_and_whole_machine_busy() {
    use crate::host_health::live_cpu::frame_values;
    let before = [(100, 1_000), (0, 1_000)];
    let after = [(600, 2_000), (0, 2_000)];
    assert_eq!(frame_values(&before, &after), Some((25.0, vec![50.0, 0.0])));
    // A core went offline: restart the comparison rather than misattribute ticks.
    assert_eq!(frame_values(&before, &after[..1]), None);
    assert_eq!(frame_values(&[], &[]), None);
    // No ticks elapsed: nothing to report.
    assert_eq!(frame_values(&before, &before), None);
    // Counters that went backwards (a wrap) read as idle, never negative.
    assert_eq!(
        frame_values(&[(900, 1_000)], &[(100, 2_000)]),
        Some((0.0, vec![0.0]))
    );
}

#[test]
fn cpfbwp_linux_proc_stat_lists_each_core_in_order() {
    let stat = "cpu  10 0 10 80 0 0 0 0 0 0\ncpu0 5 0 5 40 0 0 0 0 0 0\ncpu1 5 0 5 40 1 0 0 0 0 0\nintr 1 2\n";
    assert_eq!(
        source::linux::parse_proc_stat_cores(stat),
        Some(vec![(10, 50), (10, 51)])
    );
    assert_eq!(source::linux::parse_proc_stat_cores("cpu  1 2 3 4\n"), None);
    assert_eq!(source::linux::parse_proc_stat_cores("cpu0 1 2\n"), None);
}

#[test]
fn en52ge_windows_processor_times_give_busy_and_total_ticks() {
    use source::windows::processor_ticks;
    // Kernel time includes idle time: busy is kernel minus idle plus user.
    assert_eq!(
        processor_ticks(&[(800, 900, 100), (100, 400, 600)], 2),
        Some(vec![(200, 1_000), (900, 1_000)])
    );
    // The reading must cover every active processor: one group of a two-group machine is
    // no reading, never a partial machine.
    assert_eq!(processor_ticks(&[(800, 900, 100)], 2), None);
    assert_eq!(processor_ticks(&[], 0), None);
    // Negative or inconsistent counters are no reading.
    assert_eq!(processor_ticks(&[(-1, 900, 100)], 1), None);
    assert_eq!(processor_ticks(&[(800, 900, -5)], 1), None);
    assert_eq!(processor_ticks(&[(901, 900, 100)], 1), None);
    // The largest counters still fit: two non-negative i64 values never overflow a u64.
    assert_eq!(
        processor_ticks(&[(0, i64::MAX, i64::MAX)], 1),
        Some(vec![(u64::MAX - 1, u64::MAX - 1)])
    );
    // Two readings feed the shared delta math unchanged.
    let before = processor_ticks(&[(800, 900, 100), (100, 400, 600)], 2).unwrap();
    let after = processor_ticks(&[(1_300, 1_400, 100), (100, 600, 900)], 2).unwrap();
    assert_eq!(
        crate::host_health::live_cpu::frame_values(&before, &after),
        Some((50.0, vec![0.0, 100.0]))
    );
}

/// HS2-EN52GE: the real Windows reader covers every logical processor with monotonic ticks, and
/// two readings give percents in range. Runs natively on the Platforms Windows targets.
#[cfg(windows)]
#[test]
fn en52ge_windows_real_core_ticks_cover_every_processor() {
    use crate::host_health::live_cpu::{CoreSource, frame_values};
    assert!(source::core_ticks_supported());
    let mut reader = source::SystemCoreSource;
    let before = reader.ticks().expect("the first per-core reading");
    assert!(!before.is_empty());
    assert!(before.iter().all(|(busy, total)| busy <= total));
    // The ticks need real elapsed time between the two readings, as the live feed's do.
    std::thread::sleep(std::time::Duration::from_millis(250));
    let after = reader.ticks().expect("the second per-core reading");
    assert_eq!(after.len(), before.len());
    for ((busy_before, total_before), (busy_after, total_after)) in before.iter().zip(&after) {
        assert!(busy_after >= busy_before && total_after >= total_before);
    }
    let (busy, cores) = frame_values(&before, &after).expect("ticks elapsed over 250 ms");
    assert!((0.0..=100.0).contains(&busy), "{busy}");
    assert_eq!(cores.len(), before.len());
    assert!(
        cores.iter().all(|core| (0.0..=100.0).contains(core)),
        "{cores:?}"
    );
}

/// Per-core ticks that advance by a fixed step each read: core 0 half busy, core 1 idle. A `None`
/// step fails that read.
struct ScriptedCores {
    reads: u64,
    fail_at: Option<u64>,
}

impl crate::host_health::live_cpu::CoreSource for ScriptedCores {
    fn ticks(&mut self) -> Option<Vec<(u64, u64)>> {
        self.reads += 1;
        if self.fail_at == Some(self.reads) {
            return None;
        }
        Some(vec![
            (50 * self.reads, 100 * self.reads),
            (0, 100 * self.reads),
        ])
    }
}

/// [`ScriptedCores`] that also reports core kinds (HS2-MS8V19) and tier names (HS2-DZT1E2).
struct KindedCores {
    cores: ScriptedCores,
    topology: super::core_kind::CoreTopology,
}

impl crate::host_health::live_cpu::CoreSource for KindedCores {
    fn ticks(&mut self) -> Option<Vec<(u64, u64)>> {
        self.cores.ticks()
    }

    fn topology(&mut self) -> super::core_kind::CoreTopology {
        self.topology.clone()
    }
}

// ---- other disks (HS2-NHK8V8) ------------------------------------------------------------

fn volume(id: &str, label: &str, free_gib: u64) -> source::VolumeReading {
    source::VolumeReading {
        id: id.into(),
        label: label.into(),
        mount: format!("/Volumes/{label}"),
        free_bytes: free_gib * GIB,
        total_bytes: 2000 * GIB,
        manual: false,
    }
}

fn choice(monitor: bool, label: &str) -> hotsheet_ticketing::host_health_disks::DiskChoice {
    hotsheet_ticketing::host_health_disks::DiskChoice {
        monitor,
        label: label.into(),
        mount: format!("/Volumes/{label}"),
        manual: false,
    }
}

fn disk_row<'a>(monitor: &'a Monitor, id: &str) -> &'a super::DiskVolume {
    monitor
        .snapshot()
        .disks
        .iter()
        .find(|disk| disk.id == id)
        .unwrap_or_else(|| panic!("no disk {id}"))
}

#[test]
fn e335aq_the_store_volume_shows_its_os_name_with_a_fallback() {
    let thresholds = default_thresholds();
    let mut monitor = Monitor::new(host());
    monitor.observe(healthy(), T0, &thresholds);
    // Before the sampler names it, the store's volume reads as a plain local disk.
    assert_eq!(disk_row(&monitor, "store").label, "Local disk");
    assert_eq!(
        monitor.snapshot().signals.disk.volume_label.as_deref(),
        Some("Local disk")
    );
    assert!(monitor.set_store_label(Some("Macintosh HD".into())));
    assert!(!monitor.set_store_label(Some("Macintosh HD".into())));
    assert_eq!(disk_row(&monitor, "store").label, "Macintosh HD");
    monitor.observe(healthy(), T0 + 60_000, &thresholds);
    assert_eq!(
        monitor.snapshot().signals.disk.volume_label.as_deref(),
        Some("Macintosh HD")
    );
    // A later sample without a name falls back again.
    assert!(monitor.set_store_label(None));
    assert_eq!(disk_row(&monitor, "store").label, "Local disk");
}

#[test]
fn nhk8v8_an_included_disk_calls_out_while_pending_and_ignored_ones_never_do() {
    use super::{DiskDecision, Status};
    let thresholds = default_thresholds();
    let mut monitor = Monitor::new(host());
    monitor.set_disk_choices(
        [
            ("uuid:A".to_string(), choice(true, "Backup")),
            ("uuid:C".to_string(), choice(false, "Camera")),
            ("uuid:D".to_string(), choice(true, "Archive")),
        ]
        .into(),
    );
    monitor.set_volumes(vec![
        volume("uuid:A", "Backup", 3),
        volume("uuid:B", "Scratch", 1),
        volume("uuid:C", "Camera", 1),
    ]);
    let out = crossings(&monitor.observe(healthy(), T0, &thresholds));
    assert_eq!(out, vec![("disk", "critical")]);
    let disk = &monitor.snapshot().signals.disk;
    assert_eq!(disk.header.reason, Some("low_free_space"));
    assert_eq!(disk.volume_id.as_deref(), Some("uuid:A"));
    assert_eq!(disk.volume_label.as_deref(), Some("Backup"));
    assert_eq!(disk.free_bytes, Some(3 * GIB));
    let ids: Vec<&str> = monitor
        .snapshot()
        .disks
        .iter()
        .map(|disk| disk.id.as_str())
        .collect();
    assert_eq!(ids, ["store", "uuid:A", "uuid:B", "uuid:C", "uuid:D"]);
    let store = disk_row(&monitor, "store");
    assert!(store.store && store.present);
    assert_eq!(store.status, Some(Status::Normal));
    assert_eq!(store.free_bytes, Some(500 * GIB));
    let backup = disk_row(&monitor, "uuid:A");
    assert_eq!(backup.decision, DiskDecision::Included);
    assert_eq!(backup.status, Some(Status::Critical));
    // A newly detected disk waits for a choice; it shows its size but never calls out.
    let scratch = disk_row(&monitor, "uuid:B");
    assert_eq!(scratch.decision, DiskDecision::Pending);
    assert_eq!((scratch.status, scratch.free_bytes), (None, Some(GIB)));
    assert_eq!(
        disk_row(&monitor, "uuid:C").decision,
        DiskDecision::Excluded
    );
    // A saved disk that is not connected keeps its choice and reports nothing.
    let archive = disk_row(&monitor, "uuid:D");
    assert_eq!(
        (archive.present, archive.decision, archive.free_bytes),
        (false, DiskDecision::Included, None)
    );
    assert_eq!(archive.mount.as_deref(), Some("/Volumes/Archive"));

    // Recovery keeps the per-volume margin and three samples, with no second delay on top.
    monitor.set_volumes(vec![
        volume("uuid:A", "Backup", 400),
        volume("uuid:B", "Scratch", 1),
        volume("uuid:C", "Camera", 1),
    ]);
    for minute in 1..RECOVERY_SAMPLES {
        let at = T0 + u64::from(minute) * MINUTE;
        assert!(crossings(&monitor.observe(healthy(), at, &thresholds)).is_empty());
    }
    let at = T0 + u64::from(RECOVERY_SAMPLES) * MINUTE;
    assert_eq!(
        crossings(&monitor.observe(healthy(), at, &thresholds)),
        vec![("disk", "normal")]
    );
    let disk = &monitor.snapshot().signals.disk;
    assert_eq!(disk.volume_id.as_deref(), Some("store"));
    assert_eq!(disk.free_bytes, Some(500 * GIB));
}

#[test]
fn nhk8v8_a_disk_that_leaves_keeps_its_choice_and_resumes_on_reconnect() {
    use super::DiskDecision;
    let thresholds = default_thresholds();
    let mut monitor = Monitor::new(host());
    monitor.set_disk_choices([("uuid:A".to_string(), choice(true, "Backup"))].into());
    monitor.set_volumes(vec![volume("uuid:A", "Backup", 3)]);
    assert_eq!(
        crossings(&monitor.observe(healthy(), T0, &thresholds)),
        vec![("disk", "critical")]
    );
    // Unplugged: the callout goes with it, the choice stays, and clients hear about it.
    monitor.set_volumes(Vec::new());
    let out = monitor.observe(healthy(), T0 + MINUTE, &thresholds);
    assert_eq!(
        crossings(&out),
        vec![("disk", "normal"), ("disks", "changed")]
    );
    let backup = disk_row(&monitor, "uuid:A");
    assert_eq!(
        (backup.present, backup.decision),
        (false, DiskDecision::Included)
    );
    // Reconnected under the same id: monitored again without asking.
    monitor.set_volumes(vec![volume("uuid:A", "Backup", 3)]);
    let out = monitor.observe(healthy(), T0 + 2 * MINUTE, &thresholds);
    assert_eq!(
        crossings(&out),
        vec![("disk", "critical"), ("disks", "changed")]
    );
    assert_eq!(
        disk_row(&monitor, "uuid:A").decision,
        DiskDecision::Included
    );
}

#[test]
fn nhk8v8_a_new_disk_is_announced_once_and_a_choice_applies_at_once() {
    use super::DiskDecision;
    let thresholds = default_thresholds();
    let mut monitor = Monitor::new(host());
    monitor.observe(healthy(), T0, &thresholds);
    monitor.set_volumes(vec![volume("uuid:B", "Scratch", 1)]);
    let out = monitor.observe(healthy(), T0 + MINUTE, &thresholds);
    assert_eq!(crossings(&out), vec![("disks", "changed")]);
    // Still pending: nothing new to announce.
    assert!(crossings(&monitor.observe(healthy(), T0 + 2 * MINUTE, &thresholds)).is_empty());
    assert!(monitor.set_disk_choices([("uuid:B".to_string(), choice(true, "Scratch"))].into()));
    assert_eq!(
        disk_row(&monitor, "uuid:B").decision,
        DiskDecision::Included
    );
    assert!(!monitor.set_disk_choices([("uuid:B".to_string(), choice(true, "Scratch"))].into()));
    let out = monitor.observe(healthy(), T0 + 3 * MINUTE, &thresholds);
    assert_eq!(
        crossings(&out),
        vec![("disk", "critical"), ("disks", "changed")]
    );
}

#[test]
fn memory_follows_os_pressure_and_swap_growth() {
    let thresholds = default_thresholds(); // swap growth warns at 1 GiB/h
    let memory = |pressure: Level, swap_gib: f64| HostReading {
        memory: Probe::Value(MemoryReading {
            pressure: Some(pressure),
            swap_used_bytes: Some((swap_gib * GIB as f64) as u64),
        }),
        ..healthy()
    };
    let mut monitor = Monitor::new(host());
    assert!(crossings(&monitor.observe(memory(Level::Normal, 1.0), T0, &thresholds)).is_empty());
    assert_eq!(
        crossings(&monitor.observe(memory(Level::Critical, 1.0), T0 + MINUTE, &thresholds)),
        vec![("memory", "critical")]
    );
    assert_eq!(
        monitor.snapshot().signals.memory.header.reason,
        Some("pressure")
    );

    // Swap growing 3 GiB/h under normal pressure warns once the fit has a 10-minute span.
    let mut swapping = Monitor::new(host());
    let mut out = Vec::new();
    for minute in 0..=12 {
        out.extend(crossings(&swapping.observe(
            memory(Level::Normal, 1.0 + 0.05 * minute as f64),
            T0 + minute * MINUTE,
            &thresholds,
        )));
    }
    assert_eq!(out, vec![("memory", "warning")]);
    let signal = &swapping.snapshot().signals.memory;
    assert_eq!(signal.header.reason, Some("swap_growth"));
    let growth = signal.swap_growth_bytes_per_hour.unwrap() as f64 / GIB as f64;
    assert!((growth - 3.0).abs() < 0.05, "{growth}");
}

#[test]
fn power_and_sleep_risk_rank_lid_battery_and_assertions() {
    let thresholds = default_thresholds(); // battery critical at 20%
    let power =
        |on_battery: bool, percent: u64, lid: bool, prevented: bool, sleep: u64| HostReading {
            power: Probe::Value(PowerReading {
                on_battery: Some(on_battery),
                battery_percent: Some(percent),
                lid_closed: Some(lid),
                sleep_prevented: Some(prevented),
                idle_sleep_minutes: Some(sleep),
            }),
            ..healthy()
        };
    let verdict = |reading: HostReading| {
        let mut monitor = Monitor::new(host());
        monitor.observe(reading, T0, &thresholds);
        let header = monitor.snapshot().signals.power.header.clone();
        (header.status, header.reason)
    };
    use super::Status::{Critical, Normal, Warning};
    assert_eq!(verdict(power(false, 100, false, true, 0)), (Normal, None));
    // Clamshell on AC with an external display is fine.
    assert_eq!(verdict(power(false, 100, true, false, 0)), (Normal, None));
    assert_eq!(
        verdict(power(false, 100, false, false, 10)),
        (Warning, Some("idle_sleep_allowed"))
    );
    assert_eq!(
        verdict(power(false, 100, false, true, 10)),
        (Normal, None),
        "an assertion holds the machine awake"
    );
    assert_eq!(verdict(power(true, 100, false, true, 0)), (Normal, None));
    assert_eq!(verdict(power(true, 50, false, true, 0)), (Normal, None));
    assert_eq!(
        verdict(power(true, 49, false, true, 0)),
        (Warning, Some("on_battery"))
    );
    assert_eq!(
        verdict(power(true, 20, false, true, 0)),
        (Critical, Some("battery_low"))
    );
    assert_eq!(
        verdict(power(true, 80, true, true, 0)),
        (Critical, Some("lid_closed_on_battery"))
    );
    let unknown_charge = HostReading {
        power: Probe::Value(PowerReading {
            on_battery: Some(true),
            battery_percent: None,
            lid_closed: Some(false),
            sleep_prevented: Some(true),
            idle_sleep_minutes: Some(0),
        }),
        ..healthy()
    };
    assert_eq!(verdict(unknown_charge), (Normal, None));
    // Unknown assertion state (Linux) never claims idle-sleep risk.
    let unknown = HostReading {
        power: Probe::Value(PowerReading {
            on_battery: Some(false),
            idle_sleep_minutes: Some(10),
            ..PowerReading::default()
        }),
        ..healthy()
    };
    assert_eq!(verdict(unknown), (Normal, None));
}

#[test]
fn hs2_z9dayd_battery_warning_recovers_only_after_five_points_and_three_samples() {
    let thresholds = default_thresholds();
    let mut monitor = Monitor::new(host());
    let reading = |percent| HostReading {
        power: Probe::Value(PowerReading {
            on_battery: Some(true),
            battery_percent: Some(percent),
            lid_closed: Some(false),
            sleep_prevented: Some(true),
            idle_sleep_minutes: Some(0),
        }),
        ..healthy()
    };
    let status = |monitor: &Monitor| monitor.snapshot().signals.power.header.status;
    use super::Status::{Normal, Warning};
    monitor.observe(reading(49), T0, &thresholds);
    assert_eq!(status(&monitor), Warning);
    monitor.observe(reading(50), T0 + MINUTE, &thresholds);
    assert_eq!(status(&monitor), Warning);
    monitor.observe(reading(54), T0 + 2 * MINUTE, &thresholds);
    assert_eq!(status(&monitor), Warning);
    monitor.observe(reading(55), T0 + 3 * MINUTE, &thresholds);
    assert_eq!(status(&monitor), Warning);
    monitor.observe(reading(54), T0 + 4 * MINUTE, &thresholds);
    assert_eq!(status(&monitor), Warning, "a relapse resets recovery");
    monitor.observe(reading(55), T0 + 5 * MINUTE, &thresholds);
    monitor.observe(reading(55), T0 + 6 * MINUTE, &thresholds);
    assert_eq!(status(&monitor), Warning);
    monitor.observe(reading(55), T0 + 7 * MINUTE, &thresholds);
    assert_eq!(status(&monitor), Normal);
}

#[test]
fn hs2_z9dayd_idle_sleep_warning_does_not_raise_the_battery_warning_line() {
    let thresholds = default_thresholds();
    let mut monitor = Monitor::new(host());
    let reading = |on_battery, percent, sleep_prevented, idle_sleep_minutes| HostReading {
        power: Probe::Value(PowerReading {
            on_battery: Some(on_battery),
            battery_percent: Some(percent),
            lid_closed: Some(false),
            sleep_prevented: Some(sleep_prevented),
            idle_sleep_minutes: Some(idle_sleep_minutes),
        }),
        ..healthy()
    };
    use super::Status::{Normal, Warning};
    monitor.observe(reading(false, 80, false, 10), T0, &thresholds);
    assert_eq!(monitor.snapshot().signals.power.header.status, Warning);
    assert_eq!(
        monitor.snapshot().signals.power.header.reason,
        Some("idle_sleep_allowed")
    );
    for sample in 1..=3 {
        monitor.observe(
            reading(true, 54, true, 0),
            T0 + sample * MINUTE,
            &thresholds,
        );
        assert_ne!(
            monitor.snapshot().signals.power.header.reason,
            Some("on_battery")
        );
    }
    assert_eq!(monitor.snapshot().signals.power.header.status, Normal);
    monitor.observe(reading(true, 49, true, 0), T0 + 4 * MINUTE, &thresholds);
    assert_eq!(monitor.snapshot().signals.power.header.status, Warning);
    assert_eq!(
        monitor.snapshot().signals.power.header.reason,
        Some("on_battery")
    );
}

#[test]
fn network_and_thermal_callouts() {
    let thresholds = default_thresholds();
    let mut monitor = Monitor::new(host());
    monitor.observe(healthy(), T0, &thresholds);
    let offline = HostReading {
        network: Probe::Value(NetworkReading {
            reachable: false,
            interface: None,
        }),
        thermal: Probe::Value(ThermalReading {
            throttled: true,
            cpu_speed_limit: Some(60),
        }),
        ..healthy()
    };
    assert_eq!(
        crossings(&monitor.observe(offline, T0 + MINUTE, &thresholds)),
        vec![("network", "critical"), ("thermal", "warning")]
    );
    assert_eq!(monitor.snapshot().level, Level::Critical);
    assert_eq!(
        monitor.snapshot().signals.network.header.reason,
        Some("no_default_route")
    );
}

#[test]
fn unsupported_and_unavailable_signals_never_call_out_or_fake_values() {
    let thresholds = default_thresholds();
    let mut monitor = Monitor::new(host());
    let emissions = monitor.observe(HostReading::unsupported(), T0, &thresholds);
    assert_eq!(crossings(&emissions), Vec::<(&str, &str)>::new());
    let snapshot = monitor.snapshot();
    assert_eq!(snapshot.level, Level::Normal);
    for header in snapshot.signals.headers() {
        assert_eq!(header.status, super::Status::Unsupported);
        assert_eq!(header.reason, None);
    }
    assert_eq!(snapshot.signals.disk.free_bytes, None);
    assert_eq!(snapshot.signals.power.on_battery, None);

    // A failing reader does not clear a live callout at once: it needs the recovery samples.
    let mut flaky = Monitor::new(host());
    flaky.observe(with_disk(2), T0, &thresholds);
    let failed = HostReading {
        disk: Probe::Unavailable,
        ..healthy()
    };
    for sample in 1..RECOVERY_SAMPLES {
        assert!(
            crossings(&flaky.observe(failed.clone(), T0 + u64::from(sample) * MINUTE, &thresholds))
                .is_empty()
        );
    }
    assert_eq!(
        crossings(&flaky.observe(failed, T0 + 10 * MINUTE, &thresholds)),
        vec![("disk", "unavailable")]
    );
    assert_eq!(flaky.snapshot().level, Level::Normal);
}

#[test]
fn coarse_snapshot_notices_are_rate_limited_and_confirm_freshness() {
    let thresholds = default_thresholds();
    let mut monitor = Monitor::new(host());
    let snapshots = |emissions: Vec<Emission>| {
        emissions
            .into_iter()
            .filter(|emission| emission.id == "snapshot")
            .count()
    };
    assert_eq!(
        snapshots(monitor.observe(with_disk(500), T0, &thresholds)),
        1
    );
    // Changed coarse value, but inside the rate limit: held back.
    assert_eq!(
        snapshots(monitor.observe(with_disk(400), T0 + MINUTE, &thresholds)),
        0
    );
    // Past the interval with a still-different value: announced.
    assert_eq!(
        snapshots(monitor.observe(
            with_disk(400),
            T0 + SNAPSHOT_MIN_INTERVAL_MS + MINUTE,
            &thresholds
        )),
        1
    );
    // Past the change interval but before the heartbeat and unchanged: quiet.
    assert_eq!(
        snapshots(monitor.observe(
            with_disk(400),
            T0 + 2 * SNAPSHOT_MIN_INTERVAL_MS + MINUTE,
            &thresholds
        )),
        0
    );
    assert_eq!(
        snapshots(monitor.observe(
            with_disk(400),
            T0 + 3 * SNAPSHOT_MIN_INTERVAL_MS + MINUTE,
            &thresholds
        )),
        1
    );
}

#[test]
fn hs2_eqfkm2_ram_amount_is_independent_of_pressure_and_clears_on_missing_samples() {
    let thresholds = default_thresholds();
    let mut monitor = Monitor::new(host());
    let notice =
        |emissions: Vec<Emission>| emissions.iter().any(|emission| emission.id == "snapshot");
    assert!(notice(monitor.observe(healthy(), T0, &thresholds)));
    let reading = HostReading {
        memory: Probe::Unavailable,
        memory_amount: Some(source::MemoryAmount {
            free_bytes: 0,
            total_bytes: 32 * GIB,
        }),
        ..healthy()
    };
    let at = T0 + SNAPSHOT_MIN_INTERVAL_MS;
    assert!(notice(monitor.observe(reading, at, &thresholds)));
    let snapshot = monitor.snapshot();
    assert_eq!(snapshot.signals.memory.available_bytes, Some(0));
    assert_eq!(snapshot.signals.memory.total_bytes, Some(32 * GIB));
    assert_eq!(snapshot.signals.memory.pressure, None);
    assert_eq!(snapshot.level, Level::Normal);
    assert!(snapshot.valid_until_ms.is_some_and(|until| until > at));
    assert!(notice(monitor.observe(
        healthy(),
        at + SNAPSHOT_MIN_INTERVAL_MS,
        &thresholds
    )));
    assert_eq!(monitor.snapshot().signals.memory.available_bytes, None);
    assert_eq!(monitor.snapshot().signals.memory.total_bytes, None);
}

// ---- server ------------------------------------------------------------------------------

mod server {
    use super::*;
    use crate::{AppState, app};
    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use hotsheet_ticketing::{FsStore, StoreMetadata};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    const SECRET: &str = "host-health-secret";

    /// HS2-WFNQKA: the change-ring page after `cursor` (the ring the channels mirror and replay),
    /// shaped `{events, cursor}`.
    fn ring_since(state: &AppState, cursor: u64) -> serde_json::Value {
        use hotsheet_sync::LockExt;
        let (events, overflow, seq) = state.event_log.with_lock(|log| {
            let (events, overflow) = log.since(cursor);
            (events, overflow, log.seq)
        });
        assert!(!overflow);
        serde_json::json!({ "events": events, "cursor": seq })
    }

    fn state() -> (tempfile::TempDir, AppState) {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(dir.path().join("store"), &StoreMetadata::new("HS")).unwrap();
        let state = AppState::new(store, SECRET.into())
            .unwrap()
            .with_machine_home(dir.path().join("machine-home"));
        (dir, state)
    }

    fn request(method: &str, uri: &str, body: Option<&str>) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(uri)
            .header("x-hotsheet-secret", SECRET)
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.map_or(Body::empty(), |body| Body::from(body.to_string())))
            .unwrap()
    }

    async fn json(
        router: &axum::Router,
        method: &str,
        uri: &str,
        body: Option<&str>,
    ) -> (StatusCode, serde_json::Value) {
        let response = router
            .clone()
            .oneshot(request(method, uri, body))
            .await
            .unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        )
    }

    #[tokio::test]
    async fn the_snapshot_route_labels_the_host_and_requires_the_secret() {
        let (_dir, state) = state();
        let router = app(state.clone());
        let anonymous = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/host-health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
        // Before the first sample every signal is unavailable and the level is normal.
        let (status, before) = json(&router, "GET", "/host-health", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(before["sampled_at"], serde_json::Value::Null);
        assert_eq!(before["signals"]["disk"]["status"], "unavailable");
        assert_eq!(before["host"]["os"], std::env::consts::OS);
        assert!(!before["host"]["name"].as_str().unwrap().is_empty());

        super::super::record(&state, with_disk(3), T0, &default_thresholds());
        let (_, after) = json(&router, "GET", "/host-health", None).await;
        assert_eq!(after["level"], "critical");
        assert_eq!(after["signals"]["disk"]["status"], "critical");
        assert_eq!(after["signals"]["disk"]["reason"], "low_free_space");
        assert_eq!(after["signals"]["disk"]["free_bytes"], 3 * GIB);
        assert_eq!(after["signals"]["cpu"]["top_process"], "node");
        // HS2-RBFR94: twelve five-minute buckets on the wire, the newest holding this sample.
        let history = &after["signals"]["cpu"]["history"];
        assert_eq!(history["bucket_seconds"], 300);
        assert_eq!(history["average_percent"].as_array().unwrap().len(), 12);
        assert_eq!(history["average_percent"][11], 12.0);
        assert_eq!(history["average_percent"][0], serde_json::Value::Null);
        assert!(history["ends_at"].is_string());
        assert_eq!(after["signals"]["thermal"]["throttled"], false);
    }

    #[tokio::test]
    async fn hs2_5k3xfw_health_snapshot_is_scoped_versioned_and_matches_the_existing_read() {
        use hotsheet_sync::LockExt;

        let (dir, state) = state();
        let project = dir.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let checkout = state
            .checkout_registry
            .register(&project, None, None, Vec::new())
            .unwrap();
        let router = app(state.clone());
        let exact = format!(
            "/rt/host/poll?protocol=1&wait_ms=0&checkout={}&topic=host_health_snapshot",
            checkout.id
        );
        let (_, before) = json(&router, "GET", &exact, None).await;
        assert_eq!(before["latest"], serde_json::json!([]));
        assert!(
            before["available_topics"]
                .as_array()
                .unwrap()
                .iter()
                .any(|topic| topic == "host_health_snapshot")
        );

        state
            .host_health
            .monitor
            .with_lock(|monitor| monitor.set_volumes(vec![volume("synthetic", "Scratch", 400)]));
        super::super::record(&state, healthy(), T0, &default_thresholds());
        let (_, rest) = json(&router, "GET", "/host-health", None).await;
        let (status, first) = json(&router, "GET", &exact, None).await;
        assert_eq!(status, StatusCode::OK);
        let latest = &first["latest"].as_array().unwrap();
        assert_eq!(latest.len(), 1);
        assert_eq!(latest[0]["topic"], "host_health_snapshot");
        assert_eq!(latest[0]["data"], rest);
        let version = latest[0]["version"].as_u64().unwrap();
        let resume = format!("{exact}&seen={version}:host_health_snapshot");
        let (_, seen) = json(&router, "GET", &resume, None).await;
        assert_eq!(seen["latest"], serde_json::json!([]));

        let (status, updated) = json(
            &router,
            "PUT",
            "/host-health/disks",
            Some(r#"{"id":"synthetic","monitor":true}"#),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (_, next) = json(&router, "GET", &resume, None).await;
        let latest = next["latest"].as_array().unwrap();
        assert_eq!(latest.len(), 1);
        assert_eq!(latest[0]["data"], updated);
        assert!(latest[0]["version"].as_u64().unwrap() > version);

        for uri in [
            "/rt/host/poll?protocol=1&wait_ms=0&topic=host_health_snapshot",
            "/rt/host/poll?protocol=1&wait_ms=0&topic=host_health_snapshot&checkout=absent",
        ] {
            let (status, denied) = json(&router, "GET", uri, None).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(denied["latest"], serde_json::json!([]));
        }
        let wildcard = format!(
            "/rt/host/poll?protocol=1&wait_ms=0&topic=*&checkout={}",
            checkout.id
        );
        let (status, public) = json(&router, "GET", &wildcard, None).await;
        assert_eq!(status, StatusCode::OK);
        let topics: Vec<_> = public["latest"]
            .as_array()
            .unwrap()
            .iter()
            .map(|latest| latest["topic"].as_str().unwrap())
            .collect();
        assert_eq!(topics, ["host_health:"]);
        let anonymous = router
            .oneshot(Request::builder().uri(&exact).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn hs2_tzbfqn_hardware_route_returns_an_unsupported_frame_when_off() {
        use std::time::Duration;

        let (_dir, state) = state();
        let router = app(state);
        let expected = serde_json::json!({
            "seq": 0,
            "status": "unsupported",
            "sampled_at": null,
            "interval_ms": 2000,
            "readings": {
                "disk": { "status": "unsupported", "aggregate": null, "devices": [] },
                "network": { "status": "unsupported", "aggregate": null, "interfaces": [] },
                "gpu": { "status": "unsupported", "summary_percent": null, "devices": [] },
                "memory_bandwidth": {
                    "status": "unsupported",
                    "scope": null,
                    "read_bytes_per_second": null,
                    "write_bytes_per_second": null,
                    "total_bytes_per_second": null
                }
            }
        });

        // No request starts a hardware reader or waits for a new frame while disabled.
        for uri in [
            "/host-health/hardware",
            "/host-health/hardware?after=0&timeout_ms=0",
            "/host-health/hardware?after=0&timeout_ms=18446744073709551615",
            "/host-health/hardware?after=900&timeout_ms=25000",
        ] {
            let (status, frame) =
                tokio::time::timeout(Duration::from_secs(2), json(&router, "GET", uri, None))
                    .await
                    .expect("a disabled sampler does not long poll");
            assert_eq!(status, StatusCode::OK, "{uri}");
            assert_eq!(frame, expected, "{uri}");
        }

        for uri in [
            "/host-health/hardware?after=-1&timeout_ms=0",
            "/host-health/hardware?after=0&timeout_ms=-1",
        ] {
            let (status, _) = json(&router, "GET", uri, None).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}");
        }
    }

    #[tokio::test]
    async fn hs2_5k3xfw_a_follower_without_a_core_reader_gets_the_unsupported_frame() {
        use crate::realtime::{ChannelName, Topics};
        use std::time::Duration;
        let (_dir, state) = state();
        assert!(!state.host_health.live_cpu.has_source());
        crate::host_health::live_cpu::follow_channel_demand(state.clone());
        let topic = crate::host_health::live_cpu::HOST_CPU_TOPIC.to_owned();
        let hub = state.realtime().hub(ChannelName::Host);
        hub.demand().hold([&topic]);
        let topics = Topics::new([topic]).unwrap();
        let unsupported = async {
            loop {
                if let Some(latest) = hub.delta(None, &topics, &Default::default()).latest.first() {
                    return latest.clone();
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let latest = tokio::time::timeout(Duration::from_secs(5), unsupported)
            .await
            .expect("a follower is told the host cannot sample");
        assert_eq!(latest.data["status"], "unsupported");
        assert!(!state.host_health.live_cpu.running());
    }

    #[tokio::test]
    async fn hs2_1w362d_enabled_startup_publishes_cpu_unsupported_without_a_reader() {
        use crate::host_health::live_cpu::HOST_CPU_TOPIC;
        use crate::realtime::{ChannelName, Topics};
        use std::time::Duration;

        let (_dir, state) = state();
        let (sent, _received) = std::sync::mpsc::channel();
        state.spawn_host_health_sampler_with(Box::new(Scripted(sent.clone())), None);
        // Repeated serving startup must keep only one producer registered.
        state.spawn_host_health_sampler_with(Box::new(Scripted(sent)), None);
        let hub = state.realtime().hub(ChannelName::Host);
        let topic = HOST_CPU_TOPIC.to_owned();
        let topics = Topics::new([topic.clone()]).unwrap();
        let mut wake = hub.subscribe_wake();
        assert!(
            hub.delta(None, &topics, &Default::default())
                .latest
                .is_empty()
        );

        hub.demand().hold([&topic]);
        let latest = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let latest = hub.delta(None, &topics, &Default::default()).latest;
                if !latest.is_empty() {
                    return latest;
                }
                wake.changed().await.unwrap();
            }
        })
        .await
        .expect("enabled startup tells a CPU follower when there is no core reader");
        assert_eq!(latest.len(), 1);
        assert_eq!(latest[0].data["status"], "unsupported");
        let (status, http_frame) = json(&app(state.clone()), "GET", "/host-health/cpu", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(latest[0].data, http_frame);
        assert!(!state.host_health.live_cpu.has_source());
        assert!(!state.host_health.live_cpu.running());

        hub.demand().release([&topic]);
        hub.demand().hold([&topic]);
        let replayed = hub.delta(None, &topics, &Default::default()).latest;
        assert_eq!(
            replayed, latest,
            "the next follower receives the same cached frame"
        );
        hub.demand().release([&topic]);
        state.begin_stopping();
    }

    #[tokio::test]
    async fn hs2_1w362d_sampler_off_does_not_register_cpu_demand() {
        use crate::host_health::live_cpu::HOST_CPU_TOPIC;
        use crate::realtime::ChannelName;
        use std::sync::atomic::Ordering;
        use std::time::Duration;

        let (_dir, state) = state();
        state.spawn_host_health_sampler();
        assert!(!state.host_health.started.load(Ordering::SeqCst));
        assert!(!state.host_health.live_cpu.has_source());

        let hub = state.realtime().hub(ChannelName::Host);
        let topic = HOST_CPU_TOPIC.to_owned();
        let mut wake = hub.subscribe_wake();
        hub.demand().hold([&topic]);
        assert!(
            tokio::time::timeout(Duration::from_millis(150), wake.changed())
                .await
                .is_err()
        );
        hub.demand().release([&topic]);
        state.begin_stopping();
    }

    #[tokio::test]
    async fn hs2_5k3xfw_a_host_channel_subscriber_alone_runs_the_cpu_sampler() {
        use crate::realtime::{ChannelName, Topics};
        use std::time::Duration;
        let (_dir, state) = state();
        let live = &state.host_health.live_cpu;
        live.set_timing(
            Duration::from_millis(40),
            Duration::from_millis(10),
            Duration::from_millis(300),
        );
        let (sent, _received) = std::sync::mpsc::channel();
        state.spawn_host_health_sampler_with(
            Box::new(Scripted(sent)),
            Some(Box::new(super::ScriptedCores {
                reads: 0,
                fail_at: None,
            })),
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!live.running(), "nobody follows the topic yet");

        // A socket follows the topic: the sampler starts and its frames become the latest value.
        let topic = crate::host_health::live_cpu::HOST_CPU_TOPIC.to_owned();
        let hub = state.realtime().hub(ChannelName::Host);
        hub.demand().hold([&topic]);
        let topics = Topics::new([topic.clone()]).unwrap();
        let live_frame = async {
            loop {
                let delta = hub.delta(None, &topics, &Default::default());
                if let Some(latest) = delta.latest.first()
                    && latest.data["status"] == "live"
                {
                    return latest.clone();
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let latest = tokio::time::timeout(Duration::from_secs(5), live_frame)
            .await
            .expect("the followed topic gets live frames");
        assert_eq!(latest.data["busy_percent"], 25.0);
        assert!(live.running());

        // It keeps sampling past the long poll's idle window while the socket follows it.
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(
            live.running(),
            "a following socket keeps the sampler running"
        );

        // The socket leaves: the sampler stops once its idle window passes.
        hub.demand().release([&topic]);
        let stopped = async {
            while live.running() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), stopped)
            .await
            .expect("the sampler stops once nobody follows the topic");

        // Following again starts it again.
        hub.demand().hold([&topic]);
        let restarted = async {
            while !live.running() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), restarted)
            .await
            .expect("a new follower restarts the sampler");
        hub.demand().release([&topic]);
    }

    /// The newest latest value of `topic` on the host channel whose status satisfies `accept`.
    async fn host_latest(
        state: &AppState,
        topic: &str,
        accept: impl Fn(&serde_json::Value) -> bool,
    ) -> serde_json::Value {
        use crate::realtime::{ChannelName, Topics};
        use std::time::Duration;
        let hub = state.realtime().hub(ChannelName::Host);
        let topics = Topics::new([topic.to_owned()]).unwrap();
        let seen = std::sync::Mutex::new(None);
        let found = async {
            loop {
                let delta = hub.delta(None, &topics, &Default::default());
                if let Some(latest) = delta.latest.first() {
                    if accept(&latest.data) {
                        return latest.data.clone();
                    }
                    *seen.lock().unwrap() = Some(latest.data.clone());
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        match tokio::time::timeout(Duration::from_secs(10), found).await {
            Ok(data) => data,
            Err(_) => panic!(
                "no matching latest value for {topic}; last seen {:?}",
                seen.lock().unwrap()
            ),
        }
    }

    #[tokio::test]
    async fn hs2_5k3xfw_a_hardware_follower_on_a_host_that_cannot_sample_gets_unsupported() {
        use crate::host_health::live_hardware::{HOST_HARDWARE_TOPIC, follow_channel_demand};
        use crate::realtime::ChannelName;
        let (_dir, state) = state();
        follow_channel_demand(state.clone());
        let hub = state.realtime().hub(ChannelName::Host);
        hub.demand().hold([&HOST_HARDWARE_TOPIC.to_owned()]);
        let latest = host_latest(&state, HOST_HARDWARE_TOPIC, |_| true).await;
        assert_eq!(latest["status"], "unsupported");
        assert!(!state.host_health.live_hardware.running());
        hub.demand().release([&HOST_HARDWARE_TOPIC.to_owned()]);
    }

    #[tokio::test]
    async fn hs2_5k3xfw_a_host_channel_subscriber_alone_runs_the_hardware_sampler() {
        use crate::host_health::live_hardware::{HOST_HARDWARE_TOPIC, follow_channel_demand};
        use crate::realtime::ChannelName;
        use std::time::Duration;
        let (_dir, state) = state();
        let live = &state.host_health.live_hardware;
        live.set_test_sampling(Duration::from_millis(300));
        follow_channel_demand(state.clone());
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!live.running(), "nobody follows the topic yet");

        // A socket follows the topic: the sampler starts and each frame becomes the latest value.
        let hub = state.realtime().hub(ChannelName::Host);
        hub.demand().hold([&HOST_HARDWARE_TOPIC.to_owned()]);
        let sampled = host_latest(&state, HOST_HARDWARE_TOPIC, |data| {
            data["status"] == "live" || data["status"] == "unavailable"
        })
        .await;
        assert!(sampled["seq"].as_u64().unwrap() >= 2, "{sampled}");
        assert!(live.running());

        // It keeps sampling past the long poll's idle window while the socket follows it.
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(
            live.running(),
            "a following socket keeps the sampler running"
        );

        // The socket leaves: the sampler stops at its next tick.
        hub.demand().release([&HOST_HARDWARE_TOPIC.to_owned()]);
        let stopped = async {
            while live.running() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), stopped)
            .await
            .expect("the sampler stops once nobody follows the topic");

        // Following again starts it again, with a newer frame.
        let before = sampled["seq"].as_u64().unwrap();
        hub.demand().hold([&HOST_HARDWARE_TOPIC.to_owned()]);
        let again = host_latest(&state, HOST_HARDWARE_TOPIC, |data| {
            data["seq"].as_u64().is_some_and(|seq| seq > before + 1)
        })
        .await;
        assert!(live.running(), "{again}");
        hub.demand().release([&HOST_HARDWARE_TOPIC.to_owned()]);
    }

    #[tokio::test]
    async fn cpfbwp_live_cpu_long_poll_serves_newer_frames_only_while_watched() {
        use std::time::Duration;
        let (_dir, state) = state();
        let router = app(state.clone());
        let live = &state.host_health.live_cpu;
        // Without a per-core reader (the sampler is off), the answer is immediate and final.
        let (status, off) = json(&router, "GET", "/host-health/cpu?after=0", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(off["status"], "unsupported");
        assert!(!live.running(), "nothing samples without a reader");

        live.set_timing(
            Duration::from_millis(40),
            Duration::from_millis(10),
            Duration::from_millis(300),
        );
        live.set_source(Box::new(super::ScriptedCores {
            reads: 0,
            fail_at: None,
        }));
        let (_, first) = json(
            &router,
            "GET",
            "/host-health/cpu?after=0&timeout_ms=5000",
            None,
        )
        .await;
        assert!(live.running());
        assert_eq!(first["status"], "live");
        assert_eq!(first["busy_percent"], 25.0);
        assert_eq!(first["core_percent"], serde_json::json!([50.0, 0.0]));
        assert_eq!(first["interval_ms"], 40);
        assert!(first["sampled_at"].is_string());
        let seq = first["seq"].as_u64().unwrap();
        assert!(seq >= 1);

        // The next request waits for a newer frame, paced by the server.
        let (_, next) = json(
            &router,
            "GET",
            &format!("/host-health/cpu?after={seq}&timeout_ms=5000"),
            None,
        )
        .await;
        assert!(next["seq"].as_u64().unwrap() > seq);

        // A cursor from a restarted server (ahead of ours) gets the current frame at once.
        let (_, reset) = json(
            &router,
            "GET",
            "/host-health/cpu?after=999999&timeout_ms=5000",
            None,
        )
        .await;
        assert!(reset["seq"].as_u64().unwrap() < 999_999);

        // Unwatched, the fast sampler stops; the next request starts it again.
        let stopped = async {
            while live.running() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), stopped)
            .await
            .expect("the live sampler stops once unwatched");
        let held = reset["seq"].as_u64().unwrap();
        let (_, resumed) = json(
            &router,
            "GET",
            &format!("/host-health/cpu?after={held}&timeout_ms=5000"),
            None,
        )
        .await;
        assert!(resumed["seq"].as_u64().unwrap() > held);
        assert_eq!(resumed["status"], "live");
    }

    #[tokio::test]
    async fn ms8v19_live_frames_carry_core_kinds_only_when_they_match_the_cores() {
        use super::super::core_kind::{CoreKind, CoreKindNames, CoreTopology};
        use std::time::Duration;
        // HS2-DZT1E2: the M5 Pro's OS tier names travel with the kinds they name.
        let m5_names: CoreKindNames = [
            (CoreKind::Performance, "Super".to_owned()),
            (CoreKind::Standard, "Performance".to_owned()),
        ]
        .into();
        for (kinds, names, expected, expected_names) in [
            (
                vec![CoreKind::Efficiency, CoreKind::Performance],
                CoreKindNames::new(),
                Some(serde_json::json!(["efficiency", "performance"])),
                None,
            ),
            (
                vec![CoreKind::Standard, CoreKind::Performance],
                m5_names.clone(),
                Some(serde_json::json!(["standard", "performance"])),
                Some(serde_json::json!({ "performance": "Super", "standard": "Performance" })),
            ),
            // A count that does not match the cores is dropped, names included, not realigned.
            (vec![CoreKind::Performance], m5_names, None, None),
            (Vec::new(), CoreKindNames::new(), None, None),
        ] {
            let (_dir, state) = state();
            let router = app(state.clone());
            let live = &state.host_health.live_cpu;
            live.set_timing(
                Duration::from_millis(30),
                Duration::from_millis(10),
                Duration::from_millis(300),
            );
            live.set_source(Box::new(super::KindedCores {
                cores: super::ScriptedCores {
                    reads: 0,
                    fail_at: None,
                },
                topology: CoreTopology { kinds, names },
            }));
            let (_, frame) = json(
                &router,
                "GET",
                "/host-health/cpu?after=0&timeout_ms=5000",
                None,
            )
            .await;
            assert_eq!(frame["status"], "live");
            assert_eq!(frame["core_percent"], serde_json::json!([50.0, 0.0]));
            assert_eq!(frame.get("core_kind").cloned(), expected);
            assert_eq!(frame.get("core_kind_names").cloned(), expected_names);
        }
    }

    #[tokio::test]
    async fn cpfbwp_a_failed_core_read_is_unavailable_not_a_guess() {
        use std::time::Duration;
        let (_dir, state) = state();
        let router = app(state.clone());
        let live = &state.host_health.live_cpu;
        live.set_timing(
            Duration::from_millis(30),
            Duration::from_millis(10),
            Duration::from_millis(300),
        );
        live.set_source(Box::new(super::ScriptedCores {
            reads: 0,
            fail_at: Some(2),
        }));
        let (_, frame) = json(
            &router,
            "GET",
            "/host-health/cpu?after=0&timeout_ms=5000",
            None,
        )
        .await;
        assert_eq!(frame["status"], "unavailable");
        assert_eq!(frame["busy_percent"], serde_json::Value::Null);
        assert_eq!(frame["core_percent"], serde_json::json!([]));
    }

    #[tokio::test]
    async fn nhk8v8_a_disk_choice_is_saved_machine_wide_applied_at_once_and_announced() {
        use hotsheet_sync::LockExt;
        let (_dir, state) = state();
        let router = app(state.clone());
        let cursor = state.event_cursor();
        state
            .host_health
            .monitor
            .with_lock(|monitor| monitor.set_volumes(vec![volume("uuid:B", "Scratch", 400)]));
        super::super::record(&state, healthy(), T0, &default_thresholds());
        let (_, before) = json(&router, "GET", "/host-health", None).await;
        assert_eq!(before["disks"][0]["id"], "store");
        assert_eq!(before["disks"][0]["store"], true);
        assert_eq!(before["disks"][1]["id"], "uuid:B");
        assert_eq!(before["disks"][1]["decision"], "pending");
        assert_eq!(before["signals"]["disk"]["volume_id"], "store");

        let (status, after) = json(
            &router,
            "PUT",
            "/host-health/disks",
            Some(r#"{"id":"uuid:B","monitor":true}"#),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(after["disks"][1]["decision"], "included");
        let saved = super::super::routes::read_disk_choices(&state).unwrap();
        assert!(saved["uuid:B"].monitor);
        assert_eq!(saved["uuid:B"].label, "Scratch");
        assert_eq!(saved["uuid:B"].mount, "/Volumes/Scratch");
        // The store's disk cannot be ignored, and an unknown disk is not invented.
        let (status, _) = json(
            &router,
            "PUT",
            "/host-health/disks",
            Some(r#"{"id":"store","monitor":false}"#),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        let (status, _) = json(
            &router,
            "PUT",
            "/host-health/disks",
            Some(r#"{"id":"uuid:none","monitor":true}"#),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        // The choice is announced by a cursored event that names no disk.
        let replay = ring_since(&state, cursor);
        let disks: Vec<&serde_json::Value> = replay["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|event| event["kind"] == "host_health" && event["id"] == "disks")
            .collect();
        assert_eq!(disks.len(), 1);
        assert_eq!(disks[0]["slug"], "changed");
        assert!(disks[0].get("message").is_none());
    }

    #[tokio::test]
    async fn kbvzv1_disks_are_added_by_path_and_forgotten_through_the_shared_workflow() {
        use hotsheet_sync::LockExt;
        let (dir, state) = state();
        let router = app(state.clone());
        state
            .host_health
            .monitor
            .with_lock(|monitor| monitor.set_volumes(vec![volume("uuid:B", "Scratch", 400)]));
        super::super::record(&state, healthy(), T0, &default_thresholds());
        // A path on the store's own volume is already monitored; a missing path holds no volume.
        let body = serde_json::json!({ "path": dir.path() }).to_string();
        let (status, error) = json(&router, "POST", "/host-health/disks", Some(&body)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{error}");
        let body = serde_json::json!({ "path": dir.path().join("missing") }).to_string();
        let (status, _) = json(&router, "POST", "/host-health/disks", Some(&body)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(
            super::super::routes::read_disk_choices(&state)
                .unwrap()
                .is_empty(),
            "a refused add writes nothing"
        );

        // Ignore, then forget: the disk asks again.
        let (status, ignored) = json(
            &router,
            "PUT",
            "/host-health/disks",
            Some(r#"{"id":"uuid:B","monitor":false}"#),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(ignored["disks"][1]["decision"], "excluded");
        let (status, forgotten) =
            json(&router, "DELETE", "/host-health/disks?id=uuid%3AB", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(forgotten["disks"][1]["decision"], "pending");
        assert!(
            super::super::routes::read_disk_choices(&state)
                .unwrap()
                .is_empty()
        );
        // Forgetting an unknown disk changes nothing.
        let (status, _) = json(&router, "DELETE", "/host-health/disks?id=uuid%3AZ", None).await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn crossings_are_cursored_change_events_a_long_poll_replays() {
        let (_dir, state) = state();
        let cursor = state.event_cursor();
        let thresholds = default_thresholds();
        super::super::record(&state, healthy(), T0, &thresholds);
        super::super::record(&state, with_disk(15), T0 + MINUTE, &thresholds);
        super::super::record(&state, with_disk(15), T0 + 2 * MINUTE, &thresholds); // no change
        let replay = ring_since(&state, cursor);
        let events: Vec<(String, String, String, serde_json::Value)> = replay["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|event| event["kind"] == "host_health")
            .map(|event| {
                assert!(
                    event["cursor"].as_u64().unwrap() > cursor,
                    "durable, cursored"
                );
                assert_eq!(event["store"], "", "server-wide, not a store event");
                (
                    event["id"].as_str().unwrap().to_string(),
                    event["slug"].as_str().unwrap().to_string(),
                    event["kind"].as_str().unwrap().to_string(),
                    event["message"].clone(),
                )
            })
            .collect();
        assert_eq!(
            events,
            vec![
                (
                    "snapshot".into(),
                    "normal".into(),
                    "host_health".into(),
                    serde_json::Value::Null
                ),
                (
                    "disk".into(),
                    "warning".into(),
                    "host_health".into(),
                    "low_free_space".into()
                ),
            ]
        );
        // A reconnect at the latest cursor replays nothing more.
        let latest = replay["cursor"].as_u64().unwrap();
        let caught_up = ring_since(&state, latest);
        assert!(caught_up["events"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn thresholds_round_trip_validate_and_feed_the_sampler() {
        let (dir, state) = state();
        let router = app(state.clone());
        let (status, initial) = json(&router, "GET", "/host-health/thresholds", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            initial["configured"]["disk_warning_free_gib"],
            serde_json::Value::Null
        );
        assert_eq!(initial["effective"], initial["defaults"]);

        let (status, saved) = json(
            &router,
            "PUT",
            "/host-health/thresholds",
            Some(r#"{"disk_warning_free_gib":600,"sample_seconds":30}"#),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(saved["configured"]["disk_warning_free_gib"], 600);
        assert_eq!(saved["effective"]["disk_warning_free_gib"], 600);
        assert_eq!(saved["effective"]["sample_seconds"], 30);
        // Stored machine-wide, where `hotsheet-cli settings set … --scope global` writes.
        let settings = hotsheet_ticketing::Settings::with_global_home(
            state.store.root(),
            dir.path().join("machine-home"),
        );
        assert_eq!(
            settings
                .get(
                    "host_health.disk_warning_free_gib",
                    hotsheet_ticketing::Scope::Global
                )
                .unwrap(),
            Some(serde_json::json!(600))
        );
        // The sampler reads them: 500 GiB free is now a warning.
        let effective = super::super::thresholds(&state);
        assert_eq!(effective.disk_warning_free_gib, 600);
        super::super::record(&state, healthy(), T0, &effective);
        let (_, snapshot) = json(&router, "GET", "/host-health", None).await;
        assert_eq!(snapshot["signals"]["disk"]["status"], "warning");

        let (status, _) = json(
            &router,
            "PUT",
            "/host-health/thresholds",
            Some(r#"{"cpu_warning_percent":0}"#),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        let (status, _) = json(
            &router,
            "PUT",
            "/host-health/thresholds",
            Some(r#"{"disk_free":1}"#),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "unknown names are rejected"
        );

        // Clearing returns every threshold to its default.
        let (_, cleared) = json(&router, "PUT", "/host-health/thresholds", Some("{}")).await;
        assert_eq!(cleared["effective"], cleared["defaults"]);
        assert_eq!(
            settings
                .get(
                    "host_health.disk_warning_free_gib",
                    hotsheet_ticketing::Scope::Global
                )
                .unwrap(),
            None
        );
    }

    /// A scripted source: the sampler task runs it, emits, and stops with the server.
    struct Scripted(std::sync::mpsc::Sender<()>);
    impl HostSource for Scripted {
        fn sample(&mut self) -> HostReading {
            let _ = self.0.send(());
            with_disk(1)
        }
    }

    #[tokio::test]
    async fn the_sampler_task_samples_the_injected_source_once_per_start() {
        let (_dir, state) = state();
        let (sent, received) = std::sync::mpsc::channel();
        state.spawn_host_health_sampler_with(Box::new(Scripted(sent.clone())), None);
        // A second start is a no-op (one sampler per server).
        state.spawn_host_health_sampler_with(Box::new(Scripted(sent)), None);
        let mut rx = state.events.subscribe();
        let event = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let event = rx.recv().await.unwrap();
                if event.kind == "host_health" && event.id == "disk" {
                    return event;
                }
            }
        })
        .await
        .expect("the sampler emitted a disk crossing");
        assert_eq!(event.slug, "critical");
        assert_eq!(
            received.try_iter().count(),
            1,
            "one sampler, one first sample"
        );
        state.begin_stopping();
    }
}

/// `.cargo/config.toml` keeps every spawned test server from sampling this host.
#[test]
fn cargo_test_processes_run_with_the_sampler_off() {
    assert_eq!(std::env::var(super::SAMPLER_ENV).as_deref(), Ok("off"));
}
