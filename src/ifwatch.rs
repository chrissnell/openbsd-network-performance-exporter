//! Counts link-state and IFF_RUNNING transitions from routing-socket
//! RTM_IFINFO messages, so short flaps between scrapes are not missed.
//! The kernel keeps no such counter itself.

#[cfg(target_os = "openbsd")]
use crate::iface;
use crate::iface::{IfInfo, IFF_RUNNING};
use crate::metrics::Metric;
use std::collections::BTreeMap;

#[derive(Default, Clone, Debug)]
pub struct IfTrack {
    pub link_state: u8,
    pub running: bool,
    pub link_transitions: u64,
    pub running_transitions: u64,
    pub last_transition: f64,
}

#[derive(Default)]
pub struct Tracker {
    pub by_name: BTreeMap<String, IfTrack>,
    pub overflows: u64,
}

impl Tracker {
    /// Apply an observed state. First observation of an interface only seeds.
    pub fn observe(&mut self, info: &IfInfo, when: f64) {
        let running = info.flags & IFF_RUNNING != 0;
        match self.by_name.get_mut(&info.name) {
            None => {
                self.by_name.insert(
                    info.name.clone(),
                    IfTrack {
                        link_state: info.data.link_state,
                        running,
                        ..Default::default()
                    },
                );
            }
            Some(t) => {
                if t.link_state != info.data.link_state {
                    t.link_transitions += 1;
                    t.link_state = info.data.link_state;
                    t.last_transition = when;
                }
                if t.running != running {
                    t.running_transitions += 1;
                    t.running = running;
                    t.last_transition = when;
                }
            }
        }
    }

    pub fn metrics(&self) -> Vec<Metric> {
        let mut lt = Metric::counter(
            "openbsd_net_iface_link_transitions_total",
            "Link state changes seen on the routing socket since exporter start",
        );
        let mut rt = Metric::counter(
            "openbsd_net_iface_running_transitions_total",
            "IFF_RUNNING changes seen on the routing socket since exporter start (misses driver-internal resets such as ix watchdog)",
        );
        let mut ts = Metric::gauge(
            "openbsd_net_iface_last_transition_timestamp_seconds",
            "Unix time of the last link or running transition seen (0 if none)",
        );
        for (n, t) in &self.by_name {
            let l = [("interface", n.as_str())];
            lt.push(&l, t.link_transitions as f64);
            rt.push(&l, t.running_transitions as f64);
            ts.push(&l, t.last_transition);
        }
        vec![
            lt,
            rt,
            ts,
            Metric::counter(
                "openbsd_net_iface_watch_overflows_total",
                "Routing socket overflows (ENOBUFS); transitions may have been missed, state was resynced",
            )
            .with(&[], self.overflows as f64),
        ]
    }
}

/// Blocking loop: seed from iflist, then follow RTM_IFINFO messages.
/// `publish` is called after every change.
#[cfg(target_os = "openbsd")]
pub fn run<F: Fn(Vec<Metric>)>(publish: F) {
    use crate::osutil::now_unix;
    use std::io;
    const ROUTE_MSGFILTER: libc::c_int = 1;
    let mut tr = Tracker::default();
    let resync = |tr: &mut Tracker| {
        if let Ok(list) = iface::read_iflist() {
            let now = now_unix();
            for i in &list {
                tr.observe(i, now);
            }
        }
    };
    resync(&mut tr);
    publish(tr.metrics());

    let s = unsafe { libc::socket(libc::PF_ROUTE, libc::SOCK_RAW | libc::SOCK_CLOEXEC, 0) };
    if s < 0 {
        eprintln!("ifwatch: route socket: {}", io::Error::last_os_error());
        return;
    }
    let filter: libc::c_uint = 1 << iface::RTM_IFINFO;
    unsafe {
        libc::setsockopt(
            s,
            libc::PF_ROUTE,
            ROUTE_MSGFILTER,
            &filter as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_uint>() as libc::socklen_t,
        );
    }
    let mut buf = vec![0u8; 4096];
    loop {
        let n = unsafe { libc::read(s, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
        if n < 0 {
            let e = io::Error::last_os_error();
            match e.raw_os_error() {
                Some(libc::EINTR) => continue,
                Some(libc::ENOBUFS) => {
                    tr.overflows += 1;
                    resync(&mut tr);
                    publish(tr.metrics());
                    continue;
                }
                _ => {
                    eprintln!("ifwatch: read: {}", e);
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    continue;
                }
            }
        }
        if let Some(mut info) = iface::parse_ifinfo(&buf[..n as usize]) {
            if info.name.is_empty() {
                match iface::index_to_name(info.index) {
                    Some(n) => info.name = n,
                    None => continue,
                }
            }
            tr.observe(&info, now_unix());
            publish(tr.metrics());
        }
    }
}

#[cfg(not(target_os = "openbsd"))]
pub fn run<F: Fn(Vec<Metric>)>(_publish: F) {}
