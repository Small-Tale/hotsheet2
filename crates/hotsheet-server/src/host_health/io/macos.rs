mod disk;
mod network;
mod ports;
mod registry;

use super::CounterSnapshot;

pub(super) fn disk() -> Option<CounterSnapshot<4>> {
    disk::snapshot()
}

pub(super) fn network() -> Option<CounterSnapshot<2>> {
    network::snapshot()
}
