//! Load average, boot time/uptime, kernel identity, CPU counts.

use crate::metrics::Metric;
use crate::osutil::now_unix;
use crate::sysctl;
use libc::c_int;
use std::io;

const CTL_KERN: c_int = 1;
const CTL_VM: c_int = 2;
const CTL_HW: c_int = 6;
const KERN_OSRELEASE: c_int = 2;
const KERN_VERSION: c_int = 4;
const KERN_BOOTTIME: c_int = 21;
const VM_LOADAVG: c_int = 2;
const HW_NCPU: c_int = 3;
const HW_NCPUFOUND: c_int = 21;
const HW_NCPUONLINE: c_int = 25;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct LoadAvg {
    ldavg: [u32; 3],
    fscale: i64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Timeval {
    tv_sec: i64,
    tv_usec: i64,
}

#[derive(Debug, Default, PartialEq)]
pub struct KernelVersion {
    pub line: String,
    pub config: String,
    pub build: String,
    pub build_date: String,
}

/// Parse "OpenBSD 8.0-current (GENERIC.MP) #161: Thu Nov 19 16:27:25 CST 2026".
pub fn parse_version(v: &str) -> KernelVersion {
    let line = v.lines().next().unwrap_or("").trim().to_string();
    let config = line
        .split_once('(')
        .and_then(|(_, r)| r.split_once(')'))
        .map(|(c, _)| c.to_string())
        .unwrap_or_default();
    let (build, build_date) = match line.split_once('#') {
        Some((_, r)) => match r.split_once(':') {
            Some((b, d)) => (b.trim().to_string(), d.trim().to_string()),
            None => (r.trim().to_string(), String::new()),
        },
        None => (String::new(), String::new()),
    };
    KernelVersion {
        line,
        config,
        build,
        build_date,
    }
}

pub fn collect() -> io::Result<Vec<Metric>> {
    let la: LoadAvg = sysctl::read_struct(&[CTL_VM, VM_LOADAVG])?;
    let bt: Timeval = sysctl::read_struct(&[CTL_KERN, KERN_BOOTTIME])?;
    let release = sysctl::read_string(&[CTL_KERN, KERN_OSRELEASE], 64)?;
    let version = parse_version(&sysctl::read_string(&[CTL_KERN, KERN_VERSION], 512)?);
    let fscale = if la.fscale > 0 { la.fscale as f64 } else { 2048.0 };
    let boot = bt.tv_sec as f64 + bt.tv_usec as f64 / 1e6;

    let mut load = Metric::gauge("openbsd_net_system_load_average", "Load average (vm.loadavg)");
    for (i, p) in ["1m", "5m", "15m"].iter().enumerate() {
        load.push(&[("period", p)], la.ldavg[i] as f64 / fscale);
    }
    let mut ncpu = Metric::gauge("openbsd_net_system_cpus", "CPU counts: configured (hw.ncpu), found (hw.ncpufound), online (hw.ncpuonline)");
    for (kind, mib) in [("configured", HW_NCPU), ("found", HW_NCPUFOUND), ("online", HW_NCPUONLINE)] {
        if let Ok(n) = sysctl::read_int(&[CTL_HW, mib]) {
            ncpu.push(&[("kind", kind)], n as f64);
        }
    }
    Ok(vec![
        load,
        Metric::gauge("openbsd_net_system_boot_time_seconds", "Unix time the kernel booted (kern.boottime)")
            .with(&[], boot),
        Metric::gauge("openbsd_net_system_uptime_seconds", "Seconds since boot")
            .with(&[], (now_unix() - boot).max(0.0)),
        Metric::gauge("openbsd_net_system_kernel_info", "Running kernel identity from kern.osrelease and kern.version")
            .with(
                &[
                    ("release", &release),
                    ("config", &version.config),
                    ("build", &version.build),
                    ("build_date", &version.build_date),
                    ("version", &version.line),
                ],
                1.0,
            ),
        ncpu,
    ])
}
