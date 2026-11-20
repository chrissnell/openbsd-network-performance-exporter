# openbsd-netstat-exporter

Prometheus exporter for OpenBSD mbuf and pool statistics (the data behind `netstat -m`).

## Metrics

- `netstat_mbuf_drops_total` — kernel mbuf allocation failures
- `netstat_mbuf_wait_total` — times the allocator waited
- `netstat_mbuf_drain_total` — protocol drains
- `netstat_mbuf_defrag_alloc_total` — m_defrag allocations
- `netstat_mbuf_pullup_alloc_total` — m_pullup allocations
- `netstat_mbuf_pool_in_use{pool,size}` — current items per mbuf pool
- `netstat_mbuf_pool_hiwat{pool,size}` — peak pages per pool
- `netstat_mbuf_pool_alloc_failures_total{pool}` — failed alloc requests
- `netstat_exporter_up` — 1 if all sources read OK, 0 otherwise

## Build (on target OpenBSD host)

```
pkg_add rust
cargo build --release
install -o root -g wheel -m 755 target/release/openbsd-netstat-exporter /usr/local/sbin/netstat_exporter
```

## Install service

```
useradd -r 800..899 -d /var/empty -s /sbin/nologin _netstat_exporter
install -o root -g wheel -m 755 rc.d/netstat_exporter /etc/rc.d/netstat_exporter
rcctl enable netstat_exporter
rcctl start netstat_exporter
```

## Verify

```
curl -s http://127.0.0.1:9108/metrics | head
```

## Prometheus scrape

```yaml
- job_name: bermuda-netstat
  scrape_interval: 30s
  static_configs:
    - targets: ["10.50.0.254:9108"]
      labels:
        instance: bermuda
        role: firewall
```

The exporter binds to `127.0.0.1` by default. For remote scrape, set
`netstat_exporter_flags="--listen 10.50.0.254:9108"` in `/etc/rc.conf.local`
and add a pf rule restricting access to your LAN.
