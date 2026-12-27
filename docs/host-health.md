# Host health sampler

Status: **partial**. The server sampler, push channel, REST and CLI configuration, and a client
resource have shipped (HS2-DTAVQA), and the Stats **This Mac** cards render them (HS2-NS0AYR). The
project sidebar's Live section callouts shipped with HS2-F788GW; the grid sidebar callouts are a
follow-up (HS2-E1AQE8). The approved
design is HS2-CT5EWR.

Related: [04 Core server and CLI](04-core-server-cli.md) (change bus),
[06 Clients](06-clients.md), and the change-event contract
[`contracts/v1/change-event.schema.json`](contracts/v1/change-event.schema.json).

## Purpose

When agents work unattended (overnight, or with the user away from the desk), the machine running
the server is a single point of failure. If it fills its disk, swaps itself to a crawl, sleeps
on battery, loses its network, or throttles, every agent on it stops. The sampler watches that
machine and tells clients when a threshold is crossed, so the glance surfaces stay a **dark
cockpit**: one "all normal" line until something is wrong, then one full-width callout per
condition. Likely-critical callouts keep their full width in compact mode.

Every value describes **the server's host**, which may not be the device showing it (for example
a phone). The snapshot therefore carries the host's name, OS and architecture, and surfaces label
the stats with that name.

## Signals

| Signal    | Reading                                                                                                                                                                                               | Warning                                                                          | Critical                                                                          | Reason codes                                                               |
| --------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------- | --------------------------------------------------------------------------------- | -------------------------------------------------------------------------- |
| `disk`    | Free and total bytes of the worst monitored volume (the store's, plus [chosen disks](#monitored-disks)). Consumption is a robust trend (see [Disk trend](#disk-trend)), with projected hours to full. | free < `disk_warning_free_gib`, or hours to full < `disk_warning_hours_to_full`  | free < `disk_critical_free_gib`, or hours to full < `disk_critical_hours_to_full` | `low_free_space`, `projected_full`                                         |
| `memory`  | OS memory-pressure level and swap in use. Swap growth is a least-squares fit over the last hour.                                                                                                      | OS pressure _warn_, or swap growth ≥ `swap_warning_growth_mib_per_hour`          | OS pressure _critical_                                                            | `pressure`, `swap_growth`                                                  |
| `cpu`     | Whole-machine busy percent, the busiest process's executable name and percent (never its arguments or path), and the last hour's history (see below).                                                 | busy ≥ `cpu_warning_percent` continuously for `cpu_sustain_minutes`              | —                                                                                 | `sustained_cpu`                                                            |
| `power`   | On battery, battery percent, lid closed, sleep-prevention assertion held, idle system-sleep timer.                                                                                                    | battery below 50% while on battery; or idle sleep enabled with no assertion held | lid closed on battery; battery ≤ `battery_critical_percent` on battery            | `on_battery`, `idle_sleep_allowed`, `lid_closed_on_battery`, `battery_low` |
| `network` | Whether a default route exists, and its interface. No packet is sent.                                                                                                                                 | —                                                                                | no default route                                                                  | `no_default_route`                                                         |
| `thermal` | Whether the OS records thermal or performance throttling (macOS `CPU_Speed_Limit` below 100, or a recorded warning level).                                                                            | throttled                                                                        | —                                                                                 | `throttled`                                                                |

Each signal reports one status: `normal`, `warning`, or `critical`, or one of two non-alerting
states:

- `unsupported`: the platform has no reader for that signal.
- `unavailable`: the reader failed this tick, for example because a tool is missing or its output
  could not be parsed.

A non-alerting state never produces a callout or a guessed value. Physical memory amounts
(`available_bytes` and `total_bytes`, HS2-EQFKM2) come from the OS capacity reader independently of
pressure and swap. The sidebar shows total minus available as memory used. Invalid or missing
amounts are unavailable.

## Platforms

| Platform   | Disk                  | Memory                                                                                                                                  | CPU                                                     | Power                                                                                                                                                                       | Network                                                               | Thermal                                                                                    |
| ---------- | --------------------- | --------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
| macOS      | `statvfs`             | `sysctl kern.memorystatus_vm_pressure_level`, `vm.swapusage`                                                                            | `ps -A -o %cpu=,comm=`                                  | `pmset -g batt`, `pmset -g assertions`, `pmset -g`, `ioreg AppleClamshellState`                                                                                             | `route -n get default`                                                | `pmset -g therm`                                                                           |
| Linux      | `statvfs`             | `/proc/pressure/memory` (`full avg60` ≥ 10 is critical, `some avg60` ≥ 20 is a warning), `/proc/meminfo` swap                           | `/proc/stat` delta, plus `ps` for the top process       | `/sys/class/power_supply`, ACPI lid, blocking `systemd-inhibit` sleep requests, and `loginctl` idle action when available. Missing tools or policy remain unknown (`null`). | `/proc/net/route`                                                     | CPU thermal-throttle counter deltas when exposed; otherwise `unsupported` or `unavailable` |
| Other Unix | `statvfs`             | `unsupported`                                                                                                                           | `unsupported`                                           | `unsupported`                                                                                                                                                               | `unsupported`                                                         | `unsupported`                                                                              |
| Windows    | `GetDiskFreeSpaceExW` | `GlobalMemoryStatusEx`; pagefile usage from `Win32_PageFileUsage` when CIM is available. Windows memory-pressure level remains unknown. | `GetSystemTimes` delta; busiest process remains unknown | `GetSystemPowerStatus`, `powercfg /requests` and active idle-sleep policy. Lid state remains unknown.                                                                       | `GetBestRoute2` default-route verdict; interface index when available | `unsupported`                                                                              |

HS2-MEQ46T adds these readers. A missing native API, system utility, counter, or recognizable
policy output remains `unavailable` or `null`; it never implies a healthy reading. Windows
thermal and lid state have no reader. Linux throttling needs two samples to compare cumulative
counters; the first sample is `unavailable`.

## CPU history

`signals.cpu.history` (HS2-RBFR94) is the last hour of CPU as twelve five-minute averages of the
sampled busy percent, kept in server memory only:

- Buckets are aligned to the epoch (every client agrees on the boundaries), oldest first, ending with
  the bucket that holds the newest sample; `ends_at` is that bucket's end (`null` before the first
  sample).
- A bucket with no sample, because the server was down or the reader failed, is `null`, never a
  guessed value. A restart starts an empty history.
- A wall clock stepped backwards restarts the window rather than misplacing buckets.
- An unsupported or unavailable CPU reader keeps the existing history and adds nothing.

The history rides the snapshot reads below; it adds no change event.

## Disk trend

The disk consumption rate must not swing with one build's burst or an idle stretch
(HS2-Y2HGY9). It is the **Theil–Sen** slope of free space: the median of every pairwise slope
between samples. A burst that is written and later deleted, or one noisy sample, moves only the
pairs that touch it, so the median stays on the trend.

- **Window.** Up to six hours of samples, at most one point per minute whatever
  `sample_seconds` is (at most 360 points). A rate needs at least 3 points spanning 10 minutes.
- **Idle.** A flat or growing volume consumes `0` and projects nothing.
- **Sustained fast fill.** The recent rate is the smaller of the last hour's and the last 20
  minutes' robust slopes. When it is faster than the six-hour trend and alone projects the
  volume full sooner than `disk_critical_hours_to_full`, it replaces the trend, so a real
  emergency still calls out within minutes.
- **Swap growth** keeps the one-hour least-squares fit.

## Largest growing directory

The Disk card names the Hot Sheet-managed directory that grew the most (HS2-KK02QB). The
snapshot carries it as `signals.disk.growth` (`HostHealthDiskGrowth`). The value is `null` before
the first walk and absent from older servers.

- **What is measured.** Only paths Hot Sheet manages; user content is never walked:
  - Each registered checkout's linked git worktrees, measured whole as `worktrees/<name>`. They
    are read from `.git/worktrees/*/gitdir`, so no `git` process runs.
  - The checkout's own top-level `target` and `node_modules` (`<alias>/target`,
    `<alias>/node_modules`). These stay listed while absent, at 0 bytes, so a cleaned cache that
    fills again shows its refill. A checkout that is itself a worktree is measured once, as the
    worktree.
  - Its ticket stores (`stores/<name>`), the server's store, and the machine home (`data/<name>`).
  - Hot Sheet's own temporary entries (`hs2-shim-*`, `hotsheet-ai-probe-*`, `hotsheet2-wake`), as
    one `temp/hotsheet` unit.
- **When.** One server-side background job walks in two cases. Both share one two-second walk
  budget, one size history and one result:
  - Hourly, an hour after the previous walk.
  - At once when a This Mac card opens, if the newest walk is older than 15 minutes. A card is
    open when a host-channel client follows `host_health_snapshot`, the same demand signal as the
    live hardware feed.

  The hourly timer and the channel demand wake the job. No client request starts a walk, and
  clients receive the result only through the snapshot and its event.

- **Growth.** Each directory walked completely is compared with its own previous complete size.
  The largest increase is reported with `grew_bytes`, the time window (`since` to `sampled_at`)
  and a `kind` (`worktree`, `build_cache`, `packages`, `data`, `temp`). A shrink, or a directory
  that is gone, is not growth. A directory that disappears and returns starts a new baseline.
- **Budget.** A walk sums allocated blocks and does not follow symlinks. The walk checks one
  deadline as it goes, and a directory it does not finish counts as unmeasured. Each walk starts
  with the directories the previous walks did not reach, so a directory cut off by the deadline
  does not block the rest.
- **Status.** `status` takes one of three values, with `measured` of `directories` counting the
  directories walked completely:
  - `baseline`: nothing was comparable yet.
  - `measured`: every directory was walked.
  - `partial`: the budget ran out. Only directories walked completely are compared, and nothing
    is estimated.
- **Privacy.** The directory label, relative to its root, appears only in the snapshot:
  `GET /host-health` and its checkout-authorized `host_health_snapshot` channel form. A changed
  result emits `{ "kind": "host_health", "id": "disk_growth", "slug": "<status>" }`, which has no
  name. Logs record counts, status and elapsed time only.
- **Card.** The store's Disk card adds one quiet line:
  - When something grew: "Grew most: worktrees/hs2-x +12 GB in 1h 00m", with " · partial walk"
    after a partial walk.
  - When nothing grew: "No Hot Sheet directory grew", or "No growth found · partial walk".
  - Before a comparison: "No growth measured yet".

  A long name truncates in the middle and keeps the amount, with the full line as its title, as
  the CPU card does for a long process name (HS2-2TEAFA).

## Monitored disks

The `disk` signal used to describe only the volume that holds the primary store. Host health now
also watches other disks the user chooses (HS2-NHK8V8):

- **Detection.** Each sample lists the other local, writable, user-visible volumes:
  - macOS: mounts under `/Volumes` that are local, writable, and not hidden. Network shares,
    read-only images, and local Time Machine snapshots are skipped.
  - Linux: read-write block-device file systems, without boot, snap, or loop mounts, and each
    device once.
  - Windows (HS2-FWF7AX): every drive letter (`GetLogicalDriveStringsW`) on a fixed or removable
    drive with a mounted, writable volume. Network, optical, and RAM drives and empty card
    readers are skipped; a network share is added by path.
  - Other platforms detect nothing yet; only the store's volume and added disks count.

  The store's own volume is recognised by its device number (on Windows, the volume serial
  number from `GetVolumeInformationW`, so an 8.3 short name or a verbatim path resolves to the
  same volume) and never listed twice.

- **Identity.** A volume is keyed by its OS volume UUID (macOS `diskutil info`, looked up once per
  mount; Linux `/dev/disk/by-uuid`; Windows the volume GUID from
  `GetVolumeNameForVolumeMountPointW`), as `uuid:<UUID>`, else by its mount point, as
  `mount:<path>`. The key survives a removable drive's unplug and reconnect.
- **Choices.** A choice is a machine-wide setting, `host_health.disks` in
  `${HOTSHEET_HOME}/settings.json`. It maps each volume id to
  `{ "monitor": bool, "label", "mount", "manual"? }`, and a missing or unreadable value means no
  choices. A detected volume without a choice is `pending`: it shows its size, never calls out,
  and the Stats This Mac cards ask once whether to monitor it ("Monitor" or "Ignore").
  `PUT /host-health/disks` with `{ "id", "monitor" }` saves the choice and answers with the
  updated snapshot. The store's volume is always monitored (409), and an unknown id is 404.
  Settings and the Stats prompt announce the latest write outcome through the app toast
  (HS2-VJPVCG). A refused choice keeps its reason inline. A later snapshot read reports
  its own failure separately.
- **Absence.** A saved volume that is not mounted stays in the list as not present, keeps its
  choice, and reports no values. When it reconnects under the same id it is monitored, or
  ignored, again without asking.
- **Evaluation.** Each monitored volume has its own robust trend (see [Disk trend](#disk-trend)),
  thresholds, margins, and three-sample recovery. The `disk` signal takes the worst committed
  volume, the store's on a tie, and shows that volume's values with `volume_id` and
  `volume_label`. Combining volumes adds no second recovery delay. A monitored volume that is
  unplugged takes its callout with it.
- **Snapshot.** `disks` lists the store's volume first, then each present volume, then each absent
  saved one. Each entry has `id`, `label`, `mount`, `store`, `manual`, `decision`
  (`included`, `excluded`, or `pending`), `present`, `status`, `reason`, and its values. Every
  volume's `label` is its name, never its role (HS2-E335AQ). The store's volume uses the OS volume
  name, looked up once per server: `diskutil`'s Volume Name on macOS, where the startup disk's
  hidden Data volume takes the startup disk's name (for example "Macintosh HD"), or the file-system
  label on Linux, or the volume label on Windows, read in process from `GetVolumeInformationW`
  (HS2-6581GT). Without one it uses the mount point's last component, and `Local disk` for a
  drive root such as `/` or `C:\` or when nothing is reported. A remote host reports its own names,
  so its Host Stats shows them unchanged. `hotsheet-cli host-disks list` uses the same name.
- **Events.** When a volume appears, leaves, or its decision changes, the sampler emits one
  `host_health` change event with `id: "disks"` and `slug: "changed"`. A saved choice emits the
  same event at once, so every client re-reads the snapshot. The event never carries a volume name
  or path.

## Managing disks

App Settings → General → **Host health disks** (HS2-KBVZV1) lists every disk in the snapshot's
`disks`: the store's (always monitored, its switch disabled), each detected disk, and each saved
disk that is not connected. A Monitor switch saves at once through `PUT /host-health/disks`.
When a disk's latest choice is refused, its switch returns to the last confirmed setting even if a
different disk has since saved (HS2-SCD68P). The latest action determines the toast and inline refusal.
**Forget** appears on a disconnected disk or one added by path; it calls
`DELETE /host-health/disks?id=` and drops the saved choice, so a still-connected detected disk asks
again. **Add Disk…**, the workspace toolbar pill while App Settings › General shows (HS2-3QWC22),
opens a dialog for a path on the server's machine. `POST /host-health/disks`
with `{ "path" }` monitors the volume holding that path, which covers mounts detection skips, such
as a network share:

- A detected volume keeps its UUID id; any other mount is keyed `mount:<path>` and marked `manual`.
- A path on no volume is 404 and keeps the dialog open with the reason; the store's own volume is
  409 because it is always monitored.
- The latest Add or Forget write announces its result through the app toast when it settles
  (HS2-EMB33D). A refusal keeps the reason beside the list or in the Add Disk dialog, so it remains
  available after the toast closes. A later host snapshot refresh reports its own read state.
- An added mount counts while something is mounted there (its device differs from its parent's).

Headless, `hotsheet-cli host-disks list [--json] | monitor <id> | ignore <id> | add <path> | forget
<id>` makes the same choices through the same `hotsheet_ticketing::host_health_disks` workflow
(`add_disk`, `set_monitor`, `forget_disk`) and writes the same machine-wide setting. A running
server applies it on its next sample.

## Hysteresis

The sampler is built so that callouts do not flap:

- **Escalation is immediate.** A sample that crosses a higher level commits at once, including a
  jump from normal straight to critical.
- **Recovery needs two things:**
  1. A margin. While a level holds, its free-space line moves up 10%, its projection line moves
     out 25%, the CPU line drops 5 points, swap growth must fall below 80% of the line, and the
     battery line rises 5 points.
  2. Three consecutive samples below the level (`RECOVERY_SAMPLES`). A relapse resets the count.
- **A failing reader** cannot clear a live callout until the same three samples have passed.

## Delivery

Sampling runs on the server only, at `sample_seconds` intervals. It reads local tools and files
and makes no network requests. Clients re-read snapshots in response to events and use genuine
long polling for the fast CPU feed.

- **Change events.** Each committed change into, out of, or between callout levels emits one
  durable, cursored change event on the existing bus. The host channel streams it and
  replays it from a cursor (docs/40 §40.9):

  ```json
  { "cursor": 812, "store": "", "kind": "host_health", "id": "disk", "slug": "warning", "message": "low_free_space" }
  ```

  The fields are:

  - `id`: the signal.
  - `slug`: the new status.
  - `message`: the reason code, absent when there is none.
  - `store`: empty, because the event belongs to the server, not to a store.

- **Snapshot notices.** A coarse snapshot notice (`id: "snapshot"`, `slug` = the overall level)
  goes out on the first sample. Rounded changes can send another notice:

  - free GiB
  - hours to full
  - swap in 256 MiB steps
  - available physical memory in five-percentage-point steps
  - CPU in 10-point steps
  - battery in 5-point steps
  - power source
  - reachability

  Notices are sent at most once every 5 minutes and never together with a crossing. The first
  sample at or after ten minutes without a notice also emits one, so steady readings remain
  fresh. The snapshot advertises `valid_until_ms` based on the configured sampling cadence and a
  delivery grace period. An open sidebar marks expired values stale with its local display clock.

- **`GET /host-health`** returns the full snapshot (`HostHealthSnapshot` in the OpenAPI contract).
  The legacy client reads it on start, each `host_health` event and change-stream resync. The
  event payload stays minimal. Visible local Stats (HS2-5K3XFW) can receive the same complete snapshot
  directly through the authenticated checkout's `host_health_snapshot` latest topic. Older peers
  and interruptions retain the event-driven read. Hiding or leaving Stats releases its subscription.
  See [Real-time channels](40-realtime-channels.md#visible-local-stats-host-health-hs2-5k3xfw).
- **Client resource.** The web client resource is `clients/web/src/host-health-resource.ts`. The
  runtime creates one per client (every project reaches the same machine server through the
  bridge) and feeds it every project stream's events and resyncs (HS2-NS0AYR). It
  coalesces bursts into one follow-up read. It dedupes the same event cursor arriving through
  several project streams of one server, and it resets that cursor on resync, because a
  restarted server restarts its cursors.
- **Remote servers.** Each remote project tab owns its own resource, read through its bridge path
  and fed by its own stream (HS2-K4DY5G). Stats scoped to a remote tab shows that resource and,
  while visible, follows the remote's `host_health_snapshot` topic through the same path
  (HS2-0TRWE1, `docs/34-glance-surfaces.md` §34.8). All-projects Stats does the same for each
  remote server with an open tab, one section per server (HS2-2396Q3). The remote session sees only
  what this contract
  already gives it, including the largest growing directory's label.

Event values are metrics and stable codes only. No ticket, path, or customer content appears in
them. The largest growing directory (HS2-KK02QB) is named only in the snapshot; its
`disk_growth` event carries the status code alone.

## Live CPU

The snapshot's CPU reading refreshes only with the sampler and the snapshot notices above, so it
cannot feel live. While a client shows the CPU card, a separate live feed (HS2-CPFBWP) samples
per-core CPU every 2 seconds:

- **Readers.** macOS reads `host_processor_info` (no subprocess). Linux reads the `cpuN` lines of
  `/proc/stat`. Windows (HS2-EN52GE) reads `NtQuerySystemInformation`
  `SystemProcessorPerformanceInformation`, also without a subprocess: each logical processor's busy
  ticks are kernel time minus idle time plus user time, and its total ticks are kernel plus user
  time (Windows kernel time includes idle time). That call covers only one processor group, so a
  machine with more than 64 logical processors, where the entries do not cover every active
  processor, reads as `unavailable` rather than a partial machine (HS2-FJPHBT). Other platforms
  answer `unsupported`, and the client stops asking.
  The host health sampler being off (`HOTSHEET_HOST_HEALTH_SAMPLER=off`) also answers `unsupported`.
- **Long poll.** `GET /host-health/cpu?after=<seq>&timeout_ms=<n>` (`HostCpuFrame` in the OpenAPI
  contract) returns as soon as the server holds a frame newer than `after`. With no newer frame it
  waits up to `timeout_ms` (default 10 seconds, at most 25) and returns the current frame. A
  missing `after`, or one ahead of the server's (a restarted server), returns the current frame at
  once. The client sends its next request when the answer arrives, so the server's sampling, not a
  client timer, paces the requests.
- **Lifecycle.** The first request starts the fast sampler. The first frame compares two readings
  half a second apart, and later frames compare readings 2 seconds apart. The sampler stops 15
  seconds after the last request, so nothing samples while no one watches.
- **Frame.** A frame carries `seq`, `status`, `sampled_at`, `busy_percent` (the whole machine),
  `core_percent` (each logical core, in OS order), `core_kind` and `core_kind_names` when known, and
  `interval_ms`. Its
  `status` is:
  - `live`: the frame carries values.
  - `starting`: the sampler has one reading and waits for the next.
  - `unavailable`: the reader failed, so the values are empty, never guessed.
  - `unsupported`: there is no reader.
- **Core kinds (HS2-MS8V19).** `core_kind` gives each core's kind, parallel to `core_percent`:
  `performance`, `standard`, `efficiency`, or `unknown`. A kind is a tier's rank: performance
  above standard above efficiency. The sampler reads the topology once per run and never infers
  it from core order:
  - macOS reads each IODeviceTree `/cpus` entry's `logical-cpu-id` and `cluster-type`. The
    cluster type only assigns the core to a tier: `P` ranks first, `M` second, and `E` last, so
    `P` is performance, `M` standard, and `E` efficiency.
  - **Tier names (HS2-DZT1E2).** On macOS, `core_kind_names` names each kind with the OS's
    `hw.perflevelN.name`. Perflevel 0 is the highest tier, so the kinds present, highest
    first, are perflevels 0, 1, and so on. An M5 Pro has 5 Super and 10 Performance cores and
    no efficiency cores, so it names `performance` "Super" and `standard` "Performance". An M1
    to M4 chip names its tiers Performance and Efficiency. The names apply only when
    `hw.nperflevels` equals the number of tiers present and each `hw.perflevelN.logicalcpu`
    equals its tier's core count. A core without a cluster type, an unreadable sysctl, or any
    mismatch omits the names. Linux and other platforms name no tiers. Without names, clients
    show the generic kinds.
  - Linux uses the Intel hybrid lists `/sys/devices/cpu_core/cpus` (performance) and
    `/sys/devices/cpu_atom/cpus` (efficiency). Otherwise it buckets each CPU's `cpu_capacity`:
    the highest tier is performance, the lowest efficiency, and any between standard. Kinds are
    aligned to the `/proc/stat` CPU ids, so offline CPUs do not shift them.
  - The fields are omitted when no core's kind is known (a uniform machine, Windows until
    HS2-EK079F, other platforms), and from any frame whose core count differs.
- **No ring traffic.** Frames are not change events. They never enter the cursored change
  ring, so the threshold-crossing replay is unchanged.
- **Client.** Visible Stats, sidebar and Systems surfaces follow `host_cpu` through their project
  API paths (HS2-A6AYZ7). A paired machine without an open project, a Stats view with only its direct
  host API, and a protocol mismatch use `clients/web/src/host-cpu-feed.ts` to long-poll. Leaving the
  surface or hiding the page releases the topic subscription or aborts the current request. A new
  API path starts a fresh feed. The sidebar waits for its selected view to paint. After a long-poll
  failure or an `unavailable` frame, the client waits before asking again, starting at 1 second and
  doubling to at most 30 seconds. A good frame resets the wait.
  The This Mac CPU card shows the live busy percent, the core count, and a per-core meter
  (`CpuCoreMeter`). It falls back to the snapshot whenever the feed has no live frame.
- **Core types in the meter (HS2-MS8V19).** With kinds, the meter draws the highest-performance
  tier first and the lowest last (HS2-DZT1E2). Cores keep their OS order within a tier, and
  `unknown` cores come last. Column width follows the tier's rank among the tiers present: the
  first tier draws at full width, the second at three-quarter width, and a third at half width.
  An `unknown` core draws at full width. A wider gap separates the tiers (the maintainer's design
  choice B, "Width + cluster gap"), and the meter stays monochrome. The title and accessible name
  follow the drawn order. They count each tier, highest first, and name every core's tier with
  the OS's name when the frame has one ("15 cores (5 Super, 10 Performance): core 1 (Super)
  …"), or with the generic kind otherwise. The difference therefore does not rely on the
  drawing. Without kinds, or with all `unknown`, the meter draws as before, in OS order.

## Live disk, network, and GPU activity

The visible sidebar follows the selected host's `host_hardware` topic on the
[host channel](40-realtime-channels.md#4010-demand-driven-producers-hs2-5k3xfw). Sampling starts on
demand and repeats at a two-second cadence while watched. On a server with an incompatible
real-time protocol the sidebar uses `GET /host-health/hardware`. This long poll can wait for a newer
frame or return on timeout. A zero timeout returns immediately, the default is ten seconds, and
the server caps waits at twenty-five seconds. Long-poll interest expires after fifteen seconds.
These frames stay off the threshold event ring. Disabling the host sampler or selecting an
unsupported platform yields unsupported disk, network, GPU and memory-bandwidth readings.
Starting and sampling-task failures carry no readings.

The macOS readers use native IORegistry disk and GPU properties and the interface statistics
reported by the routing subsystem. The Linux disk and network readers (HS2-257Y7D) use
`/proc/diskstats` and `/sys/class/net/<name>/statistics`. Both run as the existing host user.
The Linux GPU reader (HS2-B7AT4E) uses the DRM cards under `/sys/class/drm`, also without a
subprocess. The Windows disk and network readers (HS2-ZMY1FZ) use `IOCTL_DISK_PERFORMANCE` on each
physical drive and `GetIfTable2`, also without a subprocess. Windows GPU activity reports
`unsupported` until its reader ships (HS2-TBKX6Y).

On Linux:

- A disk counts when `/sys/block` lists it as a whole device and a hardware `device` link backs
  it. Partitions and software layers (loop, device-mapper, md, zram) are left out. Byte rates use
  the kernel's fixed 512-byte sectors. A disk's instance id includes its `diskseq` where the
  kernel has one, so a disk detached and replaced under the same name starts a new row.
- An interface with a `device` link is a network card and counts toward the total. Bridges,
  bonds, tunnels, VPNs and container links keep their own rows but stay out of the total, and
  loopback is left out entirely. A card that cannot be read leaves the total unknown.
- The `kind` comes from sysfs: `wireless` or `phy80211` is Wi-Fi, another card is Ethernet,
  `tun_flags` is a VPN, `bridge` or `bonding` is virtual. Other names follow the shared name
  rules.
- A GPU is a `cardN` entry (not a connector such as `card0-DP-1`, not a render node) whose
  `device` link resolves to a device with a bound `driver`. Its id is `drm-<PCI address>`, so it
  stays the same when card numbers change, and a card whose links vanish mid-listing (hot-unplug,
  driver unbind) is left out of that sample. No `/sys/class/drm` (containers, headless servers)
  means no GPU and reads `unsupported`.
- An `amdgpu` card's percent is `device/gpu_busy_percent`, an integer from 0 to 100. A missing
  file means the kernel has no counter; any other value or read error leaves that tick's percent
  empty. A card whose `power/runtime_status` is `suspended` reads 0 % without opening the busy
  file, since reading it can wake the GPU. VRAM is `dedicated` from `mem_info_vram_used` and
  `mem_info_vram_total` when the total is positive and covers the used count, otherwise
  `unsupported`; an APU reports its reserved carve-out this way. The name is `product_name` when
  the board publishes one, otherwise "GPU n". Synthetic sysfs fixtures cover these rules; no AMD
  hardware run is recorded yet.
- Other drivers (the proprietary `nvidia` driver, `i915`, `xe`, `nouveau`, virtual adapters)
  publish no comparable sysfs counters. Their cards are listed with no percent and `unsupported`
  VRAM, so a host with only such cards reports GPU activity as `unsupported`. NVIDIA through NVML
  is HS2-CPEKRN.

On Windows:

- The disks are the `PhysicalDriveN` devices `QueryDosDeviceW` lists, so volumes and partitions
  never appear. Each is opened with no access rights and read with `IOCTL_DISK_PERFORMANCE`
  (cumulative bytes, reads and writes) and `IOCTL_STORAGE_QUERY_PROPERTY` (its bus type). A disk
  counts toward the total when its bus type is a known physical one. Storage Spaces virtual
  disks, VHDs, other virtual-bus disks and an unknown bus type keep their own rows but stay out of
  the total. A disk whose descriptor cannot be read keeps its row out of the total and leaves the
  total unknown, and so does a disk whose counters cannot be read (it has no row). A removable
  drive with no media is left out. The disks that make up a Storage Spaces pool are hidden from
  the drive list, so their traffic shows only as the pool's virtual disk. Rows are named "Disk n",
  as Task Manager does. The instance id carries a hash of the disk's vendor, product and serial
  strings, so a disk replaced under the same number starts a new row and the serial is never
  shown. The read and write counts are 32-bit; a wrap leaves that sample's operation rate empty.
- Interfaces come from `GetIfTable2`'s 64-bit `InOctets` and `OutOctets`, read as one table.
  Filter interfaces (the same adapter again under each lightweight filter) and software loopback
  are left out. Only hardware interfaces (`HardwareInterface`) count toward the total. Software
  interfaces keep their own rows while up and are left out while down, so the idle WAN miniports
  and tunnel adapters Windows always lists do not crowd the rows. A row is named by the
  interface alias ("Ethernet", "Wi-Fi"). Its instance id carries the interface LUID and index, so
  a replaced adapter starts a new row.
- The `kind` comes from the interface type: IEEE 802.11 is Wi-Fi, WWAN is cellular, PPP is a VPN,
  another hardware interface is Ethernet, and another software interface is virtual.

The rules below apply to every platform.

- Disk rates compare cumulative bytes and operations for physical whole devices. Synthesized
  volumes and virtual disk layers do not contribute to the total.
- Network rates compare receive and transmit byte counters. The total is the sum of the physical
  interfaces, the ones an IOKit `IOEthernetInterface` (wired Ethernet or Wi-Fi) backs, each counted
  once, and is reported only when every physical interface was read. Loopback is left out entirely.
  Tunnels (`utun`, `ipsec`), bridges, VLANs and other virtual links keep their individual rates but
  stay out of the total, because their traffic also crosses a physical interface and would be counted
  twice; so with one active Wi-Fi link and a VPN the total equals the Wi-Fi link. Each row's `counted`
  says whether the total includes it, and Host Stats shows the rows it leaves out in a quieter tone
  with "not counted in the total" on hover (HS2-R2DEM4).
- Each network row also carries a best-guess `kind` (HS2-R5W6CP): `wifi`, `ethernet`, `cellular`,
  `vpn`, `virtual` or `other`. The system's hardware-port type (`SCNetworkInterfaceGetInterfaceType`,
  the source of `networksetup -listallhardwareports`) decides first, since Wi-Fi and wired Ethernet
  share a link type. A physical controller, one the total counts, is otherwise Ethernet (Wi-Fi by its
  link type), so a counted row never shows a virtual icon; Apple's `anpi` peripheral links are such
  controllers. Other interfaces follow well-known names (`utun`, `ipsec`, `ppp`, `wg` are VPNs;
  `bridge`, `awdl`, `llw`, `nan`, `ap`, `vmenet`, `gif`, `stf` are virtual; `pdp_ip` is cellular),
  then the link-layer type, and are `other` without evidence. The port list is read again only when a
  new interface name appears. Host Stats shows the matching Lucide icon before each interface name,
  labeled with the type.
- GPU devices are named by the IORegistry `model` of the accelerator (Apple silicon, for example
  "Apple M5 Pro") or of its parent PCI display device (Intel Macs, stored as bytes); only a device
  with no readable model falls back to "GPU n" (HS2-AYR4RY).
- GPU activity uses the driver's device percent over its own sampling window (HS2-TZBFQN).
  One measured device supplies the summary. Multiple devices are shown individually, with no
  aggregate or inferred engine rates. Verification on Apple M5 Pro observed the counter
  rise under synthetic Metal compute and fall back after dispatch ended.
- Each GPU device carries `vram` (HS2-5KN88Q): `dedicated` with `used_bytes` and `total_bytes`,
  `shared` when the GPU uses system memory, or `unsupported`. The byte counts are null unless
  dedicated. The macOS reader takes dedicated VRAM from the driver's `PerformanceStatistics`
  `vramUsedBytes` and `vramFreeBytes` (total = used + free). A device without them that reports
  `In use system memory` is `shared`; Apple silicon reports this, as observed on the M5 Pro. Any
  other device is `unsupported`, so VRAM is never guessed. The discrete-driver keys have not been
  verified on hardware yet (HS2-BM48JV). The Linux sysfs reader is described above (HS2-B7AT4E).
- First readings, reset or replaced counters and incomplete measurements can leave an individual
  rate or aggregate empty. A completed interval with no recorded activity is zero.

### Host memory bandwidth

The hardware frame's `memory_bandwidth` (HS2-Z6M1W2) is measured DRAM traffic at the host's
memory controllers. **It is macOS on Apple silicon only.** Linux, Windows and Intel Macs report
`unsupported`; their candidate counters (Linux uncore IMC events, vendor drivers on Windows) need a
physical host with already-permitted counter access to verify bytes-per-event and controller
scope, and the CI runners are virtual machines without those counters (HS2-S9PGEJ).

- **Reader.** The cumulative `DCS RD` and `DCS WR` byte channels (unit label `B`) of each memory
  controller driver in the IOReport `AMC Stats` / `Perf Counters` group, sampled with the rest of
  the frame every two seconds as the existing user; nothing is elevated. A sample takes well under
  a millisecond after a one-time subscription. The library is private, so the server opens it at
  run time: a Mac without it or without the group reports `unsupported` instead of failing.
- **Verified units.** On an M5 Pro under synthetic load, a 32 GiB sequential read added about
  37 GB to `DCS RD` above the measured idle rate, and an 8 GiB fill added about 9.3 GB to `DCS WR`,
  so the channels count bytes.
- **Fields.** `status` is `unsupported`, `unavailable`, `warming_up` or `ready`. Only `ready`
  carries `scope` (`all_memory_controllers`: every requester at every controller) and
  `read_bytes_per_second`, `write_bytes_per_second` and `total_bytes_per_second`; every other
  status carries nulls. Servers older than the field omit it.
- **States.** The first sample, and the first after any gap, is `warming_up`. A failed sample, a
  counter that goes backwards (reset or wrap), a changed controller set, missing read or write
  channels, or no elapsed time is `unavailable` for that tick and restarts the baseline. A
  completed interval with no traffic is a real zero.
- **Sidebar.** The compact host line shows "Memory bandwidth" with its total. The expanded row
  keeps the total and adds "All memory controllers" with its read and write rates. An unsupported,
  unavailable or warming reading shows its status word when expanded and no compact line, never
  zero. RAM occupancy, peak specifications and power estimates are never substituted.
- **No requester split.** Per-agent channels (CPU clusters, GPU, display, media) exist, but their
  attribution has not been reconciled to the controller total, so no CPU/GPU/media breakdown is
  published.

## Capacity readings

Orchestration capacity (HS2-J8PRTV, [26](26-orchestration-projects.md) §26.10) reads the host
through a second injected source, `CapacitySource`, beside `HostSource`. It shares the OS
physical-memory readers with the health sampler and measures the resident memory of each AI session.

- **On demand only.** Capacity requests do not follow
  `sample_seconds`. One is taken when a capacity or admission request asks, and it is shared for
  three seconds. `HOTSHEET_HOST_HEALTH_SAMPLER=off` does not affect it. They emit no change
  events or change the `/host-health` snapshot.
- **Free and total RAM.** macOS reads `vm_stat` and counts free, speculative and inactive pages
  at the page size its header states; total memory comes from `sysconf`. Linux reads
  `MemAvailable` and `MemTotal` from `/proc/meminfo`; a kernel without `MemAvailable` is unknown,
  and `MemFree` is not used in its place. Windows reads `GlobalMemoryStatusEx`: `ullAvailPhys` as
  free and `ullTotalPhys` as total (HS2-4A5AV7).
- **CPU.** Two per-core tick readings 250 ms apart, with the live CPU feed's readers. Windows
  takes two `GetSystemTimes` readings 250 ms apart instead (HS2-4A5AV7). Platforms without a
  reader report unknown.
- **Disk.** The volume holding the checkout the request names, not the store's.
- **Session memory.** One `ps -A -o pid=,ppid=,rss=` listing, summed over the process tree of each
  AI terminal's journalled process id. Only ids and sizes are read. A process that is not listed
  has no value. Windows (HS2-4A5AV7) takes the tree from one Toolhelp process snapshot (process
  and parent ids only) and sums each member's working set from `K32GetProcessMemoryInfo`. A
  member that cannot be opened counts as zero; the root itself must be listed.

A value that cannot be read is unknown and is never estimated.

## Machine capabilities

What the machine _is_ rides in the capacity snapshot as `capabilities` (HS2-ZY4Z4G,
[26](26-orchestration-projects.md) §26.10), for plan steps that require an OS, an architecture,
a GPU, an AI tool or a toolchain. `CapacitySource::capabilities` reads it; the reading is kept for
ten minutes, or until the machine owner declares other toolchains. It is taken only when a
capacity request asks, never on a timer and never once per request.

| Value        | macOS                                                                        | Linux                                                     | Windows                                                                                  |
| ------------ | ---------------------------------------------------------------------------- | --------------------------------------------------------- | ---------------------------------------------------------------------------------------- |
| OS version   | `sysctl kern.osproductversion`                                               | `VERSION_ID` and `ID` of `/etc/os-release`                | `CurrentMajorVersionNumber.CurrentMinorVersionNumber.CurrentBuildNumber` in the registry |
| Architecture | Native ARM or `hw.optional.arm64`, so Rosetta reads `arm64`                  | the build's architecture                                  | `IsWow64Process2`, so an emulated x64 server reads `arm64`                               |
| CPU model    | `sysctl machdep.cpu.brand_string`                                            | `model name` (or `Model`) in `/proc/cpuinfo`              | `ProcessorNameString` in the registry                                                    |
| GPU          | Apple silicon: `apple`; Intel Mac: PCI display vendors from the I/O registry | PCI vendor of each `/sys/class/drm/cardN`, `/dev/nvidia0` | `ProviderName` and `DriverDesc` of each display-adapter class key                        |

On Intel Macs the server reads PCI display-class properties through IOKit without spawning a
command. An unreadable registry gives an unknown GPU capability (HS2-TNV95E).
The Platforms target `macos-intel-gpu` runs the live Intel test and vendor fixtures when named
explicitly. The hosted VM test verifies the native Intel path and reports the guest-visible
capability. A run on Intel Mac hardware can verify detection of its physical GPU.

Virtual display adapters (virtio, VMware, QEMU, QXL, VirtualBox, Hyper-V, Parallels, the
Microsoft basic adapter) are not GPUs. AI tools are the detected drivable plugins; toolchains are
the machine owner's declared list (§26.10). Each version is one `--version` probe of the program
found on `PATH` (with `PATHEXT` on Windows), run in parallel, bounded at five seconds, and cut to
a bare version token such as `1.97.0`: no other output is kept. A toolchain counts as installed
when its version command succeeds, so a launcher stub that only reports the tool missing (the
macOS `java` stub, `xcodebuild` without Xcode, the Windows Store `python` alias) does not count.
With `HOTSHEET_AI_TOOL_PROBES=off` nothing is run: a program on `PATH` is installed with no
version. The pure parsers (`parse_version`, `parse_os_release`, `parse_cpuinfo_model`,
`pci_gpu_vendor`, `display_adapter_vendor`, `windows_version`, `find_program`) are tested on every
host; each platform's readers are tested on that platform.

## API throughput observations

A local host caller can report rate limits from an Anthropic or OpenAI API response it
already received (HS2-CAJY7Q). Pass its captured response headers to
`hotsheet-cli provider-usage observe --provider <anthropic|openai> --binding <label>` on stdin.
Use an opaque local binding to distinguish credential contexts. The CLI selects validated
measurements from the final header block before forwarding. The local-bearer-only
`POST /host-health/provider-usage/api-throughput` validates them again and bounds reports
and account count.

The cached `GET /host-health/provider-usage`, `hotsheet-cli provider-usage` and
`hotsheet_provider_usage` expose API bindings in optional `api_accounts`, separate from
subscription accounts. Each binding has its latest observation, with documented request and
token buckets, provider reset times or durations, and a retry time when supplied. Missing
fields remain absent values. A reset or the observation freshness limit marks the reading
stale. New observations reuse `provider_usage` invalidation; reads and idle time make no
inference or billing requests. The snapshot keeps only validated measurements and local
binding labels. Headless `provider-usage share add/remove/list` manages local billing
configuration without credential reads or provider requests.

## API billing on the host

The host reads every configured billing share (HS2-CAJY7Q) once at startup when AI tool
probes are on, and again only when a local caller asks with `hotsheet-cli provider-usage
refresh` (local-bearer-only `POST /host-health/provider-usage/refresh`, answered 202 with
`started`, `coalesced` or `probes_off`). There is no timer: snapshot reads and idle time
never contact a provider, and with `HOTSHEET_AI_TOOL_PROBES=off` no credential is resolved.
One background pass runs at a time; requests during a pass coalesce into one further pass.
Each pass checks for shutdown between shares, and each provider read keeps the explicit
read's bounds (6 seconds per request, 4 pages).

A pass resolves the share's Admin reference only in that provider's purpose-bound namespace,
the same one `key set-openai-admin` and `key set-anthropic-admin` write. It reads the 7
completed UTC days before the current day through the explicit collectors
([OpenAI](04-core-server-cli.md#read-openai-api-billing-hs2-gbrc9j),
[Anthropic](04-core-server-cli.md#read-anthropic-api-billing-hs2-1jgqbw)), so a partial day is
never included. A result is published only while its share still has the generation it was
read with; a share removed, replaced or removed and re-added during a read never receives
that read's report. An unreadable registry keeps the previous results. A successful pass
retires billing for removed or replaced shares without touching API throughput.

The provider-usage read lists results in optional `api_billing_accounts`, keyed by the same
`anthropic_api` / `openai_api` provider id and binding as `api_accounts`, and separate from
both throughput and subscription accounts. Each entry has `availability` (`available`,
`stale` once the report is a day old, or `unavailable` with `reason: credential_unresolved`
when the reference is not registered) and the typed `report` the explicit read prints, with
exact decimal amounts and native currencies. Provider scope ids and credential references
stay in the machine registry. Changes use the existing `provider_usage` event.

[OpenAI rate-limit headers](https://developers.openai.com/api/docs/guides/rate-limits#rate-limits-in-headers) ·
[Anthropic response headers](https://platform.claude.com/docs/en/api/rate-limits#response-headers)

## Provider allowances

`GET /host-health/provider-usage` reads the connected host's cached allowance snapshot
(HS2-81BSTR). `hotsheet-cli provider-usage` and `hotsheet_provider_usage` read that same
snapshot. The endpoint requires the host's existing authentication. It sends no provider
requests. Host and local account binding identify the source. Timestamps are Unix
milliseconds, window duration is in minutes, and the amount of native credits retains
the precision reported by the provider.

The server takes a bounded initial observation through the provider's declared source.
Codex uses its documented read-only RPC and follows typed updates on an existing local
daemon, including one that starts after the host. Account changes invalidate the old
observation before rereading. A disconnected observer retains stale data and reconnects
with bounded backoff. An observation also
becomes stale at its reset or after 15 minutes, whichever comes first. An available
0% is exhausted. Missing measurements remain null. `provider_usage` on the shared
change stream signals a new cached snapshot. No model turns or repeating browser requests
are required.

Codex `token_activity` reports account-wide totals and daily buckets separately from
subscription limits (HS2-R9N7D0). The same bounded observer reads account activity at
startup, reconnect and a change of account. During active use, a native allowance event
can refresh activity at most once every five minutes. An idle connection sends no activity
requests and the last observation ages to stale after 15 minutes. Fields keep their reported tokens,
seconds, days and dates. A null metric is unavailable, while a reported zero is a reading.

The host snapshot also covers explicitly registered native profile aliases (HS2-62M866),
independent of the orchestration scheduler's account labels. Codex requires its App Server
`initialize` response to identify the registered canonical home before reading any account
measurement. Each profile gets its own bounded initial observation, existing-daemon connection,
account-change invalidation and reconnect backoff. The profile monitor observes atomic registry
replacement through the shared nonrecursive `BackgroundWatcher`, which starts and stops the
platform stream off the monitor thread. Initial reads, registration status wakes and local directory
revalidation cover changes while native events are unavailable or delayed (HS2-4Q7CMM). Registry
changes retire the prior generation's sample, and every host read checks that the binding still
resolves to the same physical directory.
A configured profile without verified readings is unavailable. An unbound alias disappears from
the snapshot. A disappeared or replaced directory is unavailable until the registry proves it
again. A disconnected Codex observer's last verified measurements are stale until a new connection
establishes the account context. Profile aliases represent native credential slots, and the
provider's typed account-change events and freshness expiry cover changes in those slots.
The snapshot carries aliases and sanitized numeric measurements only.

API-key throughput and billing are separate optional sections (HS2-CAJY7Q,
[above](#api-billing-on-the-host)).

A tool whose manifest declares `subscription = "session_status_line"` (Claude Code) has a
**session-scoped** reading instead (HS2-6Q98HJ). Its windows come from the newest status-line
observation, by observation time, of any live terminal bound to that tool's session
(HS2-B93V1H); a report without `rate_limits`, such as one before Claude's first response,
leaves another session's windows in place. The reading carries `scope: "session"` and the
account label `session` for an ordinary session without verified profile provenance. It never
replaces an account reading of the same tool. An explicitly launched named Claude profile is
separate (HS2-62M866). A bounded `claude auth status` check must establish the named canonical
configuration directory before launch. The PTY owner retains a digest of the launch proof and
binding generation, surviving server reattachment, and the opt-in status-line wrapper supplies
the proof only for that directory. A matching live terminal/session can contribute its newest
subscription windows to the named profile's host reading. The current registry generation is
rechecked at snapshot time. Missing or unverified native launch proof leaves the report
terminal-local. A report from a different launch is refused. A replacement or unbound profile
cannot inherit its earlier terminal's readings. Only the allowance windows are carried: context, spend,
terminal and native session identifiers stay with the terminal. With no bound session that has
reported, the reading is `unavailable` with no windows, never zero. A session reporting
windows, and a rebind, unbind or terminal end that forgets them, each emit `provider_usage`
with the tool's id; the observation ages like any other.

The project sidebar's Host Stats page shows this snapshot under **AI Allowances**, after
Resources (HS2-DWH09K). The maintainer placed the detail on Host Stats, not on the Project page.
The page's host header already names the host, local or remote, so the readout adds no host line.
A remote tab reads its own server's snapshot.

- Each account is its own framed card, as each drive is under Storage, so providers stay apart
  (HS2-SV0JQ9). The card is a region named like its first line, a strong line with the provider
  ("Codex", "Claude Code") and, for an account other than the default, its name ("Claude Code ·
  work"). A session-scoped reading is named "Claude Code · latest session", never as an account,
  and reads "Not reported" until a bound session reports (HS2-6Q98HJ). There is no shared frame around the cards. The card's content sits on the same left
  and right text edges as the Storage, Resources and Network cards: the Kerf `ContentItem` owns
  the inset, and the rows inside add none of their own (HS2-MW1QXE).
- Each window with a percent is a compact Kerf `ProgressBar`, shortest window first, with the
  percent left beside it ("62% left") at one fixed width, the width of "100% left", so every bar
  ends at the same place and never moves as the percent changes (HS2-Q41CVA). Under the bar, one
  row names the window at the start ("5h", "Weekly") and its reset, quiet and right-aligned,
  sentence style ("Resets 3:40 PM", "Limit until Thu" at 0%). The bar's accessible name is the
  window and its reset ("Weekly · limit until Thu"), and it announces the percent left. The tone
  is brand, warning under 25%, and danger at 0%. Every provider's windows use this layout.
- Every provider names its windows the same way (HS2-3JR4KA): a window without a duration that
  the provider names by period (Antigravity's `weekly`) reads like its duration, "Weekly", as
  Codex's 10080-minute window does. Other provider window and bucket ids keep their spelling.
- An Antigravity bucket that reports no window has no period to name (the server keys it
  `reported`, which is not a name). Its row shows only its reset, right-aligned: "Resets Dec 16",
  "Limit until Thu" at 0%, "As of 1:05 PM" when stale (HS2-BQCQ7V), and its bar is named the same.
  When bucket ids are shown, the bucket id is the window's name in its own spelling ("a-pro"); with
  no reset either, the bar is named "Allowance".
- A stale window keeps its bar and reads "As of <time>" instead of its reset. When several
  buckets report, each window's name starts with its bucket id ("a-pro · 5h").
- A reading without a percent is a quiet value on the account's line: "Unavailable", "Not
  reported", or a credit balance.
- A credit balance reads as an integer: "3785 credits" for the server's "3785.3323310000"
  (HS2-QFJDCA). An integer of more than 5 digits is scaled by the largest of K, M, B and T that
  leaves at least 1 in front: "123K credits", "1M credits"; one that rounds to 1000 of a suffix
  reads as the next ("999999" reads "1M"). A balance that is not a number shows as sent.
- A provider that does not support usage reading gets no card of its own (HS2-1QZ8BK). One quiet
  footer under the last card, outside it, names every such provider once, joined naturally: "Not
  supported: Opencode", "Not supported: Claude Code and Opencode", "Not supported: Claude Code,
  Opencode, and Grok". With none there is no footer. When every account is unsupported, the section shows only
  the footer.
- Before the first read, the section reads "Reading AI allowances". With no accounts it reads
  "No AI allowance readings", and after a failed first read "AI allowances unavailable".

The client reads the snapshot once per server, then again only for a `provider_usage` event or a
stream resync, as it does host health. Resizing and the passing time read nothing. Claude Code's windows reach this readout through the host snapshot's session-scoped or verified
named-profile reading (HS2-6Q98HJ, HS2-62M866). The client uses the same host resource for every
alias.

### Claude Code session usage

Claude Code can publish status-line observations for the exact live Hot Sheet terminal
(HS2-B93V1H). Configure the optional wrapper in the same settings scope as your existing
status line. Keep its other fields, such as padding, and pass its existing executable and
arguments after `--`:

```json
{
  "statusLine": {
    "type": "command",
    "command": "hotsheet-cli claude-status-line -- existing-status-line"
  }
}
```

For an existing inline shell command, pass your shell and that command as its arguments.
Use `hotsheet-cli claude-status-line` for a silent status line. The wrapper passes through
the existing command's stdin, stdout, stderr and exit code. Outside a bound Hot Sheet
terminal it just runs the configured command. The shared launcher clears inherited Git
repository selectors and build pins before starting that command (HS2-HG05B7).
Hot Sheet makes no changes to Claude settings.
Managed policy still selects the effective status line. If it selects a different command,
Hot Sheet has no reading.

`GET /terminals/{id}/provider-usage` uses the live terminal's authentication and returns its
latest numeric observation, initially null. The wrapper uses the terminal's existing
machine-local route and bearer, without redirecting the request. The server accepts a report
only from the local bearer and only for the exact registered native session. The native
session ID is used for binding and stays out of the snapshot and live event. The change stream's `terminal_provider_usage` event carries the Hot Sheet terminal ID so a reader
can refresh that resource. Context stays with the terminal. The newest ordinary bound session's
allowance windows reach the host-wide route as a session-scoped reading (HS2-6Q98HJ). A terminal
opened with `hotsheet-cli terminal open --tool claude --native-auth-profile <alias>` may instead
report to its verified native profile (HS2-62M866). After a host restart, a still-live terminal's
session must report its binding again before reports are accepted. The profile's opted-in status
line must be configured in the effective Claude settings. Hot Sheet does not read credential files
or install the wrapper automatically. An undetected same-mode sign-in change is bounded by the
native session lifecycle and measurement freshness. Profile aliases identify native credential slots.
See the [Claude CLI reference](https://code.claude.com/docs/en/cli-reference).

A driven Codex App Server connection reports its conversation context through the typed
`thread/tokenUsage/updated` notification (HS2-6ZBZ9V): `last.totalTokens` is the current
context, the optional `modelContextWindow` its ceiling, and `total` the session's usage. The
turn's last reading is kept per connection and read through
`GET /checkouts/{reference}/drive/connections/{id}/provider-usage`, which returns the same
`SessionUsageSnapshot` with only `context` filled; `observation` is null before the first
reading. Percentages and other counters the provider does not report stay absent. The change
stream's `drive_provider_usage` event carries the connection ID so a reader refreshes without
polling, and native identifiers and raw counters stay out of the shared host and turn streams.
A connection of another checkout is not found, and closing the chat forgets its reading.

The driven chat shows this reading in its model-menu trigger, in the drawer's tab toolbar and
in the chat dialog's header (HS2-RH6AJ3). The client reads an open chat's connection once,
then again only on that connection's `drive_provider_usage` event, and after a stream outage
or overflow; it never polls.

- **Window reported.** A small ring replaces the trigger's brain icon. Its tone is brand, then
  warning at 80% and danger at 95% of the window. When the drawer is at least 720px wide, quiet
  text follows the model name: "· 38K / 272K".
- **No window reported.** The brain icon stays, and the text reads "· 38K context". No ring or
  percentage is shown.
- **No count, or an unavailable source.** The trigger is unchanged.
- **The menu** opens with a heading giving the exact reading, "Context 38,400 of 272,000
  tokens (14%)", then a divider above Provider.

Narrower drawers keep the ring and drop the text. The drawer's TabBar end zone never shrinks,
and Kerf's `onFitChange` reports cannot tell drawer bars apart (HS2-HPDX81), so the client
decides from the app-owned drawer width (`CONTEXT_TEXT_MIN_DRAWER_WIDTH` in
`clients/web/src/drive-context-reading.ts`). A chat that shows no model menu (a saved, read-only
chat) shows no reading.

A Codex session launched in a Hot Sheet terminal reports the same context reading from its
own rollout (HS2-1F2YAB). The existing per-session rollout watch reads `event_msg`
`token_count` records:

- `info.last_token_usage.total_tokens` becomes the context's `used_tokens`.
- `info.model_context_window` becomes its window, only when present and nonzero.

Nothing else in those records is read, and no percentage is inferred. A record without `info`
(rate limits only), a zero count, a record from before the session reported, and a rollout for
another session give no reading. The reading goes through the same exact-binding check as a
Claude status line: only the terminal's current `codex` binding to that native session, and
never older than the binding. `GET /terminals/{id}/provider-usage` serves it. A later record
of the same millisecond replaces the earlier one; an older record is ignored. Replacing or
ending the session clears it.

After a server restart, the watch restored for a terminal the broker kept alive keeps reporting
before Codex reports again (HS2-1BK0TS). With no live connection, the restored watch's exact
identity is the binding: the terminal, the native session and the persisted report time. It
takes readings for that session from that time on, and `GET /terminals/{id}/provider-usage`
serves them as `codex`. A live connection always takes precedence. If the same session reports
again, the reading is kept and later readings are bounded by the new report. Another session or
provider clears the reading and refuses the restored watch's late readings. Stopping a restored
watch with no live connection drops its reading.

Claude Code reports optional five-hour and seven-day subscription windows independently, along
with context size, percentages and token counters when available. Gateway spend stays separate
and preserves the reported USD estimate and limit, period and percentage. The dollar values can
be older than the percentage. Missing windows or context are absent. A previous reading becomes
stale at reset or after 15 minutes. A replaced or ended session leaves no cached reading.
The status line observes existing events without scheduling a turn. The typed headless
rejection stream remains the scheduler's signal for a rejected turn.

[Claude Code status-line data](https://code.claude.com/docs/en/statusline),
[Claude Code settings precedence](https://code.claude.com/docs/en/settings)

## Thresholds

Thresholds are machine-wide settings in `${HOTSHEET_HOME}/settings.json`, and each has a default.
Use either interface:

- REST: `GET`/`PUT /host-health/thresholds`. The response holds `defaults`, `configured`, and
  `effective`. A `null` or missing field clears that threshold back to its default; an unknown
  name or an out-of-range value returns 422.
- Headless: `hotsheet-cli settings set host_health.<name> <n>`. The scope defaults to `global`, a
  project scope is refused, and the value is range-checked. Unreadable or out-of-range stored
  values fall back to the default.

The next sample applies a change.

| Setting (`host_health.` prefix)    | Default | Range        | Meaning                                           |
| ---------------------------------- | ------- | ------------ | ------------------------------------------------- |
| `sample_seconds`                   | 60      | 10 to 3600   | Server-local sampling cadence                     |
| `disk_warning_free_gib`            | 20      | 0 to 100000  | Warning below this many GiB free                  |
| `disk_critical_free_gib`           | 5       | 0 to 100000  | Critical below this many GiB free (checked first) |
| `disk_warning_hours_to_full`       | 24      | 0 to 8760    | Warning when projected full sooner (0 disables)   |
| `disk_critical_hours_to_full`      | 2       | 0 to 8760    | Critical when projected full sooner (0 disables)  |
| `swap_warning_growth_mib_per_hour` | 1024    | 0 to 1048576 | Warning at this swap growth (0 disables)          |
| `cpu_warning_percent`              | 90      | 1 to 100     | Busy line for sustained CPU                       |
| `cpu_sustain_minutes`              | 10      | 1 to 1440    | How long CPU must stay busy                       |
| `battery_critical_percent`         | 20      | 0 to 100     | Critical at or below this charge on battery       |

## Code

- `crates/hotsheet-ticketing/src/host_health.rs`: threshold keys, defaults, ranges, validation.
- `crates/hotsheet-server/src/host_health/`:
  - `mod.rs`: the evaluator, hysteresis, the sampler task, and `AppState::spawn_host_health_sampler`.
  - `source.rs`: the injected `HostSource`, platform readers, and pure parsers.
  - `routes.rs`: the routes.
  - `disk_growth.rs`: the largest growing directory's discovery, budgeted walk, growth tracker and
    background job (HS2-KK02QB); `disk_growth_tests.rs` tests it.
  - `tests.rs`: the tests.
- `crates/hotsheet-cli/src/dispatch/setup.rs`: machine-wide validation for `settings set`.
- `crates/hotsheet-server/src/host_health/live_cpu.rs`: the live CPU feed and its long poll (HS2-CPFBWP).
- `crates/hotsheet-server/src/host_health/capacity.rs`: on-demand capacity readings and their shared
  reading (HS2-J8PRTV); its readers and parsers are in `source.rs`.
- `crates/hotsheet-server/src/host_health/capabilities.rs`: machine capabilities, their platform
  readers, version probes and pure parsers (HS2-ZY4Z4G).
- `clients/web/src/host-health.ts` and `clients/web/src/host-health-resource.ts`: the client
  contract and resource; `clients/web/src/host-cpu-feed.ts`: the live CPU long-poll loop.

## Tests

Test processes never sample the machine they run on. Each runner sets
`HOTSHEET_HOST_HEALTH_SAMPLER=off`, the same way it sets `HOTSHEET_AI_TOOL_PROBES`:

- `.cargo/config.toml` for every cargo and nextest process.
- `clients/web/scripts/test-ai-tool-isolation.mjs`, called by the Playwright and Vitest configs.
- `migrator/test/isolated-home.mjs` for the migrator suite.

A spawned server therefore never emits host-dependent events into a fixture's change stream.
Unit and route tests drive the sampler through an injected `HostSource`, and capacity readings
through an injected `CapacitySource` (`capacity_tests.rs`). One capacity test reads the real host
on macOS and Linux to prove the readers work; it reads numbers only.
