# openbsd-network-performance-exporter

Prometheus exporter for OpenBSD network-stack diagnostics: per-queue transmit
and receive statistics, NIC hardware counters, interrupts, per-core CPU,
interfaces, network memory (mbufs and pools), pf counters that pf_exporter does
not provide, and syslog network events. It also includes a detector for
persistent TX queue stalls that writes a local diagnostic bundle when one
occurs.

All data comes from native kernel interfaces (sysctl, kstat ioctls, pf
ioctls, the routing socket). The exporter runs no external commands except
when it writes a diagnostic bundle.

## How it collects

| Group | Interval | Sources |
|---|---|---|
| fast | 5s (`--fast-interval`) | kstat (txq, rxq, `<drv>-txq`, `<drv>-rxq`, `<drv>-stats`), kern.intrcnt, iflist + SIOCGIFMEDIA/SIOCGIFXFLAGS, kern.cpustats, loadavg/boottime/version |
| slow | 15s (`--slow-interval`) | pf DIOCGETSTATUS/DIOCGETLIMIT, KERN_MBSTAT, KERN_POOL |
| logwatch | 5s | tails `/var/log/messages` |
| ifwatch | event-driven | routing socket RTM_IFINFO |

Collection runs on a fixed schedule in background threads. HTTP scrapes
return the latest snapshot, so scrape timing does not affect sampling and
the stall detector runs even when nothing is scraping. Queue kstats are read
first in each cycle, with interrupts right after, so the two stay close in
time. Each collector runs independently. A failing collector drops its own
metrics and sets `openbsd_net_exporter_collector_up{collector}` to 0. The others
keep working.

Measured cost on bermuda (i5-3570, 2× ix, 11 interfaces): about 25 ms of CPU
per 5s fast cycle, most of it in the SIOCGIFMEDIA ioctls.

### Privileges

The daemon runs as `_network_performance_exporter`. `/dev/kstat` (0640 root:wheel) and
`/dev/pf` (0600) are opened **read-only by rc.d as root** and inherited as fds
3 and 4 (`--kstat-fd 3 --pf-fd 4`). This is the same approach pf_exporter
uses. Both descriptors are close-on-exec. kstat ioctls and the pf
`DIOCGETSTATUS`/`DIOCGETLIMIT` ioctls are allowed on read-only descriptors.
Everything else (sysctl, the routing socket, SIOCGIFMEDIA, `/var/log/messages`)
works without privilege.

## Metrics

Labels: `interface` is the ifnet name (`ix0`). `queue` is the kstat unit, which
is the ring/queue index. ifq/ifiq, NIC per-queue, and interrupt metrics
use the same `interface`/`queue` values, so you can join them in PromQL. All
counters are raw cumulative kernel values. Prometheus `rate()`/`increase()`
handle resets from reboots, interface re-initialization, and 32-bit
wraparound. The exporter never converts counters to rates itself.

### Queues (kstat) — highest priority

Metric names are built from the kernel's kstat keys. Any driver that exports
the same kstat shapes is supported without code changes (generic ifq queues
on every interface; `<drv>-txq`/`-rxq`/`-stats` for drivers that have them).

| Metric | Type | Labels | Source |
|---|---|---|---|
| `openbsd_net_ifq_tx_packets_total`, `_bytes_total`, `_qdrops_total`, `_errors_total` | counter | interface, queue | `<if>:0:txq:<q>` (ifq.c). packets/bytes count at **enqueue** (accepted into the queue); rejected packets count as qdrops |
| `openbsd_net_ifq_tx_qlen`, `openbsd_net_ifq_tx_maxqlen` | gauge (packets) | interface, queue | txq |
| `openbsd_net_ifq_tx_oactive` | gauge 0/1 | interface, queue | txq (BOOL) |
| `openbsd_net_ifq_tx_oactives_total` | counter (kernel COUNTER32) | interface, queue | txq |
| `openbsd_net_ifq_rx_{packets,bytes,fdrops,qdrops,errors,enqueues,dequeues}_total` | counter | interface, queue | `<if>:0:rxq:<q>` (ifiq) |
| `openbsd_net_ifq_rx_qlen` | gauge | interface, queue | rxq |
| `openbsd_net_nic_txq_{packets,bytes}_total` | counter | interface, queue, driver | `<if>:0:ix-txq:<q>`: NIC per-queue hardware registers QPTC/QBTC, accumulated by ix every 1s (packets actually transmitted) |
| `openbsd_net_nic_rxq_{packets,bytes,qdrops}_total` | counter | interface, queue, driver | `<if>:0:ix-rxq:<q>` |
| `openbsd_net_nic_hw_stat_total` | counter | interface, driver, stat, unit | `<if>:0:ix-stats:0` (every key) |
| `openbsd_net_nic_hw_value` | gauge | interface, driver, stat, unit | non-counter keys in `<drv>-stats` |

`stat` is the sanitized kstat key (`crc errs` becomes `crc_errs`,
`rx 1024-maxB` becomes `rx_1024_maxb`). `unit` is `packets`, `bytes`, or
`none`. Both labels are needed because ix-stats reuses keys with different
units (for example, `tx good` exists in packets and in bytes).

em(4) labels two counters `rx align errs`. The second is the symbol-error
slot, which is exported as `stat="rx_symbol_errs"`. The driver never reads
that register, so it stays 0.

### Interrupts

| Metric | Type | Labels | Source |
|---|---|---|---|
| `openbsd_net_intr_total` | counter | source, irq, device, interface, queue | kern.intrcnt (cnt/name/vector) |

`source` is the vmstat -i name without the `irqN/` prefix (`ix0:2`).
`queue` is set for per-queue MSI-X vectors and empty for the link vector.
`interface` is set only for network interfaces. One MSI-X vector serves both
RX and TX completion on a queue pair, so continued interrupts on a queue do
not prove that TX completion is running.

### CPU and system

| Metric | Type | Labels | Source / units |
|---|---|---|---|
| `openbsd_net_cpu_seconds_total` | counter | cpu, mode (user, nice, system, spin, interrupt, idle) | kern.cpustats.N; **ticks ÷ stathz → seconds** |
| `openbsd_net_cpu_online` | gauge | cpu | CPUSTATS_ONLINE flag |
| `openbsd_net_cpu_stathz` | gauge | | kern.clockrate (conversion factor) |
| `openbsd_net_system_load_average` | gauge | period | vm.loadavg (fixpt ÷ fscale) |
| `openbsd_net_system_boot_time_seconds`, `openbsd_net_system_uptime_seconds` | gauge | | kern.boottime |
| `openbsd_net_system_kernel_info` | gauge = 1 | release, config, build, build_date, version | kern.osrelease, kern.version |
| `openbsd_net_system_cpus` | gauge | kind (configured, found, online) | hw.ncpu, hw.ncpufound, hw.ncpuonline |

System-wide CPU is `avg by (mode)` over the per-CPU series.

### Interfaces

One sample per interface from `net.route.0.0.iflist` RTM_IFINFO messages.
Address entries are ignored, so an interface with several addresses is not
duplicated.

| Metric | Type | Source |
|---|---|---|
| `openbsd_net_iface_{rx,tx}_{packets,bytes,errors,drops,multicast}_total`, `openbsd_net_iface_collisions_total`, `openbsd_net_iface_rx_noproto_total` | counter | if_data |
| `openbsd_net_iface_admin_up`, `openbsd_net_iface_running` | gauge | IFF_UP, IFF_RUNNING |
| `openbsd_net_iface_link_state` (raw), `openbsd_net_iface_link_up` | gauge | ifi_link_state |
| `openbsd_net_iface_mtu_bytes`, `openbsd_net_iface_speed_bits_per_second` | gauge | ifi_mtu, ifi_baudrate |
| `openbsd_net_iface_lro_enabled` | gauge | IFXF_LRO via SIOCGIFXFLAGS (iflist leaves ifm_xflags zero) |
| `openbsd_net_iface_last_change_timestamp_seconds` | gauge | ifi_lastchange |
| `openbsd_net_iface_media_active`, `openbsd_net_iface_media_full_duplex` | gauge | SIOCGIFMEDIA |
| `openbsd_net_iface_flowcontrol_{rx,tx}_pause` | gauge | IFM_ETH_RXPAUSE / IFM_ETH_TXPAUSE in active media |
| `openbsd_net_iface_link_transitions_total`, `openbsd_net_iface_running_transitions_total` | counter | routing socket RTM_IFINFO, counted by the exporter. Running transitions catch `ifconfig down/up`, not driver-internal resets: ix's watchdog clears and restores IFF_RUNNING inside one task, before the routing message is sent. Use the `reset` log category for those. |
| `openbsd_net_iface_last_transition_timestamp_seconds` | gauge | time the routing message was received |
| `openbsd_net_iface_watch_overflows_total` | counter | routing socket ENOBUFS (state is resynced) |

### Network memory (mbufs and pools)

Read from the `kern.mbstat` and `kern.pool` sysctls, the same kernel data
`netstat -m` reports. The exporter does not run `netstat`.

| Metric | Type | Labels | Source |
|---|---|---|---|
| `openbsd_net_mbufs_in_use` | gauge | | sum of mbstat.m_mtypes, excluding free (the count `netstat -m` shows) |
| `openbsd_net_mbuf_type_in_use` | gauge | type | mbstat.m_mtypes[MT_*] |
| `openbsd_net_mbuf_drops_total` (denied), `openbsd_net_mbuf_wait_total` (delayed), `openbsd_net_mbuf_drain_total` | counter | | mbstat |
| `openbsd_net_mbuf_{defrag,prepend,pullup,pulldown}_alloc_total`, `openbsd_net_mbuf_{pullup,pulldown}_copy_total` | counter | | mbstat |
| `openbsd_net_mbuf_pool_in_use`, `_peak_items`, `_hardlimit`, `_pages`, `_memory_bytes`, `_items_per_page`, `_hiwat` (pages) | gauge | pool, size | kinfo_pool (mbufpl, mcl*) |
| `openbsd_net_mbuf_pool_gets_total`, `_puts_total`, `_alloc_failures_total` | counter | pool[, size] | kinfo_pool |
| `openbsd_net_mbuf_network_memory_bytes` | gauge | kind (current, peak, max) | computed as `netstat -m` does, from kinfo_pool; max = kern.maxclusters × MCLBYTES |

### pf

pf_exporter already exports `pf_state_total` and
`pf_state_{searches,inserts,removals}_total`. This exporter does not duplicate
them. It adds:

| Metric | Type | Labels | Source |
|---|---|---|---|
| `openbsd_net_pf_reason_total` | counter | reason (match, memory, congestion, state-insert, state-limit, …) | pf_status.counters |
| `openbsd_net_pf_limit_counter_total` | counter | counter | pf_status.lcounters |
| `openbsd_net_pf_src_node_ops_total`, `openbsd_net_pf_fragment_ops_total` | counter | op | scounters, ncounters |
| `openbsd_net_pf_limit` | gauge | limit (states, src-nodes, frags, tables, table-entries, pktdelay-pkts, anchors) | DIOCGETLIMIT (`pfctl -sm`) |
| `openbsd_net_pf_states_halfopen`, `_src_nodes`, `_fragments`, `_syncookies_active`, `_running` | gauge | | pf_status |

### Syslog events

| Metric | Type | Labels |
|---|---|---|
| `openbsd_net_log_events_total` | counter | category, interface |
| `openbsd_net_log_event_last_timestamp_seconds` | gauge | category, interface (original syslog time) |

This is a fallback for driver events the kernel prints but never counts.
ix's watchdog, for example, logs "Watchdog timeout -- resetting" and
reinitializes the card without incrementing any counter, so the message
buffer is the only record. Events with real kernel counters are not matched
here: link changes come from the routing socket
(`openbsd_net_iface_link_transitions_total`), and mbuf/ENOBUFS drops from
`openbsd_net_mbuf_drops_total`, `openbsd_net_mbuf_pool_alloc_failures_total`
and `openbsd_net_ifq_tx_qdrops_total`.

Categories, from kernel (`/bsd`) lines only: `watchdog`, `reset`,
`driver_error`. Matching is by keyword, so a driver with different wording
is missed. Message text never becomes a label. `interface` is set only when the message starts with an existing
device name. The full text stays in syslog. Counting starts at exporter start
(the file is tailed from its end), and newsyslog rotation is followed.

### Stall detector

| Metric | Type | Labels |
|---|---|---|
| `openbsd_net_txq_stall_active` | gauge 0/1 | interface, queue |
| `openbsd_net_txq_stall_duration_seconds` | gauge | interface, queue |
| `openbsd_net_txq_stall_candidate_seconds` | gauge | interface, queue |
| `openbsd_net_txq_stall_incidents_total` | counter | interface, queue |
| `openbsd_net_txq_stall_last_duration_seconds` | gauge | interface, queue |
| `openbsd_net_txq_stall_last_onset_timestamp_seconds` | gauge | interface, queue |

A queue is flagged as stalled when all of the following hold continuously for
`--stall-hold` seconds (default 45):

- `qlen >= maxqlen` (and `maxqlen > 0`)
- the NIC's per-queue TX counter (ix: QPTC) does not advance (skipped if the driver has no `<drv>-txq` kstat)
- the ifq TX packet counter does not advance

In addition, `qdrops` must increase over that window. `oactive` is recorded
but not required.

The detector does not report a false stall when:

- **Samples are missing.** A gap longer than max(3 × fast interval, 15s)
  restarts the observation window.
- **Counters reset or the queue is recreated.** If any counter decreases or
  the kstat id changes, the window restarts. If a stall was active, it ends
  with reason `counter reset`.

The stall duration is measured from the last sample that showed progress.
Each incident produces one onset. When progress resumes the detector logs a
recovery and rearms. Onsets and recoveries go to syslog (`daemon.info`, tag
`network_performance_exporter`).

### Diagnostic bundles

When `--diag-dir` is set, each stall onset writes
`<dir>/stall-<UTC>-<iface>q<queue>/` (directory 0700, files 0600):

- `trigger.txt`: detector state (last-progress time, qlen/maxqlen, oactive, qdrops in the window)
- output of `date`, `sysctl kern.version`, `uptime`, `dmesg`, `ifconfig -a`, `vmstat -i`, `netstat -m`, `netstat -s`, `netstat -idn`
- `kstat-all.txt`: every kstat record in kstat(1) format. The exporter reads it through its own descriptor, because kstat(1) needs privileges the daemon does not have.
- `messages-tail.txt`: the last 64 KiB of `/var/log/messages`
- `snap-t0.txt`, `snap-t5.txt`, `snap-t10.txt`: queue kstats and interrupt counts at +0, +5, and +10 seconds, to show whether counters still advance

Other behavior:

- **Rate limit.** One capture per incident, plus `--diag-cooldown` (default
  300s) so queues that stall together share one bundle.
- **Retention.** Bounded by `--diag-max-bundles` (default 50) and
  `--diag-max-mb` (default 512). The oldest bundles are pruned first.
- **No side effects.** Bundles stay on local disk and are never sent
  anywhere. The exporter never resets interfaces or changes kernel state.

To test the bundle writer without waiting for a stall:
`network_performance_exporter --diag-dir /tmp/diag-test --diag-capture-now`.

### Not available from supported kernel interfaces

- **Link-state transition counts.** The kernel only keeps `ifi_lastchange`.
  Transitions are counted by the exporter from routing-socket messages, so
  the count starts at 0 when the exporter starts.
- **Per-queue TX completion (descriptor cleanup) progress and ring
  head/tail.** ix does not export these. They appear only in the ix watchdog
  printf, which is captured under the `watchdog` log category and in dmesg.
- **A separate "PAUSE frames" counter.** ix reports XON/XOFF counts; those are
  the PAUSE frames (`openbsd_net_nic_hw_stat_total{stat=~".*x(on|off)"}`).

## Build (on the OpenBSD host)

```
pkg_add rust
cargo build --release
cargo test --release
```

## Install / upgrade

```
useradd -r 800..899 -d /var/empty -s /sbin/nologin _network_performance_exporter   # first install only
install -d -o _network_performance_exporter -g _network_performance_exporter -m 700 /var/db/network_performance_exporter
install -o root -g wheel -m 755 target/release/openbsd-network-performance-exporter /usr/local/sbin/network_performance_exporter
install -o root -g wheel -m 555 rc.d/network_performance_exporter /etc/rc.d/network_performance_exporter
rcctl set network_performance_exporter flags --listen 10.50.0.254:9108 --kstat-fd 3 --pf-fd 4 --diag-dir /var/db/network_performance_exporter
rcctl enable network_performance_exporter
rcctl restart network_performance_exporter
```

If you set custom flags, keep `--kstat-fd 3 --pf-fd 4`. The rc.d script
opens those descriptors.

Verify:

```
curl -s http://10.50.0.254:9108/metrics | grep collector_up
doas -u _network_performance_exporter /usr/local/sbin/network_performance_exporter --diag-dir /tmp/diag-test --diag-capture-now   # optional
```

## Retention recommendations (managed outside the exporter)

- **Prometheus:** scrape every 5s (`scrape_interval: 5s`, `scrape_timeout:
  4s`) with at least 30 days of retention. The cluster currently uses
  `retention: 31d`. 5s resolution adds roughly 1,500 series from bermuda.
- **Syslog, 90+ days:** the default newsyslog rotates `/var/log/messages` at
  300 KB with only 5 archives (a few days). For 90 days, rotate daily and
  keep 90 archives. In `/etc/newsyslog.conf`:

  ```
  /var/log/messages			644  90    *     $D0   Z
  /var/log/daemon				640  90    *     $D0   Z
  ```

  Alternatively, forward syslog to central storage.
- **Diagnostic bundles:** keep them longer by copying
  `/var/db/network_performance_exporter` off-box after each incident. Local retention is
  only bounded by `--diag-max-bundles`/`--diag-max-mb`.

## Example PromQL

```promql
# Queue occupancy as a fraction of capacity
openbsd_net_ifq_tx_qlen / openbsd_net_ifq_tx_maxqlen

# Which side stopped first: ifq enqueue vs NIC transmit, per queue
rate(openbsd_net_ifq_tx_packets_total[1m])
  - on(interface, queue) rate(openbsd_net_nic_txq_packets_total[1m])

# Is RX still flowing on the queues whose TX is stalled?
rate(openbsd_net_nic_rxq_packets_total[1m])
  and on(interface, queue) openbsd_net_txq_stall_active == 1

# Are that queue's MSI-X interrupts still firing?
rate(openbsd_net_intr_total{queue!=""}[1m])
  and on(interface, queue) openbsd_net_txq_stall_active == 1

# Exact last-progress time of each stall
openbsd_net_txq_stall_last_onset_timestamp_seconds > 0

# Per-core interrupt time
rate(openbsd_net_cpu_seconds_total{mode="interrupt"}[1m])

# Flow control activity before an incident
rate(openbsd_net_nic_hw_stat_total{stat=~".*x(on|off)"}[1m])
```

## Example alerting rules

```yaml
groups:
  - name: openbsd-network-performance
    rules:
      - alert: TxQueueStalled
        expr: openbsd_net_txq_stall_active == 1
        labels: {severity: critical}
        annotations:
          summary: "{{ $labels.instance }} {{ $labels.interface }} TX queue {{ $labels.queue }} stalled"
          description: "qlen at maxqlen, no TX progress, qdrops rising. Diagnostic bundle in /var/db/network_performance_exporter."
      - alert: TxQueueFullAndDropping
        # Earlier, looser warning (does not require driver counters to be flat)
        expr: (openbsd_net_ifq_tx_qlen >= openbsd_net_ifq_tx_maxqlen) and on(interface,queue) rate(openbsd_net_ifq_tx_qdrops_total[1m]) > 0
        for: 30s
        labels: {severity: warning}
      - alert: NetworkPerformanceExporterCollectorDown
        expr: openbsd_net_exporter_collector_up == 0
        for: 5m
        labels: {severity: warning}
      - alert: MbufAllocationFailures
        expr: rate(openbsd_net_mbuf_drops_total[5m]) > 0 or sum(rate(openbsd_net_mbuf_pool_alloc_failures_total[5m])) > 0
        labels: {severity: warning}
      - alert: NicWatchdogTimeout
        expr: increase(openbsd_net_log_events_total{category="watchdog"}[5m]) > 0
        labels: {severity: warning}
```

## Grafana

The "OpenBSD Firewall Performance" dashboard (uid `openbsd-fw-perf`) is
generated by `grafana/gen_dashboard.py`. The generated JSON is in
`grafana/openbsd-firewall-performance.json`. To deploy it as a
grafana-operator CR:

```
python3 grafana/gen_dashboard.py --cr > ~/kube/observability/grafana/operator/dashboards/openbsd-firewall-performance.yaml
```

Features:

- **Selectors:** `$instance`, `$interface`, and `$queue`.
- **Shared crosshair** across all panels.
- **Annotations** for stall onsets, link/reset/log events, and reboots, so
  you can line up the exact moment a queue stops with everything else on the
  dashboard.
