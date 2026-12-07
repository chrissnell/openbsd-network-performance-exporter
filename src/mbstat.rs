use crate::metrics::{Metric, MetricKind};
use crate::sysctl;
use libc::c_int;
use std::io;

const CTL_KERN: c_int = 1;
const KERN_MBSTAT: c_int = 59;
// MT_NTYPES from <sys/mbuf.h> on OpenBSD 8.0 (#define MT_NTYPES 8).
pub const MT_NTYPES: usize = 8;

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

// Index = MT_* from <sys/mbuf.h>.
pub const MT_NAMES: [&str; MT_NTYPES] = [
    "free", "data", "header", "soname", "soopts", "ftable", "control", "oobdata",
];

pub fn to_metrics(m: &Mbstat) -> Vec<Metric> {
    let mut by_type = Metric::gauge(
        "openbsd_net_mbuf_type_in_use",
        "Mbufs currently allocated, by MT_* type",
    );
    for (i, n) in MT_NAMES.iter().enumerate() {
        by_type.push(&[("type", n)], m.m_mtypes[i] as f64);
    }
    let in_use: u64 = m.m_mtypes[1..].iter().map(|&v| v as u64).sum();
    vec![
        Metric {
            name: "openbsd_net_mbuf_drops_total".to_string(),
            help: "Requests for memory denied (netstat -m)".to_string(),
            kind: MetricKind::Counter,
            samples: vec![(vec![], m.m_drops as f64)],
        },
        Metric {
            name: "openbsd_net_mbuf_wait_total".to_string(),
            help: "Requests for memory delayed (netstat -m)".to_string(),
            kind: MetricKind::Counter,
            samples: vec![(vec![], m.m_wait as f64)],
        },
        Metric {
            name: "openbsd_net_mbuf_drain_total".to_string(),
            help: "Calls to protocol drain routines".to_string(),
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
        Metric::counter("openbsd_net_mbuf_prepend_alloc_total", "m_prepend allocations")
            .with(&[], m.m_prepend_alloc as f64),
        Metric::counter("openbsd_net_mbuf_pullup_copy_total", "m_pullup memory copies")
            .with(&[], m.m_pullup_copy as f64),
        Metric::counter("openbsd_net_mbuf_pulldown_alloc_total", "m_pulldown allocations")
            .with(&[], m.m_pulldown_alloc as f64),
        Metric::counter("openbsd_net_mbuf_pulldown_copy_total", "m_pulldown memory copies")
            .with(&[], m.m_pulldown_copy as f64),
        by_type,
        Metric::gauge(
            "openbsd_net_mbufs_in_use",
            "Mbufs in use, summed as netstat -m does (all types except free)",
        )
        .with(&[], in_use as f64),
    ]
}
