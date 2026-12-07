use super::*;
use std::time::Duration;

fn reading<const N: usize>(
    id: &str,
    name: &str,
    counters: Counters<N>,
    aggregate_member: bool,
) -> CounterRow<N> {
    CounterRow {
        id: id.into(),
        name: name.into(),
        counters,
        aggregate_member,
        kind: None,
    }
}

fn complete<const N: usize>(rows: Vec<CounterRow<N>>) -> Option<Option<CounterSnapshot<N>>> {
    Some(Some(CounterSnapshot {
        rows,
        aggregate_complete: true,
    }))
}

#[test]
fn hs2_yqbec0_device_rates_follow_identity_through_hot_plug_and_reset() {
    let start = Instant::now();
    let after = |seconds| start + Duration::from_secs(seconds);
    let mut sampler = CounterSampler::default();
    let internal = |counters| reading("internal", "disk0", counters, true);
    let external = |id, counters| reading(id, "disk4", counters, true);

    let (status, aggregate, rows) = sampler.sample::<Rates<4>>(
        start,
        complete(vec![internal([Some(5_000), Some(1_000), Some(20), None])]),
    );
    assert_eq!(status, IoStatus::WarmingUp);
    assert_eq!(aggregate, None);
    assert_eq!(rows[0].rates, [None; 4]);

    let (status, aggregate, rows) = sampler.sample::<Rates<4>>(
        after(2),
        complete(vec![
            external("usb-1", [Some(10_000), Some(5_000), Some(10), Some(6)]),
            internal([Some(5_800), Some(1_000), Some(22), None]),
        ]),
    );
    assert_eq!(status, IoStatus::Ready);
    assert_eq!(aggregate, None);
    assert_eq!(rows[0].rates, [Some(400.0), Some(0.0), Some(1.0), None]);
    assert_eq!(rows[1].rates, [None; 4]);

    let (_, aggregate, _) = sampler.sample::<Rates<4>>(
        after(4),
        complete(vec![
            internal([Some(6_000), Some(1_200), Some(24), None]),
            external("usb-1", [Some(11_000), Some(5_000), Some(14), Some(6)]),
        ]),
    );
    assert_eq!(aggregate, Some([Some(600.0), Some(100.0), Some(3.0), None]));

    let (_, aggregate, rows) = sampler.sample::<Rates<4>>(
        after(6),
        complete(vec![
            internal([Some(100), Some(1_300), Some(1), None]),
            external("usb-2", [Some(12_000), Some(6_000), Some(20), Some(9)]),
        ]),
    );
    assert_eq!(aggregate, None);
    assert_eq!(rows[0].rates, [None, Some(50.0), None, None]);
    assert_eq!(rows[1].rates, [None; 4]);

    let (_, aggregate, rows) = sampler.sample::<Rates<4>>(
        after(8),
        complete(vec![internal([Some(300), Some(1_300), Some(3), None])]),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(aggregate, Some([Some(100.0), Some(0.0), Some(1.0), None]));
}

#[test]
fn hs2_y85wkb_tunnel_rates_do_not_inflate_physical_throughput() {
    let start = Instant::now();
    let mut sampler = CounterSampler::default();
    let reading = |receive, transmit| {
        complete(vec![
            reading("wifi", "en0", [Some(receive), Some(transmit)], true),
            reading("ethernet", "en1", [Some(42), Some(42)], true),
            reading("vpn", "utun0", [Some(receive), Some(transmit)], false),
            reading("bridge", "bridge0", [Some(receive), Some(transmit)], false),
        ])
    };
    sampler.sample::<Rates<2>>(start, reading(100, 200));
    let (status, aggregate, rows) =
        sampler.sample::<Rates<2>>(start + Duration::from_secs(2), reading(1_100, 2_200));
    assert_eq!(status, IoStatus::Ready);
    assert_eq!(aggregate, Some([Some(500.0), Some(1_000.0)]));
    assert_eq!(rows[0].name, "bridge0");
    assert_eq!(rows[0].rates, [Some(500.0), Some(1_000.0)]);
    assert_eq!(rows[2].rates, [Some(0.0), Some(0.0)]);
    assert_eq!(rows[3].name, "utun0");
    assert_eq!(rows[3].rates, [Some(500.0), Some(1_000.0)]);
    // HS2-R2DEM4: each row says whether the total counts it.
    let counted: Vec<_> = rows
        .iter()
        .map(|row| (row.name.as_str(), row.counted))
        .collect();
    assert_eq!(
        counted,
        [
            ("bridge0", false),
            ("en0", true),
            ("en1", true),
            ("utun0", false)
        ]
    );
}

#[test]
fn missing_reads_and_unknown_topology_omit_the_total() {
    let start = Instant::now();
    let after = |seconds| start + Duration::from_secs(seconds);
    let mut sampler = CounterSampler::default();
    let snapshot = |receive, transmit, aggregate_complete| {
        Some(Some(CounterSnapshot {
            rows: vec![reading(
                "link",
                "en0",
                [Some(receive), Some(transmit)],
                true,
            )],
            aggregate_complete,
        }))
    };

    sampler.sample::<Rates<2>>(start, snapshot(10, 20, true));
    let (status, aggregate, rows) = sampler.sample::<Rates<2>>(after(1), snapshot(30, 40, false));
    assert_eq!(status, IoStatus::Ready);
    assert_eq!(aggregate, None);
    assert_eq!(rows[0].rates, [Some(20.0), Some(20.0)]);

    let (status, aggregate, rows) = sampler.sample::<Rates<2>>(after(2), Some(None));
    assert_eq!(status, IoStatus::Unavailable);
    assert!(aggregate.is_none());
    assert!(rows.is_empty());

    let (status, aggregate, _) = sampler.sample::<Rates<2>>(after(3), snapshot(100, 100, true));
    assert_eq!(status, IoStatus::WarmingUp);
    assert!(aggregate.is_none());

    let (_, aggregate, _) = sampler.sample::<Rates<2>>(after(3), snapshot(100, 100, true));
    assert!(aggregate.is_none());
    let (_, aggregate, _) = sampler.sample::<Rates<2>>(after(5), snapshot(100, 100, true));
    assert_eq!(aggregate, Some([Some(0.0), Some(0.0)]));
}

#[test]
fn unsupported_readings_are_explicit_and_never_look_idle() {
    let frame = IoReadings::unsupported();
    assert_eq!(frame.disk.status, IoStatus::Unsupported);
    assert_eq!(frame.network.status, IoStatus::Unsupported);
    assert!(frame.disk.aggregate.is_none() && frame.disk.devices.is_empty());
    assert!(frame.network.aggregate.is_none() && frame.network.interfaces.is_empty());
}
