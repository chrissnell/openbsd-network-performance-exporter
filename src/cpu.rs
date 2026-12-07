//! Per-CPU time via kern.cpustats.<n> (struct cpustats, <sys/sched.h>).
//! Kernel units are statclock ticks; exported as seconds = ticks / stathz.

use crate::metrics::Metric;
use crate::sysctl;
use libc::c_int;
use std::io;

const CTL_KERN: c_int = 1;
const CTL_HW: c_int = 6;
const KERN_CLOCKRATE: c_int = 12;
const KERN_CPUSTATS: c_int = 85;
const HW_NCPU: c_int = 3;
const CPUSTATES: usize = 6;
const CPUSTATS_ONLINE: u64 = 0x0001;

pub const MODES: [&str; CPUSTATES] = ["user", "nice", "system", "spin", "interrupt", "idle"];

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct CpuStats {
    pub cs_time: [u64; CPUSTATES],
    pub cs_flags: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ClockInfo {
    pub hz: c_int,
    pub tick: c_int,
    pub stathz: c_int,
    pub profhz: c_int,
}

pub struct Snapshot {
    pub stathz: u32,
    pub cpus: Vec<(u32, CpuStats)>,
}

pub fn read() -> io::Result<Snapshot> {
    let ci: ClockInfo = sysctl::read_struct(&[CTL_KERN, KERN_CLOCKRATE])?;
    let stathz = if ci.stathz > 0 { ci.stathz } else { ci.hz } as u32;
    let ncpu = sysctl::read_int(&[CTL_HW, HW_NCPU])?;
    let mut cpus = Vec::new();
    for i in 0..ncpu {
        // Disabled CPUs (e.g. hw.smt=0 siblings) may error; skip them.
        if let Ok(cs) = sysctl::read_struct::<CpuStats>(&[CTL_KERN, KERN_CPUSTATS, i]) {
            cpus.push((i as u32, cs));
        }
    }
    Ok(Snapshot { stathz, cpus })
}

pub fn to_metrics(s: &Snapshot) -> Vec<Metric> {
    let mut secs = Metric::counter(
        "openbsd_net_cpu_seconds_total",
        "CPU time per CPU and mode (kern.cpustats ticks / stathz)",
    );
    let mut online = Metric::gauge(
        "openbsd_net_cpu_online",
        "1 if the CPU is schedulable (CPUSTATS_ONLINE)",
    );
    let hz = s.stathz.max(1) as f64;
    for (n, cs) in &s.cpus {
        let cpu = n.to_string();
        for (i, mode) in MODES.iter().enumerate() {
            secs.push(&[("cpu", &cpu), ("mode", mode)], cs.cs_time[i] as f64 / hz);
        }
        online.push(&[("cpu", &cpu)], (cs.cs_flags & CPUSTATS_ONLINE != 0) as u8 as f64);
    }
    vec![
        secs,
        online,
        Metric::gauge("openbsd_net_cpu_stathz", "Statistics clock frequency used to convert ticks to seconds")
            .with(&[], s.stathz as f64),
    ]
}
