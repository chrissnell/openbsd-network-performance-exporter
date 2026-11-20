use crate::metrics::{Metric, MetricKind};
use crate::sysctl;
use libc::c_int;
use std::io;

const CTL_KERN: c_int = 1;
const KERN_MBSTAT: c_int = 59;
// MT_NTYPES from <sys/mbuf.h> on OpenBSD 8.0. If this drifts, metrics for
// out-of-range types stay zero rather than being wrong.
const MT_NTYPES: usize = 20;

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
            name: "netstat_mbuf_drops_total".to_string(),
            help: "Times the mbuf allocator failed to find space".to_string(),
            kind: MetricKind::Counter,
            samples: vec![(vec![], m.m_drops as f64)],
        },
        Metric {
            name: "netstat_mbuf_wait_total".to_string(),
            help: "Times the mbuf allocator waited for space".to_string(),
            kind: MetricKind::Counter,
            samples: vec![(vec![], m.m_wait as f64)],
        },
        Metric {
            name: "netstat_mbuf_drain_total".to_string(),
            help: "Times protocols were drained to reclaim mbufs".to_string(),
            kind: MetricKind::Counter,
            samples: vec![(vec![], m.m_drain as f64)],
        },
        Metric {
            name: "netstat_mbuf_defrag_alloc_total".to_string(),
            help: "m_defrag allocations".to_string(),
            kind: MetricKind::Counter,
            samples: vec![(vec![], m.m_defrag_alloc as f64)],
        },
        Metric {
            name: "netstat_mbuf_pullup_alloc_total".to_string(),
            help: "m_pullup allocations".to_string(),
            kind: MetricKind::Counter,
            samples: vec![(vec![], m.m_pullup_alloc as f64)],
        },
    ]
}
