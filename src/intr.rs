//! Interrupt counters (the data behind `vmstat -i`) via kern.intrcnt.

use crate::metrics::Metric;
use crate::osutil::looks_like_device;
use crate::sysctl;
use libc::c_int;
use std::collections::BTreeSet;
use std::io;

const CTL_KERN: c_int = 1;
const KERN_INTRCNT: c_int = 63;
const KERN_INTRCNT_NUM: c_int = 1;
const KERN_INTRCNT_CNT: c_int = 2;
const KERN_INTRCNT_NAME: c_int = 3;
const KERN_INTRCNT_VECTOR: c_int = 4;

#[derive(Clone, Debug, PartialEq)]
pub struct Intr {
    pub name: String,
    pub vector: Option<i32>,
    pub count: u64,
}

pub fn read() -> io::Result<Vec<Intr>> {
    let n = sysctl::read_int(&[CTL_KERN, KERN_INTRCNT, KERN_INTRCNT_NUM])?;
    let mut out = Vec::with_capacity(n.max(0) as usize);
    for i in 0..n {
        let name = sysctl::read_string(&[CTL_KERN, KERN_INTRCNT, KERN_INTRCNT_NAME, i], 128)?;
        let vector = sysctl::read_int(&[CTL_KERN, KERN_INTRCNT, KERN_INTRCNT_VECTOR, i]).ok();
        let count: u64 = sysctl::read_struct(&[CTL_KERN, KERN_INTRCNT, KERN_INTRCNT_CNT, i])?;
        out.push(Intr {
            name,
            vector,
            count,
        });
    }
    Ok(out)
}

/// Split "ix0:2" into ("ix0", Some("2")), "ix0" into ("ix0", None).
pub fn split_source(name: &str) -> (&str, Option<&str>) {
    match name.rsplit_once(':') {
        Some((dev, q)) if !q.is_empty() && q.chars().all(|c| c.is_ascii_digit()) => (dev, Some(q)),
        _ => (name, None),
    }
}

/// `netifs` are the known network interface names; interrupts from those
/// devices get an `interface` label matching the kstat queue metrics.
pub fn to_metrics(intrs: &[Intr], netifs: &BTreeSet<String>) -> Vec<Metric> {
    let mut m = Metric::counter(
        "openbsd_net_intr_total",
        "Interrupts serviced per source since boot (kern.intrcnt). source is the vmstat -i name without the irqN/ prefix; queue is set for per-queue MSI-X vectors",
    );
    for i in intrs {
        let (dev, q) = split_source(&i.name);
        let irq = i.vector.map(|v| v.to_string()).unwrap_or_default();
        let device = if looks_like_device(dev) { dev } else { "" };
        let iface = if netifs.contains(dev) { dev } else { "" };
        m.push(
            &[
                ("source", &i.name),
                ("irq", &irq),
                ("device", device),
                ("interface", iface),
                ("queue", q.unwrap_or("")),
            ],
            i.count as f64,
        );
    }
    vec![m]
}
