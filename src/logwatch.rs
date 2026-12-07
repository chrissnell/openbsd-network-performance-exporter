//! Counts network-relevant syslog events by fixed category. Message text
//! never becomes a label; `interface` is set only when the message names a
//! device that currently exists. Original event times are kept in
//! openbsd_net_log_event_last_timestamp_seconds; full text stays in syslog.

use crate::metrics::Metric;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;

pub const CATEGORIES: [&str; 6] = [
    "watchdog",
    "link",
    "reset",
    "enobufs",
    "mbuf",
    "driver_error",
];

#[derive(Debug, PartialEq)]
pub struct Parsed<'a> {
    pub stamp: &'a str,
    pub program: &'a str,
    pub msg: &'a str,
}

/// Split "Dec  7 14:15:13 host prog[pid]: msg".
pub fn parse_line(line: &str) -> Option<Parsed<'_>> {
    if line.len() < 16 || !line.is_char_boundary(15) {
        return None;
    }
    let stamp = &line[..15];
    let rest = line[16..].trim_start();
    let (_host, rest) = rest.split_once(' ')?;
    let (prog, msg) = rest.split_once(": ").unwrap_or((rest, ""));
    let program = prog.split('[').next().unwrap_or(prog);
    Some(Parsed {
        stamp,
        program,
        msg,
    })
}

/// Device named at the start of a kernel message ("ix0: Watchdog timeout").
pub fn leading_device(msg: &str) -> Option<&str> {
    let tok = msg.split_whitespace().next()?;
    let dev = tok.strip_suffix(':')?;
    if crate::osutil::looks_like_device(dev) {
        Some(dev)
    } else {
        None
    }
}

pub fn classify(p: &Parsed) -> Vec<&'static str> {
    let m = p.msg.to_ascii_lowercase();
    let kernel = p.program == "/bsd";
    let mut out = Vec::new();
    if m.contains("no buffer space available") || m.contains("enobufs") {
        out.push("enobufs");
    }
    if m.contains("mclpools") || m.contains("out of mbuf") || (m.contains("mbuf") && (m.contains("fail") || m.contains("limit") || m.contains("exhaust"))) {
        out.push("mbuf");
    }
    if kernel {
        if m.contains("watchdog") || m.contains("device timeout") || m.contains("tx timeout") {
            out.push("watchdog");
        }
        if m.contains("link state") || m.contains("link up") || m.contains("link down") || m.contains("no carrier") {
            out.push("link");
        }
        if m.contains("resetting") || m.contains(" reset") {
            out.push("reset");
        }
        if leading_device(p.msg).is_some()
            && ["error", "critical", "unable to", "could not", "failed", "fault"]
                .iter()
                .any(|w| m.contains(w))
        {
            out.push("driver_error");
        }
    }
    out
}

/// Syslog local time ("Dec  7 14:15:13", no year) to Unix time. Picks the
/// year that does not put the event more than a day in the future.
pub fn parse_stamp(stamp: &str, now: f64) -> Option<f64> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut it = stamp.split_whitespace();
    let mname = it.next()?;
    let mon = MONTHS.iter().position(|m| *m == mname)? as i32;
    let day: i32 = it.next()?.parse().ok()?;
    let mut hms = it.next()?.split(':').map(|x| x.parse::<i32>().ok());
    let (h, mi, s) = (hms.next()??, hms.next()??, hms.next()??);
    let now_t = now as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&now_t, &mut tm) };
    let mut year = tm.tm_year;
    for _ in 0..2 {
        let mut t: libc::tm = unsafe { std::mem::zeroed() };
        t.tm_year = year;
        t.tm_mon = mon;
        t.tm_mday = day;
        t.tm_hour = h;
        t.tm_min = mi;
        t.tm_sec = s;
        t.tm_isdst = -1;
        let ts = unsafe { libc::mktime(&mut t) } as f64;
        if ts <= now + 86_400.0 {
            return Some(ts);
        }
        year -= 1;
    }
    None
}

#[derive(Default)]
pub struct Counts {
    // (category, interface) -> (count, last event time)
    pub by_key: BTreeMap<(String, String), (u64, f64)>,
}

impl Counts {
    pub fn ingest<F: Fn(&str) -> bool>(&mut self, line: &str, now: f64, iface_exists: F) {
        let p = match parse_line(line) {
            Some(p) => p,
            None => return,
        };
        if p.program == "network_performance_exporter" {
            return;
        }
        let cats = classify(&p);
        if cats.is_empty() {
            return;
        }
        let iface = leading_device(p.msg)
            .filter(|d| iface_exists(d))
            .unwrap_or("")
            .to_string();
        let ts = parse_stamp(p.stamp, now).unwrap_or(now);
        for c in cats {
            let e = self
                .by_key
                .entry((c.to_string(), iface.clone()))
                .or_insert((0, 0.0));
            e.0 += 1;
            e.1 = e.1.max(ts);
        }
    }

    pub fn metrics(&self) -> Vec<Metric> {
        let mut n = Metric::counter(
            "openbsd_net_log_events_total",
            "Syslog lines matching a network event category since exporter start",
        );
        let mut t = Metric::gauge(
            "openbsd_net_log_event_last_timestamp_seconds",
            "Original syslog timestamp of the most recent event in this category",
        );
        // Always expose every category so absent() and rate() behave.
        for c in CATEGORIES {
            if !self.by_key.keys().any(|(k, _)| k == c) {
                n.push(&[("category", c), ("interface", "")], 0.0);
            }
        }
        for ((c, i), (count, ts)) in &self.by_key {
            n.push(&[("category", c), ("interface", i)], *count as f64);
            t.push(&[("category", c), ("interface", i)], *ts);
        }
        vec![n, t]
    }
}

/// Follows a log file across newsyslog rotation. Starts at end of file.
pub struct Tailer {
    path: String,
    file: Option<File>,
    ino: u64,
    pos: u64,
    partial: String,
}

impl Tailer {
    pub fn new(path: &str) -> Self {
        let mut t = Tailer {
            path: path.to_string(),
            file: None,
            ino: 0,
            pos: 0,
            partial: String::new(),
        };
        if let Ok(f) = File::open(path) {
            if let Ok(md) = f.metadata() {
                t.ino = md.ino();
                t.pos = md.len();
            }
            t.file = Some(f);
        }
        t
    }

    fn drain(&mut self, out: &mut Vec<String>) -> io::Result<()> {
        let f = match self.file.as_mut() {
            Some(f) => f,
            None => return Ok(()),
        };
        f.seek(SeekFrom::Start(self.pos))?;
        let mut buf = Vec::new();
        // Bound one poll's work; the rest is read next time.
        f.take(4 << 20).read_to_end(&mut buf)?;
        self.pos += buf.len() as u64;
        self.partial.push_str(&String::from_utf8_lossy(&buf));
        while let Some(nl) = self.partial.find('\n') {
            out.push(self.partial[..nl].to_string());
            self.partial.drain(..=nl);
        }
        Ok(())
    }

    /// New complete lines since the last call.
    pub fn poll(&mut self) -> io::Result<Vec<String>> {
        let mut out = Vec::new();
        match std::fs::metadata(&self.path) {
            Ok(md) if md.ino() != self.ino || self.file.is_none() => {
                // Rotated (or appeared): finish the old file, then start the new one at 0.
                self.drain(&mut out)?;
                self.file = Some(File::open(&self.path)?);
                self.ino = md.ino();
                self.pos = 0;
                self.partial.clear();
            }
            Ok(md) if md.len() < self.pos => {
                self.pos = 0;
                self.partial.clear();
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(e),
        }
        self.drain(&mut out)?;
        Ok(out)
    }
}
