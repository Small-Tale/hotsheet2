//! Short-lived host I/O rates derived from cumulative device and interface counters.

use serde::Serialize;
use std::{array, collections::HashMap, time::Instant};

pub(crate) use kind::InterfaceKind;

mod kind;
#[cfg(any(target_os = "linux", test))]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(test)]
mod tests;
#[cfg(any(windows, test))]
mod windows;

#[derive(Clone, Debug, Serialize)]
pub(crate) struct IoReadings {
    pub(crate) disk: DiskIoFrame,
    pub(crate) network: NetworkIoFrame,
}

impl IoReadings {
    pub(crate) fn unsupported() -> Self {
        Self {
            disk: DiskIoFrame {
                status: IoStatus::Unsupported,
                aggregate: None,
                devices: Vec::new(),
            },
            network: NetworkIoFrame {
                status: IoStatus::Unsupported,
                aggregate: None,
                interfaces: Vec::new(),
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum IoStatus {
    Unsupported,
    Unavailable,
    WarmingUp,
    Ready,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct DiskIoFrame {
    pub(crate) status: IoStatus,
    pub(crate) aggregate: Option<DiskIoRates>,
    pub(crate) devices: Vec<IoRow<DiskIoRates>>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct NetworkIoFrame {
    pub(crate) status: IoStatus,
    pub(crate) aggregate: Option<NetworkIoRates>,
    pub(crate) interfaces: Vec<IoRow<NetworkIoRates>>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct IoRow<R> {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) rates: R,
    /// Whether this row's rates are part of the frame's aggregate (HS2-R2DEM4). Tunnels,
    /// bridges and other virtual interfaces carry traffic a physical interface already
    /// counts, so they keep their own rates but stay out of the total.
    pub(crate) counted: bool,
    /// A network interface's best-guess type (HS2-R5W6CP); disk devices have none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) kind: Option<InterfaceKind>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct DiskIoRates {
    pub(crate) read_bytes_per_second: Option<f64>,
    pub(crate) write_bytes_per_second: Option<f64>,
    pub(crate) read_operations_per_second: Option<f64>,
    pub(crate) write_operations_per_second: Option<f64>,
}

impl From<[Option<f64>; 4]> for DiskIoRates {
    fn from([read_bytes, write_bytes, read_ops, write_ops]: [Option<f64>; 4]) -> Self {
        Self {
            read_bytes_per_second: read_bytes,
            write_bytes_per_second: write_bytes,
            read_operations_per_second: read_ops,
            write_operations_per_second: write_ops,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct NetworkIoRates {
    pub(crate) receive_bytes_per_second: Option<f64>,
    pub(crate) transmit_bytes_per_second: Option<f64>,
}

impl From<[Option<f64>; 2]> for NetworkIoRates {
    fn from([received, transmitted]: [Option<f64>; 2]) -> Self {
        Self {
            receive_bytes_per_second: received,
            transmit_bytes_per_second: transmitted,
        }
    }
}

#[derive(Default)]
pub(super) struct IoSampler {
    disk: CounterSampler<4>,
    network: CounterSampler<2>,
}

impl IoSampler {
    pub(super) fn sample(&mut self, now: Instant) -> IoReadings {
        #[cfg(target_os = "macos")]
        let (disk, network) = (Some(macos::disk()), Some(macos::network()));
        // HS2-257Y7D: procfs block statistics and sysfs interface counters.
        #[cfg(target_os = "linux")]
        let (disk, network) = (Some(linux::disk()), Some(linux::network()));
        // HS2-ZMY1FZ: physical drive performance counters and the interface table.
        #[cfg(windows)]
        let (disk, network) = (Some(windows::disk()), Some(windows::network()));
        #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
        let (disk, network) = (None, None);

        let (status, aggregate, devices) = self.disk.sample(now, disk);
        let disk = DiskIoFrame {
            status,
            aggregate,
            devices,
        };
        let (status, aggregate, interfaces) = self.network.sample(now, network);
        let network = NetworkIoFrame {
            status,
            aggregate,
            interfaces,
        };
        IoReadings { disk, network }
    }
}

type Counters<const N: usize> = [Option<u64>; N];
type Rates<const N: usize> = [Option<f64>; N];

struct CounterRow<const N: usize> {
    id: String,
    name: String,
    counters: Counters<N>,
    aggregate_member: bool,
    kind: Option<InterfaceKind>,
}

struct CounterSnapshot<const N: usize> {
    rows: Vec<CounterRow<N>>,
    // A readable subset still supports per-row rates. Keep its aggregate unknown.
    aggregate_complete: bool,
}

#[derive(Default)]
struct CounterSampler<const N: usize> {
    previous: Option<(Instant, HashMap<String, Counters<N>>)>,
}

impl<const N: usize> CounterSampler<N> {
    fn sample<R>(
        &mut self,
        now: Instant,
        // The outer option denotes platform support and the inner option denotes a usable read.
        snapshot: Option<Option<CounterSnapshot<N>>>,
    ) -> (IoStatus, Option<R>, Vec<IoRow<R>>)
    where
        R: From<Rates<N>>,
    {
        let previous = self.previous.take();
        let mut snapshot = match snapshot {
            Some(Some(snapshot)) if !snapshot.rows.is_empty() => snapshot,
            Some(_) => return (IoStatus::Unavailable, None, Vec::new()),
            None => return (IoStatus::Unsupported, None, Vec::new()),
        };
        snapshot
            .rows
            .sort_unstable_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));

        let elapsed = previous
            .as_ref()
            .and_then(|(then, _)| now.checked_duration_since(*then))
            .filter(|duration| !duration.is_zero())
            .map(|duration| duration.as_secs_f64());
        let mut current = HashMap::with_capacity(snapshot.rows.len());
        let mut rows = Vec::with_capacity(snapshot.rows.len());
        let mut aggregate: Option<Rates<N>> = None;
        let mut status = IoStatus::WarmingUp;

        for row in snapshot.rows {
            let rates = previous
                .as_ref()
                .and_then(|(_, counters)| counters.get(&row.id))
                .zip(elapsed)
                .map_or([None; N], |(before, seconds)| {
                    delta_rates(before, &row.counters, seconds)
                });
            if rates.iter().any(Option::is_some) {
                status = IoStatus::Ready;
            }
            if snapshot.aggregate_complete && row.aggregate_member {
                aggregate = Some(aggregate.map_or(rates, |total| {
                    array::from_fn(|i| total[i].zip(rates[i]).map(|(a, b)| a + b))
                }));
            }
            current.insert(row.id.clone(), row.counters);
            rows.push(IoRow {
                id: row.id,
                name: row.name,
                rates: R::from(rates),
                counted: row.aggregate_member,
                kind: row.kind,
            });
        }
        self.previous = Some((now, current));
        let aggregate = aggregate
            .filter(|rates| rates.iter().any(Option::is_some))
            .map(R::from);
        (status, aggregate, rows)
    }
}

fn delta_rates<const N: usize>(
    before: &Counters<N>,
    after: &Counters<N>,
    seconds: f64,
) -> Rates<N> {
    array::from_fn(|i| Some(after[i]?.checked_sub(before[i]?)? as f64 / seconds))
}
