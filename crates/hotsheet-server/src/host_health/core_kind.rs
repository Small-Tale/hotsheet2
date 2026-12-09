//! Per-core kinds for the live CPU feed (HS2-MS8V19, `docs/host-health.md` "Live CPU"): which
//! logical cores belong to which performance tier, so the per-core meter can set them apart. Kinds
//! are read from the platform's topology, never inferred from index order. A kind is a tier's rank
//! (performance above standard above efficiency); the tier's name comes from the OS when it gives
//! one (HS2-DZT1E2).
//!
//! - macOS: each IODeviceTree `/cpus` child's `logical-cpu-id` and `cluster-type` (`P`, `M`, `E`)
//!   assigns the core to a tier. The `hw.perflevelN.name` sysctls (perflevel 0 the highest) name
//!   the tiers: Apple's newest chips pair "Super" (`P`) with "Performance" (`M`) clusters, so the
//!   cluster letter alone cannot name them.
//! - Linux: Intel hybrid `/sys/devices/cpu_core/cpus` and `/sys/devices/cpu_atom/cpus`, otherwise
//!   each CPU's `cpu_capacity` bucketed into its highest, lowest and middle tiers.
//! - Elsewhere, or when nothing distinguishes the cores, there are no kinds.

use serde::Serialize;
use std::collections::BTreeMap;

/// One logical core's kind: its tier's rank, highest first (the declaration order is the rank).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CoreKind {
    Performance,
    Standard,
    Efficiency,
    Unknown,
}

/// The OS's name for each kind present (HS2-DZT1E2), such as Apple's "Super" for `performance`.
pub(crate) type CoreKindNames = BTreeMap<CoreKind, String>;

/// Each core's kind in the live feed's core order and, when the OS names its tiers, their names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CoreTopology {
    pub(crate) kinds: Vec<CoreKind>,
    pub(crate) names: CoreKindNames,
}

/// Name Apple's tiers from the OS's performance levels (HS2-DZT1E2). `levels` holds each
/// `hw.perflevelN` (`name`, `logicalcpu`) in perflevel order, perflevel 0 the highest. The kinds
/// present, highest first, are perflevels 0..n: the names apply only when the tier count and each
/// tier's core count match, so a mismatch keeps the generic labels rather than misnaming a tier.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))] // HS2-DZT1E2: macOS reader.
pub(crate) fn apple_kind_names(kinds: &[CoreKind], levels: &[(String, usize)]) -> CoreKindNames {
    if kinds.contains(&CoreKind::Unknown) {
        return CoreKindNames::new();
    }
    let mut tiers: Vec<CoreKind> = kinds.to_vec();
    tiers.sort_unstable();
    tiers.dedup();
    if tiers.len() != levels.len() {
        return CoreKindNames::new();
    }
    let mut names = CoreKindNames::new();
    for (kind, (name, count)) in tiers.into_iter().zip(levels) {
        let name = name.trim();
        if name.is_empty() || kinds.iter().filter(|each| **each == kind).count() != *count {
            return CoreKindNames::new();
        }
        names.insert(kind, name.to_owned());
    }
    names
}

/// Kinds indexed by logical core, or none when any id is out of range or repeated, or when no
/// core has a known kind (a uniform machine renders exactly as before).
#[cfg_attr(
    not(any(target_os = "macos", target_os = "linux", test)),
    allow(dead_code)
)] // HS2-MS8V19: only macOS and Linux read core topology.
pub(crate) fn kinds_by_id(count: usize, entries: &[(usize, CoreKind)]) -> Vec<CoreKind> {
    let mut kinds = vec![CoreKind::Unknown; count];
    let mut seen = vec![false; count];
    for &(id, kind) in entries {
        if id >= count || std::mem::replace(&mut seen[id], true) {
            return Vec::new();
        }
        kinds[id] = kind;
    }
    if kinds.iter().all(|kind| *kind == CoreKind::Unknown) {
        return Vec::new();
    }
    kinds
}

/// An Apple `cluster-type` value (`"P\0"` as data or a string) as a kind.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))] // HS2-MS8V19: macOS reader.
pub(crate) fn apple_cluster_kind(raw: &[u8]) -> CoreKind {
    match raw.split(|byte| *byte == 0).next().map(<[u8]>::trim_ascii) {
        Some(b"P") => CoreKind::Performance,
        Some(b"M") => CoreKind::Standard,
        Some(b"E") => CoreKind::Efficiency,
        _ => CoreKind::Unknown,
    }
}

/// A Linux CPU list (`0-3,8,10-11`) as ids; `None` when malformed.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))] // HS2-MS8V19: Linux reader.
pub(crate) fn parse_cpu_list(text: &str) -> Option<Vec<usize>> {
    let text = text.trim();
    if text.is_empty() {
        return Some(Vec::new());
    }
    let mut ids = Vec::new();
    for part in text.split(',') {
        match part.split_once('-') {
            Some((first, last)) => {
                let (first, last): (usize, usize) =
                    (first.trim().parse().ok()?, last.trim().parse().ok()?);
                if first > last || last - first > 4096 {
                    return None;
                }
                ids.extend(first..=last);
            }
            None => ids.push(part.trim().parse().ok()?),
        }
    }
    Some(ids)
}

/// The `cpuN` ids of `/proc/stat`'s per-core lines, in order (offline CPUs are absent).
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))] // HS2-MS8V19: Linux reader.
pub(crate) fn proc_stat_core_ids(text: &str) -> Vec<usize> {
    text.lines()
        .filter_map(|line| {
            line.split_whitespace()
                .next()?
                .strip_prefix("cpu")?
                .parse()
                .ok()
        })
        .collect()
}

/// Linux kinds for the `/proc/stat` cores `ids`: Intel hybrid lists when present (`cpu_core`
/// performance, `cpu_atom` efficiency), otherwise `cpu_capacity` tiers (highest performance,
/// lowest efficiency, any between standard). A uniform or unreadable machine has no kinds.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))] // HS2-MS8V19: Linux reader.
pub(crate) fn linux_kinds(
    ids: &[usize],
    core_list: Option<&str>,
    atom_list: Option<&str>,
    capacity: impl Fn(usize) -> Option<u64>,
) -> Vec<CoreKind> {
    let hybrid = core_list
        .zip(atom_list)
        .and_then(|(core, atom)| Some((parse_cpu_list(core)?, parse_cpu_list(atom)?)));
    let kinds: Vec<CoreKind> = if let Some((core, atom)) = hybrid {
        ids.iter()
            .map(|id| {
                if core.contains(id) {
                    CoreKind::Performance
                } else if atom.contains(id) {
                    CoreKind::Efficiency
                } else {
                    CoreKind::Unknown
                }
            })
            .collect()
    } else {
        let capacities: Vec<Option<u64>> = ids.iter().map(|id| capacity(*id)).collect();
        let known = capacities.iter().flatten();
        let (Some(high), Some(low)) = (known.clone().max(), known.min()) else {
            return Vec::new();
        };
        if high == low {
            return Vec::new();
        }
        capacities
            .iter()
            .map(|value| match value {
                Some(value) if value == high => CoreKind::Performance,
                Some(value) if value == low => CoreKind::Efficiency,
                Some(_) => CoreKind::Standard,
                None => CoreKind::Unknown,
            })
            .collect()
    };
    let indexed: Vec<_> = kinds.into_iter().enumerate().collect();
    kinds_by_id(indexed.len(), &indexed)
}

/// This machine's core kinds in the live feed's core order, and the OS's tier names when it gives
/// them; empty when unknown.
pub(crate) fn system_topology() -> CoreTopology {
    #[cfg(target_os = "macos")]
    {
        let kinds = macos::kinds();
        let names = if kinds.is_empty() {
            CoreKindNames::new()
        } else {
            apple_kind_names(&kinds, &macos::perf_levels())
        };
        CoreTopology { kinds, names }
    }
    #[cfg(target_os = "linux")]
    {
        let read = |path: &str| std::fs::read_to_string(path).ok();
        let ids = read("/proc/stat")
            .map(|text| proc_stat_core_ids(&text))
            .unwrap_or_default();
        let kinds = linux_kinds(
            &ids,
            read("/sys/devices/cpu_core/cpus").as_deref(),
            read("/sys/devices/cpu_atom/cpus").as_deref(),
            |id| {
                read(&format!("/sys/devices/system/cpu/cpu{id}/cpu_capacity"))?
                    .trim()
                    .parse()
                    .ok()
            },
        );
        // Linux names no tiers, so the client keeps its generic labels.
        CoreTopology {
            kinds,
            names: CoreKindNames::new(),
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        CoreTopology::default()
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::super::capabilities::macos::{sysctl_string, sysctl_u32};
    use super::super::iokit::{self, property};
    use super::{CoreKind, apple_cluster_kind, kinds_by_id};
    use core_foundation::base::CFType;
    use core_foundation::data::CFData;
    use core_foundation::number::CFNumber;
    use core_foundation::string::CFString;

    /// A registry value as bytes: data as stored, a string as UTF-8.
    fn bytes(value: CFType) -> Option<Vec<u8>> {
        if let Some(text) = value.downcast::<CFString>() {
            return Some(text.to_string().into_bytes());
        }
        Some(value.downcast_into::<CFData>()?.bytes().to_vec())
    }

    /// A registry number stored as a CF number or as little-endian data.
    fn number(value: CFType) -> Option<usize> {
        if let Some(number) = value.downcast::<CFNumber>() {
            return usize::try_from(number.to_i64()?).ok();
        }
        let data = value.downcast_into::<CFData>()?;
        let raw: [u8; 4] = data.bytes().get(..4)?.try_into().ok()?;
        usize::try_from(u32::from_le_bytes(raw)).ok()
    }

    /// Each `hw.perflevelN` (`name`, `logicalcpu`), perflevel 0 first; empty when any is unreadable.
    pub(super) fn perf_levels() -> Vec<(String, usize)> {
        let count = sysctl_u32("hw.nperflevels").unwrap_or(0).min(8);
        let mut levels = Vec::new();
        for level in 0..count {
            let name = sysctl_string(&format!("hw.perflevel{level}.name"));
            let cores = sysctl_u32(&format!("hw.perflevel{level}.logicalcpu"))
                .and_then(|cores| usize::try_from(cores).ok());
            let (Some(name), Some(cores)) = (name, cores) else {
                return Vec::new();
            };
            levels.push((name, cores));
        }
        levels
    }

    pub(super) fn kinds() -> Vec<CoreKind> {
        let Some(cpus) = iokit::entry_from_path(c"IODeviceTree:/cpus")
            .and_then(|cpus| cpus.children(c"IODeviceTree"))
        else {
            return Vec::new();
        };
        let id_key = CFString::from_static_string("logical-cpu-id");
        let type_key = CFString::from_static_string("cluster-type");
        let mut entries = Vec::new();
        for cpu in &cpus {
            let Some(properties) = cpu.properties() else {
                return Vec::new();
            };
            let Some(id) = property(&properties, &id_key).and_then(number) else {
                return Vec::new();
            };
            let kind = property(&properties, &type_key)
                .and_then(bytes)
                .map_or(CoreKind::Unknown, |raw| apple_cluster_kind(&raw));
            entries.push((id, kind));
        }
        kinds_by_id(entries.len(), &entries)
    }
}

#[cfg(test)]
mod tests {
    use super::CoreKind::{Efficiency as E, Performance as P, Standard as S, Unknown as U};
    use super::*;

    #[test]
    fn hs2_ms8v19_maps_apple_cluster_types_by_logical_id_not_index() {
        assert_eq!(apple_cluster_kind(b"P\0"), P);
        assert_eq!(apple_cluster_kind(b"M"), S);
        assert_eq!(apple_cluster_kind(b"E\0\0"), E);
        assert_eq!(apple_cluster_kind(b"X\0"), U);
        assert_eq!(apple_cluster_kind(b""), U);
        // An M5 Pro-shaped registry: `M` clusters own logical ids 0-2, a `P` cluster 3-4, listed
        // out of order as the device tree names them.
        let entries = [(3, P), (0, S), (4, P), (1, S), (2, S)];
        assert_eq!(kinds_by_id(5, &entries), [S, S, S, P, P]);
        // A two-tier chip: E cores first.
        assert_eq!(kinds_by_id(3, &[(0, E), (1, P), (2, P)]), [E, P, P]);
    }

    fn levels(levels: &[(&str, usize)]) -> Vec<(String, usize)> {
        levels
            .iter()
            .map(|(name, count)| ((*name).to_owned(), *count))
            .collect()
    }

    fn names(names: &[(CoreKind, &str)]) -> CoreKindNames {
        names
            .iter()
            .map(|(kind, name)| (*kind, (*name).to_owned()))
            .collect()
    }

    #[test]
    fn hs2_dzt1e2_names_apple_tiers_from_the_perflevel_sysctls() {
        // The M5 Pro: 5 `P` (Super) and 10 `M` (Performance) cores, no efficiency cores. The
        // `M` cores hold the lower logical ids.
        let m5_pro: Vec<CoreKind> = [S; 10].into_iter().chain([P; 5]).collect();
        assert_eq!(
            apple_kind_names(&m5_pro, &levels(&[("Super", 5), ("Performance", 10)])),
            names(&[(P, "Super"), (S, "Performance")])
        );
        // An M4 Pro-style P/E chip: perflevel0 Performance, perflevel1 Efficiency.
        let p_e = [E, E, E, E, P, P, P, P, P, P];
        assert_eq!(
            apple_kind_names(&p_e, &levels(&[("Performance", 6), ("Efficiency", 4)])),
            names(&[(P, "Performance"), (E, "Efficiency")])
        );
        // Three tiers map to perflevels 0, 1 and 2 by rank, whatever the cluster letters.
        assert_eq!(
            apple_kind_names(
                &[E, S, P, S],
                &levels(&[("Super", 1), ("Performance", 2), ("Efficiency", 1)])
            ),
            names(&[(P, "Super"), (S, "Performance"), (E, "Efficiency")])
        );
        // Surrounding whitespace is not part of a name.
        assert_eq!(
            apple_kind_names(&[P], &levels(&[(" Super ", 1)])),
            names(&[(P, "Super")])
        );
    }

    #[test]
    fn hs2_dzt1e2_keeps_generic_labels_when_the_sysctls_disagree() {
        let m5_pro: Vec<CoreKind> = [S; 10].into_iter().chain([P; 5]).collect();
        let none = CoreKindNames::new();
        assert_eq!(apple_kind_names(&m5_pro, &[]), none, "sysctls unreadable");
        assert_eq!(
            apple_kind_names(&m5_pro, &levels(&[("Super", 15)])),
            none,
            "tier count differs"
        );
        assert_eq!(
            apple_kind_names(&m5_pro, &levels(&[("Super", 10), ("Performance", 5)])),
            none,
            "a tier's core count differs"
        );
        assert_eq!(
            apple_kind_names(&m5_pro, &levels(&[("Super", 5), ("", 10)])),
            none,
            "an empty name"
        );
        assert_eq!(
            apple_kind_names(&[P, U], &levels(&[("Super", 1)])),
            none,
            "a core with no cluster type"
        );
    }

    #[test]
    fn hs2_dzt1e2_serializes_names_by_kind() {
        assert_eq!(
            serde_json::to_value(names(&[(S, "Performance"), (P, "Super")])).unwrap(),
            serde_json::json!({ "performance": "Super", "standard": "Performance" })
        );
    }

    #[test]
    fn hs2_ms8v19_gives_no_kinds_rather_than_a_guess() {
        assert!(kinds_by_id(2, &[(0, P), (0, E)]).is_empty(), "repeated id");
        assert!(
            kinds_by_id(2, &[(0, P), (2, E)]).is_empty(),
            "id out of range"
        );
        assert!(kinds_by_id(2, &[(0, U), (1, U)]).is_empty(), "all unknown");
        assert!(kinds_by_id(0, &[]).is_empty());
        assert_eq!(
            kinds_by_id(2, &[(1, E)]),
            [U, E],
            "a missing core stays unknown"
        );
    }

    #[test]
    fn hs2_ms8v19_parses_linux_cpu_lists_and_proc_stat_ids() {
        assert_eq!(
            parse_cpu_list("0-3,8,10-11\n"),
            Some(vec![0, 1, 2, 3, 8, 10, 11])
        );
        assert_eq!(parse_cpu_list(""), Some(vec![]));
        assert_eq!(parse_cpu_list("3-1"), None);
        assert_eq!(parse_cpu_list("a"), None);
        let stat = "cpu  1 2 3 4\ncpu0 1 2 3 4\ncpu2 1 2 3 4\nintr 9\n";
        assert_eq!(proc_stat_core_ids(stat), [0, 2]);
    }

    #[test]
    fn hs2_ms8v19_reads_intel_hybrid_lists_for_the_online_cores() {
        let none = |_| None;
        // cpu1 is offline, so /proc/stat lists 0, 2, 3, 4.
        assert_eq!(
            linux_kinds(&[0, 2, 3, 4], Some("0-2\n"), Some("3-4\n"), none),
            [P, P, E, E]
        );
        // A malformed list falls back to capacity, which is absent here.
        assert!(linux_kinds(&[0, 1], Some("x"), Some("1"), none).is_empty());
    }

    #[test]
    fn hs2_ms8v19_buckets_arm_cpu_capacity_into_three_tiers() {
        let capacity = |id: usize| {
            [Some(446), Some(446), Some(871), Some(1024), None]
                .get(id)
                .copied()
                .flatten()
        };
        assert_eq!(
            linux_kinds(&[0, 1, 2, 3, 4], None, None, capacity),
            [E, E, S, P, U]
        );
        // Uniform capacity: nothing to tell apart.
        assert!(linux_kinds(&[0, 1], None, None, |_| Some(1024)).is_empty());
        assert!(linux_kinds(&[0, 1], None, None, |_| None).is_empty());
    }
}
