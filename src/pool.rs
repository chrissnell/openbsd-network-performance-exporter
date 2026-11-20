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
    for i in 1..=npools {
        let name = sysctl::read_string(&[CTL_KERN, KERN_POOL, KERN_POOL_NAME, i], 32)?;
        let info: KinfoPool = sysctl::read_struct(&[CTL_KERN, KERN_POOL, KERN_POOL_POOL, i])?;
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

    vec![
        Metric {
            name: "netstat_mbuf_pool_in_use".to_string(),
            help: "Current items allocated from this mbuf pool".to_string(),
            kind: MetricKind::Gauge,
            samples: nout_samples,
        },
        Metric {
            name: "netstat_mbuf_pool_hiwat".to_string(),
            help: "Peak pages allocated for this mbuf pool".to_string(),
            kind: MetricKind::Gauge,
            samples: hiwat_samples,
        },
        Metric {
            name: "netstat_mbuf_pool_alloc_failures_total".to_string(),
            help: "Failed allocation requests for this mbuf pool".to_string(),
            kind: MetricKind::Counter,
            samples: nfail_samples,
        },
    ]
}
