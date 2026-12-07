//! pf(4) status via DIOCGETSTATUS / DIOCGETLIMIT on a read-only /dev/pf
//! descriptor (both are permitted without FWRITE in pfioctl()).
//! Skips what pf_exporter already exports: state count and the
//! state search/insert/removal counters.

use crate::metrics::{sanitize, Metric};
use crate::osutil;
use std::io;
use std::os::unix::io::RawFd;

pub const PF_STATUS_LEN: usize = 520;
const DIOCGETSTATUS: u64 = osutil::iowr(b'D', 21, PF_STATUS_LEN);
const DIOCGETLIMIT: u64 = osutil::iowr(b'D', 39, 8);

pub const REASONS: [&str; 17] = [
    "match", "bad-offset", "fragment", "short", "normalize", "memory", "bad-timestamp",
    "congestion", "ip-option", "proto-cksum", "state-mismatch", "state-insert", "state-limit",
    "src-limit", "synproxy", "translate", "no-route",
];
pub const LCOUNTERS: [&str; 10] = [
    "max states per rule", "max-src-states", "max-src-nodes", "max-src-conn",
    "max-src-conn-rate", "overload table insertion", "overload flush states",
    "synfloods detected", "syncookies sent", "syncookies validated",
];
pub const LIMITS: [&str; 7] = [
    "states", "src-nodes", "frags", "tables", "table-entries", "pktdelay-pkts", "anchors",
];
const OPS: [&str; 3] = ["search", "insert", "removal"];

#[derive(Debug, Default, PartialEq)]
pub struct Status {
    pub counters: Vec<u64>,
    pub lcounters: Vec<u64>,
    pub scounters: Vec<u64>,
    pub ncounters: Vec<u64>,
    pub running: u32,
    pub states: u32,
    pub states_halfopen: u32,
    pub src_nodes: u32,
    pub fragments: u32,
    pub syncookies_active: u8,
}

fn u64s(b: &[u8], off: usize, n: usize) -> Vec<u64> {
    (0..n)
        .map(|i| u64::from_ne_bytes(b[off + i * 8..off + i * 8 + 8].try_into().unwrap()))
        .collect()
}
fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_ne_bytes(b[o..o + 4].try_into().unwrap())
}

/// Offsets from struct pf_status (<net/pfvar.h>, OpenBSD 8.0, 520 bytes).
pub fn parse_status(b: &[u8]) -> Status {
    Status {
        counters: u64s(b, 0, 17),
        lcounters: u64s(b, 136, 10),
        scounters: u64s(b, 240, 3),
        ncounters: u64s(b, 264, 3),
        running: u32_at(b, 448),
        states: u32_at(b, 452),
        states_halfopen: u32_at(b, 456),
        src_nodes: u32_at(b, 460),
        fragments: u32_at(b, 464),
        syncookies_active: b[480],
    }
}

pub struct Pf {
    fd: RawFd,
}

impl Pf {
    pub fn open(fd: Option<RawFd>) -> io::Result<Self> {
        let fd = match fd {
            Some(fd) => {
                osutil::set_cloexec(fd)?;
                fd
            }
            None => osutil::open_rdonly("/dev/pf")?,
        };
        Ok(Pf { fd })
    }

    pub fn status(&self) -> io::Result<Status> {
        let mut b = [0u8; PF_STATUS_LEN];
        osutil::ioctl(self.fd, DIOCGETSTATUS, b.as_mut_ptr() as *mut _)?;
        Ok(parse_status(&b))
    }

    pub fn limits(&self) -> Vec<(usize, u32)> {
        let mut out = Vec::new();
        for i in 0..LIMITS.len() {
            let mut req: [u32; 2] = [i as u32, 0];
            if osutil::ioctl(self.fd, DIOCGETLIMIT, req.as_mut_ptr() as *mut _).is_ok() {
                out.push((i, req[1]));
            }
        }
        out
    }
}

pub fn to_metrics(s: &Status, limits: &[(usize, u32)]) -> Vec<Metric> {
    let mut reasons = Metric::counter(
        "openbsd_net_pf_reason_total",
        "pf packet reason counters (pfctl -si Counters: match, memory, congestion, state-insert, state-limit, ...)",
    );
    for (i, v) in s.counters.iter().enumerate() {
        reasons.push(&[("reason", REASONS.get(i).copied().unwrap_or("unknown"))], *v as f64);
    }
    let mut lc = Metric::counter(
        "openbsd_net_pf_limit_counter_total",
        "pf limit counters (pfctl -si Limit Counters)",
    );
    for (i, v) in s.lcounters.iter().enumerate() {
        let n = sanitize(LCOUNTERS.get(i).copied().unwrap_or("unknown"));
        lc.push(&[("counter", &n)], *v as f64);
    }
    let mut src = Metric::counter("openbsd_net_pf_src_node_ops_total", "pf source-tracking node operations");
    let mut frag = Metric::counter("openbsd_net_pf_fragment_ops_total", "pf fragment reassembly entry operations");
    for (i, op) in OPS.iter().enumerate() {
        src.push(&[("op", op)], s.scounters[i] as f64);
        frag.push(&[("op", op)], s.ncounters[i] as f64);
    }
    let mut lim = Metric::gauge(
        "openbsd_net_pf_limit",
        "pf hard limits (pfctl -sm); compare states with pf_state_total from pf_exporter",
    );
    for (i, v) in limits {
        lim.push(&[("limit", LIMITS[*i])], *v as f64);
    }
    vec![
        reasons,
        lc,
        src,
        frag,
        lim,
        Metric::gauge("openbsd_net_pf_states_halfopen", "Half-open TCP states").with(&[], s.states_halfopen as f64),
        Metric::gauge("openbsd_net_pf_src_nodes", "Current source-tracking nodes").with(&[], s.src_nodes as f64),
        Metric::gauge("openbsd_net_pf_fragments", "Fragments held for reassembly").with(&[], s.fragments as f64),
        Metric::gauge("openbsd_net_pf_syncookies_active", "1 if syncookies are currently active").with(&[], s.syncookies_active as f64),
        Metric::gauge("openbsd_net_pf_running", "1 if pf is enabled").with(&[], s.running as f64),
    ]
}
