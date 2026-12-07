# openbsd-network-performance-exporter Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A small Rust Prometheus exporter that reads the sysctls behind `netstat -m` (KERN_MBSTAT and KERN_POOL) on OpenBSD and exposes them on an HTTP endpoint so Prometheus can scrape mbuf/cluster-pool stats from bermuda.

**Architecture:** Single static binary, no config file (CLI flags only). Reads kernel state directly via `libc::sysctl(2)` — `KERN_MBSTAT` for the summary struct and `KERN_POOL` iteration for the per-size cluster pools. Serves Prometheus text-format metrics on `127.0.0.1:9108` via `tiny_http` (no async runtime). Developed on macOS workstation under `~/dev/openbsd-network-performance-exporter`; built on the target OpenBSD host (bermuda) because Rust's `x86_64-unknown-openbsd` target is Tier 3 and cross-compiling from macOS is more trouble than it's worth. OpenBSD-specific code is gated with `#[cfg(target_os = "openbsd")]` so `cargo check` still runs locally.

**Tech Stack:**
- Rust (stable; bermuda has `rust-1.99.1p0` from `pkg_add`)
- `libc` crate — `sysctl(2)` + C integer types
- `tiny_http` — tiny blocking HTTP server, no tokio
- No logging framework; `eprintln!` for errors
- rc.d script for service management

---

## File Structure

```
openbsd-network-performance-exporter/
├── Cargo.toml
├── PLAN.md                         (this file)
├── README.md                       (build/deploy/scrape instructions)
├── rc.d/network_performance_exporter           (OpenBSD rc.d script)
├── src/
│   ├── main.rs                     (CLI parsing, HTTP server, request handler)
│   ├── sysctl.rs                   (safe wrapper over libc::sysctl)
│   ├── mbstat.rs                   (KERN_MBSTAT reader + metric conversion)
│   ├── pool.rs                     (KERN_POOL enumeration + cluster-pool filter)
│   └── metrics.rs                  (Metric struct, Prometheus text formatter)
└── tests/
    └── format.rs                   (end-to-end render tests with fixtures)
```

Each file has one responsibility: `sysctl.rs` is the only place that calls `libc::sysctl`; `mbstat.rs` and `pool.rs` depend on `sysctl.rs` and produce `Vec<Metric>`; `metrics.rs` is pure data + rendering; `main.rs` wires it all together.

---

## Design Decisions

- **No async.** One blocking `tiny_http` request handler is enough — Prometheus scrapes once every 15–30s.
- **MIB constants and structs are hand-defined.** `libc`'s OpenBSD module doesn't expose `KERN_MBSTAT`, `KERN_POOL`, `struct mbstat`, or `struct kinfo_pool`. Hand-roll them with `#[repr(C)]`. Verified against `/usr/include/sys/mbuf.h` and `/usr/include/sys/pool.h` on OpenBSD 8.0.
- **Fail-soft.** If `mbstat` read fails but `pool` enumeration succeeds, emit what you have plus a `openbsd_net_exporter_source_up{source="mbstat"} 0` gauge. Prometheus can alert on source-down separately.
- **Pool filter.** Expose only pools whose name starts with `mbufpl`, `mcl`, or equals `mbuf` — i.e., mbuf-related pools. Everything else (vnodes, pmap, etc.) is kernel internal noise.
- **No log tail in v1.** The dhcpleased `No buffer space available` log signal is interesting but orthogonal — add in a follow-up PR if useful. Keeps v1 focused and testable.
- **Listen address `127.0.0.1:9108` by default.** Prometheus scrape will come over the wg tunnel or via SSH tunnel — not exposed on the LAN unless the operator overrides with `--listen`. Safer default.
- **No `clap`.** Two CLI flags only — hand-parse `env::args()` to keep deps minimal.

---

## Task 1: Project scaffold

**Files:**
- Create: `/Users/cjs/dev/openbsd-network-performance-exporter/Cargo.toml`
- Create: `/Users/cjs/dev/openbsd-network-performance-exporter/src/main.rs`
- Create: `/Users/cjs/dev/openbsd-network-performance-exporter/.gitignore`

- [ ] **Step 1: Create Cargo.toml**

```toml
[package]
name = "openbsd-network-performance-exporter"
version = "0.1.0"
edition = "2021"

[dependencies]
libc = "0.2"
tiny_http = "0.12"

[profile.release]
lto = true
strip = true
codegen-units = 1
opt-level = "z"
```

- [ ] **Step 2: Create src/main.rs stub**

```rust
fn main() {
    println!("openbsd-network-performance-exporter stub");
}
```

- [ ] **Step 3: Create .gitignore**

```
/target
Cargo.lock
*.swp
```

- [ ] **Step 4: git init + first commit**

```bash
cd /Users/cjs/dev/openbsd-network-performance-exporter
git init
git add .
git commit -m "scaffold: Cargo.toml, main.rs stub, .gitignore"
```

- [ ] **Step 5: Verify local build**

Run: `cargo check`
Expected: compiles with no errors (prints "stub" if run).

---

## Task 2: Metric type and Prometheus formatter

**Files:**
- Create: `src/metrics.rs`
- Modify: `src/main.rs` (add `mod metrics;`)
- Create: `tests/format.rs`

- [ ] **Step 1: Write the failing test**

Create `tests/format.rs`:

```rust
use openbsd_network_performance_exporter::metrics::{Metric, MetricKind, render};

#[test]
fn renders_gauge_with_labels() {
    let metrics = vec![
        Metric {
            name: "openbsd_net_mbuf_clusters_in_use".to_string(),
            help: "Current mbuf clusters allocated, by size".to_string(),
            kind: MetricKind::Gauge,
            samples: vec![
                (vec![("size".to_string(), "2048".to_string())], 42.0),
                (vec![("size".to_string(), "4096".to_string())], 357.0),
            ],
        },
    ];
    let out = render(&metrics);
    assert!(out.contains("# HELP openbsd_net_mbuf_clusters_in_use Current mbuf clusters allocated, by size"));
    assert!(out.contains("# TYPE openbsd_net_mbuf_clusters_in_use gauge"));
    assert!(out.contains(r#"openbsd_net_mbuf_clusters_in_use{size="2048"} 42"#));
    assert!(out.contains(r#"openbsd_net_mbuf_clusters_in_use{size="4096"} 357"#));
}

#[test]
fn renders_counter_without_labels() {
    let metrics = vec![
        Metric {
            name: "openbsd_net_mbuf_drops_total".to_string(),
            help: "Times mbuf allocator failed".to_string(),
            kind: MetricKind::Counter,
            samples: vec![(vec![], 7.0)],
        },
    ];
    let out = render(&metrics);
    assert!(out.contains("# TYPE openbsd_net_mbuf_drops_total counter"));
    assert!(out.contains("openbsd_net_mbuf_drops_total 7"));
}
```

- [ ] **Step 2: Run the test — expect compile failure**

Run: `cargo test --test format`
Expected: FAIL — `openbsd_network_performance_exporter::metrics` does not exist.

- [ ] **Step 3: Implement src/metrics.rs**

```rust
pub enum MetricKind {
    Gauge,
    Counter,
}

pub struct Metric {
    pub name: String,
    pub help: String,
    pub kind: MetricKind,
    pub samples: Vec<(Vec<(String, String)>, f64)>,
}

pub fn render(metrics: &[Metric]) -> String {
    let mut out = String::new();
    for m in metrics {
        out.push_str(&format!("# HELP {} {}\n", m.name, m.help));
        let kind = match m.kind {
            MetricKind::Gauge => "gauge",
            MetricKind::Counter => "counter",
        };
        out.push_str(&format!("# TYPE {} {}\n", m.name, kind));
        for (labels, value) in &m.samples {
            if labels.is_empty() {
                out.push_str(&format!("{} {}\n", m.name, format_value(*value)));
            } else {
                let label_str: Vec<String> = labels
                    .iter()
                    .map(|(k, v)| format!(r#"{}="{}""#, k, escape_label(v)))
                    .collect();
                out.push_str(&format!(
                    "{}{{{}}} {}\n",
                    m.name,
                    label_str.join(","),
                    format_value(*value)
                ));
            }
        }
    }
    out
}

fn format_value(v: f64) -> String {
    if v.fract() == 0.0 && v.is_finite() && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{}", v)
    }
}

fn escape_label(s: &str) -> String {
    s.replace('\\', r"\\").replace('"', r#"\""#).replace('\n', r"\n")
}
```

- [ ] **Step 4: Create src/lib.rs so tests can import**

```rust
pub mod metrics;
```

- [ ] **Step 5: Wire into main.rs**

Replace `src/main.rs`:

```rust
use openbsd_network_performance_exporter::metrics;

fn main() {
    let _ = metrics::render(&[]);
    println!("openbsd-network-performance-exporter stub");
}
```

- [ ] **Step 6: Run tests**

Run: `cargo test --test format`
Expected: 2 tests pass.

- [ ] **Step 7: Commit**

```bash
git add Cargo.toml src/lib.rs src/main.rs src/metrics.rs tests/format.rs
git commit -m "metrics: Metric struct and Prometheus text renderer with tests"
```

---

## Task 3: sysctl wrapper (OpenBSD gated)

**Files:**
- Create: `src/sysctl.rs`
- Modify: `src/lib.rs`

- [ ] **Step 1: Implement src/sysctl.rs**

```rust
use libc::{c_int, c_void, size_t, sysctl};
use std::io;
use std::mem::{size_of, MaybeUninit};

/// Read a single fixed-size struct via sysctl.
///
/// `mib` is the sysctl name as an array of ints (e.g. `[CTL_KERN, KERN_MBSTAT]`).
#[cfg(target_os = "openbsd")]
pub fn read_struct<T>(mib: &[c_int]) -> io::Result<T> {
    let mut mib_mut = mib.to_vec();
    let mut out: MaybeUninit<T> = MaybeUninit::uninit();
    let mut len: size_t = size_of::<T>();
    let rc = unsafe {
        sysctl(
            mib_mut.as_mut_ptr(),
            mib.len() as u32,
            out.as_mut_ptr() as *mut c_void,
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    if len != size_of::<T>() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("sysctl returned {} bytes, expected {}", len, size_of::<T>()),
        ));
    }
    Ok(unsafe { out.assume_init() })
}

/// Read a null-terminated string (name of a pool, etc.) via sysctl.
#[cfg(target_os = "openbsd")]
pub fn read_string(mib: &[c_int], max_len: usize) -> io::Result<String> {
    let mut mib_mut = mib.to_vec();
    let mut buf = vec![0u8; max_len];
    let mut len: size_t = buf.len();
    let rc = unsafe {
        sysctl(
            mib_mut.as_mut_ptr(),
            mib.len() as u32,
            buf.as_mut_ptr() as *mut c_void,
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    buf.truncate(len);
    if let Some(&0) = buf.last() {
        buf.pop();
    }
    String::from_utf8(buf).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(not(target_os = "openbsd"))]
pub fn read_struct<T>(_mib: &[c_int]) -> io::Result<T> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "sysctl only supported on OpenBSD",
    ))
}

#[cfg(not(target_os = "openbsd"))]
pub fn read_string(_mib: &[c_int], _max_len: usize) -> io::Result<String> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "sysctl only supported on OpenBSD",
    ))
}
```

- [ ] **Step 2: Expose in src/lib.rs**

```rust
pub mod metrics;
pub mod sysctl;
```

- [ ] **Step 3: Build locally (macOS)**

Run: `cargo check`
Expected: compiles; stub `Unsupported` versions are picked on macOS.

- [ ] **Step 4: Commit**

```bash
git add src/sysctl.rs src/lib.rs
git commit -m "sysctl: safe wrapper over libc::sysctl, OpenBSD-gated"
```

---

## Task 4: KERN_MBSTAT reader

**Files:**
- Create: `src/mbstat.rs`
- Modify: `src/lib.rs`
- Modify: `tests/format.rs` (add a to_metrics test)

- [ ] **Step 1: Implement src/mbstat.rs**

```rust
use crate::metrics::{Metric, MetricKind};
use crate::sysctl;
use libc::c_int;
use std::io;

const CTL_KERN: c_int = 1;
const KERN_MBSTAT: c_int = 59;
/// MT_NTYPES from <sys/mbuf.h> on OpenBSD 8.0. If this drifts, metrics for
/// out-of-range types just stay zero — not a correctness bug.
const MT_NTYPES: usize = 20;

/// Verbatim layout of `struct mbstat` from <sys/mbuf.h>.
/// u_long is 64-bit on amd64 OpenBSD; use libc::c_ulong for portability.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Mbstat {
    pub m_drops: libc::c_ulong,
    pub m_wait: libc::c_ulong,
    pub m_drain: libc::c_ulong,
    pub m_mtypes: [libc::c_ulong; MT_NTYPES],
    pub m_defrag_alloc: libc::c_ulong,
    pub m_prepend_alloc: libc::c_ulong,
    pub m_pullup_alloc: libc::c_ulong,
    pub m_pullup_copy: libc::c_ulong,
    pub m_pulldown_alloc: libc::c_ulong,
    pub m_pulldown_copy: libc::c_ulong,
}

pub fn read() -> io::Result<Mbstat> {
    sysctl::read_struct::<Mbstat>(&[CTL_KERN, KERN_MBSTAT])
}

pub fn to_metrics(m: &Mbstat) -> Vec<Metric> {
    vec![
        Metric {
            name: "openbsd_net_mbuf_drops_total".to_string(),
            help: "Times the mbuf allocator failed to find space".to_string(),
            kind: MetricKind::Counter,
            samples: vec![(vec![], m.m_drops as f64)],
        },
        Metric {
            name: "openbsd_net_mbuf_wait_total".to_string(),
            help: "Times the mbuf allocator waited for space".to_string(),
            kind: MetricKind::Counter,
            samples: vec![(vec![], m.m_wait as f64)],
        },
        Metric {
            name: "openbsd_net_mbuf_drain_total".to_string(),
            help: "Times protocols were drained to reclaim mbufs".to_string(),
            kind: MetricKind::Counter,
            samples: vec![(vec![], m.m_drain as f64)],
        },
        Metric {
            name: "openbsd_net_mbuf_defrag_alloc_total".to_string(),
            help: "m_defrag allocations".to_string(),
            kind: MetricKind::Counter,
            samples: vec![(vec![], m.m_defrag_alloc as f64)],
        },
        Metric {
            name: "openbsd_net_mbuf_pullup_alloc_total".to_string(),
            help: "m_pullup allocations".to_string(),
            kind: MetricKind::Counter,
            samples: vec![(vec![], m.m_pullup_alloc as f64)],
        },
    ]
}
```

- [ ] **Step 2: Expose in src/lib.rs**

```rust
pub mod metrics;
pub mod mbstat;
pub mod sysctl;
```

- [ ] **Step 3: Add fixture test to tests/format.rs**

Append:

```rust
use openbsd_network_performance_exporter::mbstat::{to_metrics, Mbstat};

#[test]
fn mbstat_converts_to_metrics() {
    let fixture = Mbstat {
        m_drops: 5,
        m_wait: 0,
        m_drain: 0,
        m_mtypes: [0; 20],
        m_defrag_alloc: 2,
        m_prepend_alloc: 0,
        m_pullup_alloc: 1,
        m_pullup_copy: 0,
        m_pulldown_alloc: 0,
        m_pulldown_copy: 0,
    };
    let metrics = to_metrics(&fixture);
    let rendered = openbsd_network_performance_exporter::metrics::render(&metrics);
    assert!(rendered.contains("openbsd_net_mbuf_drops_total 5"));
    assert!(rendered.contains("openbsd_net_mbuf_defrag_alloc_total 2"));
    assert!(rendered.contains("openbsd_net_mbuf_pullup_alloc_total 1"));
}
```

- [ ] **Step 4: Run tests**

Run: `cargo test`
Expected: all format and mbstat conversion tests pass.

- [ ] **Step 5: Commit**

```bash
git add src/mbstat.rs src/lib.rs tests/format.rs
git commit -m "mbstat: KERN_MBSTAT reader and metric conversion"
```

---

## Task 5: KERN_POOL enumeration

**Files:**
- Create: `src/pool.rs`
- Modify: `src/lib.rs`
- Modify: `tests/format.rs`

- [ ] **Step 1: Implement src/pool.rs**

```rust
use crate::metrics::{Metric, MetricKind};
use crate::sysctl;
use libc::c_int;
use std::io;

const CTL_KERN: c_int = 1;
const KERN_POOL: c_int = 49;
const KERN_POOL_NPOOLS: c_int = 1;
const KERN_POOL_NAME: c_int = 2;
const KERN_POOL_POOL: c_int = 3;

/// Verbatim layout of `struct kinfo_pool` from <sys/pool.h>.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct KinfoPool {
    pub pr_size: libc::c_uint,
    pub pr_pgsize: libc::c_uint,
    pub pr_itemsperpage: libc::c_uint,
    pub pr_minpages: libc::c_uint,
    pub pr_maxpages: libc::c_uint,
    pub pr_hardlimit: libc::c_uint,
    pub pr_npages: libc::c_uint,
    pub pr_nout: libc::c_uint,
    pub pr_nitems: libc::c_uint,
    pub pr_nget: libc::c_ulong,
    pub pr_nput: libc::c_ulong,
    pub pr_nfail: libc::c_ulong,
    pub pr_npagealloc: libc::c_ulong,
    pub pr_npagefree: libc::c_ulong,
    pub pr_hiwat: libc::c_uint,
    pub pr_nidle: libc::c_ulong,
}

pub struct PoolInfo {
    pub name: String,
    pub info: KinfoPool,
}

pub fn enumerate() -> io::Result<Vec<PoolInfo>> {
    let npools: c_int = sysctl::read_struct(&[CTL_KERN, KERN_POOL, KERN_POOL_NPOOLS])?;
    let mut out = Vec::with_capacity(npools as usize);
    for i in 1..=npools {
        let name = sysctl::read_string(&[CTL_KERN, KERN_POOL, KERN_POOL_NAME, i], 32)?;
        let info: KinfoPool = sysctl::read_struct(&[CTL_KERN, KERN_POOL, KERN_POOL_POOL, i])?;
        out.push(PoolInfo { name, info });
    }
    Ok(out)
}

/// Keep only mbuf-related pools.
pub fn is_mbuf_pool(name: &str) -> bool {
    name == "mbufpl" || name.starts_with("mcl")
}

pub fn to_metrics(pools: &[PoolInfo]) -> Vec<Metric> {
    let filtered: Vec<&PoolInfo> = pools.iter().filter(|p| is_mbuf_pool(&p.name)).collect();

    let nout_samples: Vec<(Vec<(String, String)>, f64)> = filtered
        .iter()
        .map(|p| {
            (
                vec![
                    ("pool".to_string(), p.name.clone()),
                    ("size".to_string(), p.info.pr_size.to_string()),
                ],
                p.info.pr_nout as f64,
            )
        })
        .collect();

    let hiwat_samples: Vec<(Vec<(String, String)>, f64)> = filtered
        .iter()
        .map(|p| {
            (
                vec![
                    ("pool".to_string(), p.name.clone()),
                    ("size".to_string(), p.info.pr_size.to_string()),
                ],
                p.info.pr_hiwat as f64,
            )
        })
        .collect();

    let nfail_samples: Vec<(Vec<(String, String)>, f64)> = filtered
        .iter()
        .map(|p| {
            (
                vec![("pool".to_string(), p.name.clone())],
                p.info.pr_nfail as f64,
            )
        })
        .collect();

    vec![
        Metric {
            name: "openbsd_net_mbuf_pool_in_use".to_string(),
            help: "Current items allocated from this mbuf pool".to_string(),
            kind: MetricKind::Gauge,
            samples: nout_samples,
        },
        Metric {
            name: "openbsd_net_mbuf_pool_hiwat".to_string(),
            help: "Peak pages allocated for this mbuf pool".to_string(),
            kind: MetricKind::Gauge,
            samples: hiwat_samples,
        },
        Metric {
            name: "openbsd_net_mbuf_pool_alloc_failures_total".to_string(),
            help: "Failed allocation requests for this mbuf pool".to_string(),
            kind: MetricKind::Counter,
            samples: nfail_samples,
        },
    ]
}
```

- [ ] **Step 2: Expose in src/lib.rs**

```rust
pub mod metrics;
pub mod mbstat;
pub mod pool;
pub mod sysctl;
```

- [ ] **Step 3: Add fixture test to tests/format.rs**

Append:

```rust
use openbsd_network_performance_exporter::pool::{to_metrics as pool_to_metrics, KinfoPool, PoolInfo};

#[test]
fn pool_filter_and_metrics() {
    let pools = vec![
        PoolInfo {
            name: "mcl4k".to_string(),
            info: KinfoPool {
                pr_size: 4096,
                pr_nout: 357,
                pr_hiwat: 816,
                pr_nfail: 0,
                ..Default::default()
            },
        },
        PoolInfo {
            name: "vnodepl".to_string(), // should be filtered out
            info: KinfoPool::default(),
        },
    ];
    let metrics = pool_to_metrics(&pools);
    let rendered = openbsd_network_performance_exporter::metrics::render(&metrics);
    assert!(rendered.contains(r#"openbsd_net_mbuf_pool_in_use{pool="mcl4k",size="4096"} 357"#));
    assert!(!rendered.contains("vnodepl"));
}
```

- [ ] **Step 4: Run tests**

Run: `cargo test`
Expected: all tests pass.

- [ ] **Step 5: Commit**

```bash
git add src/pool.rs src/lib.rs tests/format.rs
git commit -m "pool: KERN_POOL enumeration, mbuf-pool filter, metric conversion"
```

---

## Task 6: HTTP server wiring in main.rs

**Files:**
- Modify: `src/main.rs`

- [ ] **Step 1: Replace src/main.rs**

```rust
use openbsd_network_performance_exporter::{mbstat, metrics, pool};
use std::io::Read;
use tiny_http::{Method, Response, Server};

fn parse_args() -> String {
    let mut listen = "127.0.0.1:9108".to_string();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--listen" => {
                listen = args.next().expect("--listen requires a value");
            }
            "-h" | "--help" => {
                eprintln!("usage: openbsd-network-performance-exporter [--listen HOST:PORT]");
                std::process::exit(0);
            }
            other => {
                eprintln!("unknown argument: {}", other);
                std::process::exit(2);
            }
        }
    }
    listen
}

fn collect_metrics() -> (String, bool) {
    let mut all = Vec::new();
    let mut all_ok = true;

    match mbstat::read() {
        Ok(m) => all.extend(mbstat::to_metrics(&m)),
        Err(e) => {
            eprintln!("mbstat read failed: {}", e);
            all_ok = false;
        }
    }

    match pool::enumerate() {
        Ok(pools) => all.extend(pool::to_metrics(&pools)),
        Err(e) => {
            eprintln!("pool enumerate failed: {}", e);
            all_ok = false;
        }
    }

    all.push(metrics::Metric {
        name: "openbsd_net_exporter_up".to_string(),
        help: "1 if all sources were read successfully, 0 otherwise".to_string(),
        kind: metrics::MetricKind::Gauge,
        samples: vec![(vec![], if all_ok { 1.0 } else { 0.0 })],
    });

    (metrics::render(&all), all_ok)
}

fn main() {
    let listen = parse_args();
    let server = Server::http(&listen).unwrap_or_else(|e| {
        eprintln!("bind {}: {}", listen, e);
        std::process::exit(1);
    });
    eprintln!("listening on http://{}/metrics", listen);

    for mut req in server.incoming_requests() {
        if req.method() != &Method::Get || req.url() != "/metrics" {
            let _ = req.respond(Response::from_string("not found").with_status_code(404));
            continue;
        }
        let mut _body = Vec::new();
        let _ = req.as_reader().read_to_end(&mut _body);
        let (body, _ok) = collect_metrics();
        let resp = Response::from_string(body)
            .with_header(
                "Content-Type: text/plain; version=0.0.4; charset=utf-8"
                    .parse::<tiny_http::Header>()
                    .unwrap(),
            );
        let _ = req.respond(resp);
    }
}
```

- [ ] **Step 2: Build locally**

Run: `cargo build --release`
Expected: builds; `target/release/openbsd-network-performance-exporter` exists. On macOS, running it will hit the `Unsupported` stub paths for both sources, so `/metrics` will return just `openbsd_net_exporter_up 0` — that's the expected cross-platform behavior.

- [ ] **Step 3: Smoke-test locally on macOS**

Run:
```
cargo run --release -- --listen 127.0.0.1:19108 &
sleep 1
curl -s http://127.0.0.1:19108/metrics
kill %1
```

Expected output includes:
```
# HELP openbsd_net_exporter_up 1 if all sources were read successfully, 0 otherwise
# TYPE openbsd_net_exporter_up gauge
openbsd_net_exporter_up 0
```

- [ ] **Step 4: Commit**

```bash
git add src/main.rs
git commit -m "main: HTTP server exposing /metrics on 127.0.0.1:9108"
```

---

## Task 7: Deployment artifacts (rc.d + README)

**Files:**
- Create: `rc.d/network_performance_exporter`
- Create: `README.md`

- [ ] **Step 1: Create rc.d/network_performance_exporter**

```sh
#!/bin/ksh
#
# $OpenBSD network_performance_exporter rc.d script

daemon="/usr/local/sbin/network_performance_exporter"
daemon_flags="--listen 127.0.0.1:9108"
daemon_user="_network_performance_exporter"

. /etc/rc.d/rc.subr

rc_bg=YES
rc_reload=NO

rc_cmd $1
```

- [ ] **Step 2: Create README.md**

````markdown
# openbsd-network-performance-exporter

Prometheus exporter for OpenBSD mbuf and pool statistics (the data behind `netstat -m`).

## Metrics

- `openbsd_net_mbuf_drops_total` — kernel mbuf allocation failures
- `openbsd_net_mbuf_wait_total` — times the allocator waited
- `openbsd_net_mbuf_drain_total` — protocol drains
- `openbsd_net_mbuf_defrag_alloc_total` — m_defrag allocations
- `openbsd_net_mbuf_pullup_alloc_total` — m_pullup allocations
- `openbsd_net_mbuf_pool_in_use{pool,size}` — current items per mbuf pool
- `openbsd_net_mbuf_pool_hiwat{pool,size}` — peak for pool
- `openbsd_net_mbuf_pool_alloc_failures_total{pool}` — failed alloc requests
- `openbsd_net_exporter_up` — 1 if all sources read OK

## Build (on target OpenBSD host)

```
pkg_add rust
cargo build --release
install -o root -g wheel -m 755 target/release/openbsd-network-performance-exporter /usr/local/sbin/network_performance_exporter
```

## Install service

```
useradd -r 100..200 -d /var/empty -s /sbin/nologin _network_performance_exporter
install -o root -g wheel -m 755 rc.d/network_performance_exporter /etc/rc.d/network_performance_exporter
rcctl enable network_performance_exporter
rcctl start network_performance_exporter
```

## Verify

```
curl -s http://127.0.0.1:9108/metrics | head
```

## Prometheus scrape

```yaml
- job_name: bermuda-netstat
  static_configs:
    - targets: ["10.50.0.254:9108"]
```

(Exporter binds to 127.0.0.1 by default. For remote scrape, set `--listen 10.50.0.254:9108` in `/etc/rc.conf.local`:
`network_performance_exporter_flags="--listen 10.50.0.254:9108"` — and add a pf rule to restrict access.)
````

- [ ] **Step 3: Commit**

```bash
git add rc.d/network_performance_exporter README.md
git commit -m "deploy: rc.d script and README"
```

---

## Task 8: Build on bermuda and deploy

**Files:** (none in this repo; operates on the remote host)

- [ ] **Step 1: Confirm Rust toolchain on bermuda**

Run: `ssh 10.50.0.254 'rustc --version && cargo --version'`
Expected: `rustc 1.99.1` or newer, cargo similar.

- [ ] **Step 2: Rsync source to bermuda**

Run:
```
rsync -av --delete --exclude target --exclude Cargo.lock \
  /Users/cjs/dev/openbsd-network-performance-exporter/ \
  10.50.0.254:/home/cjs/openbsd-network-performance-exporter/
```

- [ ] **Step 3: Build on bermuda**

Run: `ssh 10.50.0.254 'cd /home/cjs/openbsd-network-performance-exporter && cargo build --release 2>&1 | tail -20'`
Expected: builds cleanly; `target/release/openbsd-network-performance-exporter` exists.

- [ ] **Step 4: Smoke-test the binary against the live kernel**

Run:
```
ssh 10.50.0.254 'cd /home/cjs/openbsd-network-performance-exporter && ./target/release/openbsd-network-performance-exporter --listen 127.0.0.1:19108 &
sleep 1
curl -s http://127.0.0.1:19108/metrics | head -40
pkill -f openbsd-network-performance-exporter'
```
Expected: real values from the live kernel — `openbsd_net_mbuf_pool_in_use{pool="mcl4k",size="4096"}` should show the same number as the `/4096 byte clusters in use` row in `netstat -m`.

- [ ] **Step 5: Cross-check against `netstat -m`**

Run on bermuda:
```
netstat -m | grep -E 'in use'
curl -s http://127.0.0.1:19108/metrics | grep openbsd_net_mbuf_pool_in_use
```
Expected: values match row-for-row. If they don't, STOP — debug before installing.

- [ ] **Step 6: Install binary and user**

Run:
```
ssh 10.50.0.254 'doas sh -c "
useradd -r 800..899 -d /var/empty -s /sbin/nologin _network_performance_exporter
install -o root -g wheel -m 755 /home/cjs/openbsd-network-performance-exporter/target/release/openbsd-network-performance-exporter /usr/local/sbin/network_performance_exporter
install -o root -g wheel -m 755 /home/cjs/openbsd-network-performance-exporter/rc.d/network_performance_exporter /etc/rc.d/network_performance_exporter
"'
```

- [ ] **Step 7: Enable and start the service**

Run:
```
ssh 10.50.0.254 'doas rcctl enable network_performance_exporter && doas rcctl start network_performance_exporter && doas rcctl check network_performance_exporter'
```
Expected: `network_performance_exporter(ok)`.

- [ ] **Step 8: Verify /metrics endpoint**

Run: `ssh 10.50.0.254 'curl -s http://127.0.0.1:9108/metrics | head -40'`
Expected: real metric output.

---

## Task 9: Expose on LAN for Prometheus to scrape

Mirrors how `pf_exporter` is already exposed on `:9107` — LAN bind + pf rule restricted to the LAN.

- [ ] **Step 1: Edit `/etc/rc.conf.local` on bermuda**

Add: `network_performance_exporter_flags="--listen 10.50.0.254:9108"`

- [ ] **Step 2: Add pf rule next to the existing exporter rules**

Look in `/etc/pf.conf` for the two telegraf/pf_exporter lines around line 164–167:
```
pass in quick on ix1 proto tcp from ix1:network to (ix1) port 9273 keep state
pass in quick on ix1 proto tcp from ix1:network to (ix1) port 9107 keep state
```
Add immediately after:
```
# Allow traffic to the openbsd-network-performance-exporter endpoint
pass in quick on ix1 proto tcp from ix1:network to (ix1) port 9108 keep state
```

- [ ] **Step 3: Validate, reload pf, restart exporter**

```
doas pfctl -nf /etc/pf.conf && doas pfctl -f /etc/pf.conf
doas rcctl restart network_performance_exporter
```

- [ ] **Step 4: Verify from k8s or another LAN host**

Run: `curl -s http://10.50.0.254:9108/metrics | head`
Expected: real metric output.

- [ ] **Step 5: Back up and commit edited pf.conf to local scratch**

```
scp 10.50.0.254:/etc/pf.conf /Users/cjs/kube/scratch/pf.conf.bermuda.$(date +%Y-%m-%d-%H%M%S).bak
```

---

## Task 10: Prometheus scrape config (kube repo)

**Files:**
- Modify: `/Users/cjs/kube/observability/prometheus/values.yaml`

- [ ] **Step 1: Add a sibling scrape job to the existing `bermuda-pf` one**

The existing block looks like:
```yaml
  - job_name: 'bermuda-pf'
    scrape_interval: 15s
    static_configs:
      - targets: ['10.50.0.254:9107']
        labels:
          instance: bermuda
          role: firewall
    metric_relabel_configs:
      - source_labels: [__name__, rule]
        regex: 'pf_rule_.*;@\d+'
        action: drop
```

Add immediately after it:
```yaml
  - job_name: 'bermuda-netstat'
    scrape_interval: 30s
    static_configs:
      - targets: ['10.50.0.254:9108']
        labels:
          instance: bermuda
          role: firewall
```

Keeping the `instance: bermuda` / `role: firewall` labels aligns it with the pf scrape so the existing dashboard panels can reuse the same `instance=bermuda` filter.

- [ ] **Step 2: Apply via your usual deploy path for this repo**

Figure out whether this is helm/flux/argocd-managed — check `/Users/cjs/kube/README.md` or the kustomization in `observability/`. Apply with that tool, not a one-off `helm upgrade` unless that's what the repo expects.

- [ ] **Step 3: Verify Prometheus picked up the target**

Open `http://prometheus.local/targets` and check `bermuda-netstat` shows as UP. Or:
```
kubectl -n prometheus exec deploy/prometheus-server -c prometheus-server -- \
  wget -qO- http://localhost:9090/api/v1/targets | grep -A3 bermuda-netstat
```

- [ ] **Step 4: Commit the kube change**

```bash
cd /Users/cjs/kube
git add observability/prometheus/values.yaml
git commit -m "prometheus: scrape bermuda netstat exporter on :9108"
```

---

## Task 11: Add panels to existing bermuda-pf dashboard

**Files:**
- Modify: `/Users/cjs/kube/observability/grafana/operator/dashboards/bermuda-pf.yaml`

The dashboard is a `GrafanaDashboard` CR managed by grafana-operator. Its `spec.json` is a stringified Grafana dashboard JSON. We add three new panels to the existing panels array.

**Panels to add** (all filter `instance="bermuda"` to match existing panels):

| Panel title | Query | Panel type | Thresholds |
|---|---|---|---|
| Mbuf cluster pool utilization | `openbsd_net_mbuf_pool_in_use{instance="bermuda"} / ignoring(size) group_left() openbsd_net_mbuf_pool_hiwat{instance="bermuda"}` by `pool` | timeseries, stacked=false | yellow at 0.7, red at 0.9 (horizontal threshold lines rendered on chart) |
| Mbuf allocator drops / failures | `rate(openbsd_net_mbuf_drops_total{instance="bermuda"}[5m])` + `sum by (pool) (rate(openbsd_net_mbuf_pool_alloc_failures_total{instance="bermuda"}[5m]))` | timeseries | red at any value > 0 (threshold line at 0.0001 so any non-zero crosses it) |
| Exporter up | `openbsd_net_exporter_up{instance="bermuda"}` | stat | green at 1, red at 0 |

Danger/warning threshold lines on timeseries panels are done via `fieldConfig.defaults.custom.thresholdsStyle.mode = "line"` and populated `fieldConfig.defaults.thresholds.steps`. The existing dashboard already uses this pattern — grep the current JSON for `"thresholdsStyle"` to find a reference panel to copy.

- [ ] **Step 1: Read current dashboard JSON**

```bash
less /Users/cjs/kube/observability/grafana/operator/dashboards/bermuda-pf.yaml
```
Expected: find the `panels` array inside `spec.json`, note the max existing `gridPos.y` and panel `id`.

- [ ] **Step 2: Find an existing threshold-line reference panel**

```bash
grep -n "thresholdsStyle" /Users/cjs/kube/observability/grafana/operator/dashboards/bermuda-pf.yaml
```
Use the first match's enclosing panel block as a template for the new timeseries panels.

- [ ] **Step 3: Add three new panels to the JSON array**

Place them at the bottom of the dashboard (`gridPos.y = max_existing + 8`, `gridPos.h = 8`, `w = 12` for timeseries, `w = 6` for the stat). Give each a unique `id`.

Panel bodies (replace `UID` with the Prometheus datasource uid from an existing panel, which is `PBFA97CFB590B2093` based on the head of the file):

```json
{
  "id": NEW_ID_1,
  "type": "timeseries",
  "title": "Mbuf cluster pool utilization",
  "description": "Current in-use / hiwat per mbuf cluster pool. Climbing past the warning line means the kernel is approaching cluster exhaustion.",
  "datasource": {"type": "prometheus", "uid": "PBFA97CFB590B2093"},
  "gridPos": {"h": 8, "w": 12, "x": 0, "y": PLACE_BELOW},
  "targets": [{
    "expr": "openbsd_net_mbuf_pool_in_use{instance=\"bermuda\"} / ignoring(size) group_left() openbsd_net_mbuf_pool_hiwat{instance=\"bermuda\"}",
    "legendFormat": "{{pool}} ({{size}}B)",
    "refId": "A"
  }],
  "fieldConfig": {
    "defaults": {
      "unit": "percentunit",
      "min": 0,
      "max": 1,
      "custom": {"thresholdsStyle": {"mode": "line"}},
      "thresholds": {
        "mode": "absolute",
        "steps": [
          {"color": "green", "value": null},
          {"color": "yellow", "value": 0.7},
          {"color": "red", "value": 0.9}
        ]
      }
    }
  }
}
```

```json
{
  "id": NEW_ID_2,
  "type": "timeseries",
  "title": "Mbuf allocator drops & pool alloc failures",
  "description": "Any non-zero rate means the kernel is rejecting mbuf allocations - the exact condition that caused the dhcpleased ENOBUFS outage on 2026-11-20.",
  "datasource": {"type": "prometheus", "uid": "PBFA97CFB590B2093"},
  "gridPos": {"h": 8, "w": 12, "x": 12, "y": PLACE_BELOW},
  "targets": [
    {
      "expr": "rate(openbsd_net_mbuf_drops_total{instance=\"bermuda\"}[5m])",
      "legendFormat": "mbuf drops",
      "refId": "A"
    },
    {
      "expr": "sum by (pool) (rate(openbsd_net_mbuf_pool_alloc_failures_total{instance=\"bermuda\"}[5m]))",
      "legendFormat": "pool fail: {{pool}}",
      "refId": "B"
    }
  ],
  "fieldConfig": {
    "defaults": {
      "unit": "ops",
      "custom": {"thresholdsStyle": {"mode": "line"}},
      "thresholds": {
        "mode": "absolute",
        "steps": [
          {"color": "green", "value": null},
          {"color": "red", "value": 0.0001}
        ]
      }
    }
  }
}
```

```json
{
  "id": NEW_ID_3,
  "type": "stat",
  "title": "network-performance-exporter up",
  "datasource": {"type": "prometheus", "uid": "PBFA97CFB590B2093"},
  "gridPos": {"h": 4, "w": 6, "x": 0, "y": PLACE_BELOW_PLUS_8},
  "targets": [{
    "expr": "openbsd_net_exporter_up{instance=\"bermuda\"}",
    "refId": "A"
  }],
  "fieldConfig": {
    "defaults": {
      "mappings": [
        {"type": "value", "options": {"0": {"text": "DOWN", "color": "red"}}},
        {"type": "value", "options": {"1": {"text": "UP", "color": "green"}}}
      ],
      "thresholds": {
        "mode": "absolute",
        "steps": [
          {"color": "red", "value": null},
          {"color": "green", "value": 1}
        ]
      }
    }
  }
}
```

- [ ] **Step 4: Edit the yaml**

Open `/Users/cjs/kube/observability/grafana/operator/dashboards/bermuda-pf.yaml`, locate the `"panels": [` array inside `spec.json: |`, and insert the three panel JSON blocks (comma-separated, no trailing comma on the last). Mind the YAML pipe indent — every added line must be indented to match the existing JSON.

- [ ] **Step 5: Validate the JSON is still parseable**

```bash
python3 -c "import yaml, json; d=yaml.safe_load(open('/Users/cjs/kube/observability/grafana/operator/dashboards/bermuda-pf.yaml')); json.loads(d['spec']['json']); print('OK')"
```
Expected: `OK`.

- [ ] **Step 6: Apply**

Use the kube repo's normal deploy path. Grafana-operator picks up the CR change and reconciles the dashboard automatically.

- [ ] **Step 7: Verify in Grafana**

Open the `bermuda-pf` dashboard in Grafana. The three new panels appear at the bottom. Hover shows the threshold lines (yellow at 70%, red at 90% for pool utilization; red at 0 for drops).

- [ ] **Step 8: Commit**

```bash
cd /Users/cjs/kube
git add observability/grafana/operator/dashboards/bermuda-pf.yaml
git commit -m "grafana(bermuda-pf): add mbuf/pool panels from netstat exporter"
```
