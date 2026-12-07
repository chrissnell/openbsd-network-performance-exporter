use crate::metrics::{Metric, MetricKind};
use crate::sysctl;
use libc::c_int;
use std::io;

const CTL_KERN: c_int = 1;
const KERN_POOL: c_int = 49;
const KERN_POOL_NPOOLS: c_int = 1;
const KERN_POOL_NAME: c_int = 2;
const KERN_POOL_POOL: c_int = 3;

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
    // Pool ids are sparse once pools are destroyed; skip ENOENT like netstat(1).
    let mut i: c_int = 0;
    while (out.len() as c_int) < npools && i < npools + 4096 {
        i += 1;
        let info: KinfoPool = match sysctl::read_struct(&[CTL_KERN, KERN_POOL, KERN_POOL_POOL, i]) {
            Ok(p) => p,
            Err(e) if e.raw_os_error() == Some(libc::ENOENT) => continue,
            Err(e) => return Err(e),
        };
        let name = sysctl::read_string(&[CTL_KERN, KERN_POOL, KERN_POOL_NAME, i], 32)?;
        out.push(PoolInfo { name, info });
    }
    Ok(out)
}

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

    let mut extra = vec![
        Metric::gauge("openbsd_net_mbuf_pool_peak_items", "Peak items (hiwat pages * items per page), as netstat -m current/peak"),
        Metric::gauge("openbsd_net_mbuf_pool_hardlimit", "Pool hard limit in items"),
        Metric::gauge("openbsd_net_mbuf_pool_pages", "Pages currently allocated to the pool"),
        Metric::gauge("openbsd_net_mbuf_pool_memory_bytes", "Memory currently allocated to the pool (pages * page size)"),
        Metric::gauge("openbsd_net_mbuf_pool_items_per_page", "Items per pool page"),
        Metric::counter("openbsd_net_mbuf_pool_gets_total", "Successful pool_get calls"),
        Metric::counter("openbsd_net_mbuf_pool_puts_total", "pool_put calls"),
    ];
    for p in &filtered {
        let i = &p.info;
        let size = i.pr_size.to_string();
        let l = [("pool", p.name.as_str()), ("size", size.as_str())];
        let vals = [
            i.pr_hiwat as f64 * i.pr_itemsperpage as f64,
            i.pr_hardlimit as f64,
            i.pr_npages as f64,
            i.pr_npages as f64 * i.pr_pgsize as f64,
            i.pr_itemsperpage as f64,
            i.pr_nget as f64,
            i.pr_nput as f64,
        ];
        for (m, v) in extra.iter_mut().zip(vals) {
            m.push(&l, v);
        }
    }

    let mut out = vec![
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
    ];
    out.append(&mut extra);
    out
}

const MCLBYTES: u64 = 2048;
const KERN_MAXCLUSTERS: c_int = 67;

pub fn read_maxclusters() -> io::Result<c_int> {
    sysctl::read_int(&[CTL_KERN, KERN_MAXCLUSTERS])
}

/// "Kbytes allocated to network (current/peak/max)" from netstat -m, in bytes.
pub fn network_memory(pools: &[PoolInfo], maxclusters: Option<c_int>) -> Metric {
    let (mut cur, mut peak) = (0u64, 0u64);
    for p in pools.iter().filter(|p| is_mbuf_pool(&p.name)) {
        cur += p.info.pr_npages as u64 * p.info.pr_pgsize as u64;
        peak += p.info.pr_hiwat as u64 * p.info.pr_pgsize as u64;
    }
    let mut m = Metric::gauge(
        "openbsd_net_mbuf_network_memory_bytes",
        "Memory allocated to network mbuf/cluster pools: current, peak, and max (kern.maxclusters * MCLBYTES)",
    );
    m.push(&[("kind", "current")], cur as f64);
    m.push(&[("kind", "peak")], peak as f64);
    if let Some(mc) = maxclusters {
        m.push(&[("kind", "max")], mc as u64 as f64 * MCLBYTES as f64);
    }
    m
}
