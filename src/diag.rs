//! Writes a local diagnostic bundle when a TX queue stall is detected.
//! Never transmits anything and never changes system state.
//!
//! Layout: <dir>/stall-<UTC>-<iface>q<queue>/ (mode 0700, files 0600)
//!   trigger.txt              detector state at onset
//!   NN-<command>.txt         date, sysctl kern.version, uptime, dmesg,
//!                            ifconfig -a, vmstat -i, netstat -m/-s/-idn
//!   kstat-all.txt            every kstat record (exporter reads /dev/kstat
//!                            itself; kstat(1) needs privileges we lack)
//!   messages-tail.txt        last 64 KiB of /var/log/messages
//!   snap-t{0,5,10}.txt       queue kstats + interrupts at +0/+5/+10s

use crate::intr;
use crate::kstat::{self, Kstat};
use crate::osutil::{fmt_utc_compact, fmt_utc_iso, now_unix};
use crate::stall::Event;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Config {
    pub dir: PathBuf,
    pub max_bundles: usize,
    pub max_bytes: u64,
    pub cooldown_secs: f64,
    pub log_file: Option<String>,
}

const COMMANDS: &[(&str, &str, &[&str])] = &[
    ("01-date", "/bin/date", &[]),
    ("02-kern.version", "/sbin/sysctl", &["kern.version"]),
    ("03-uptime", "/usr/bin/uptime", &[]),
    ("04-dmesg", "/sbin/dmesg", &[]),
    ("05-ifconfig-a", "/sbin/ifconfig", &["-a"]),
    ("06-vmstat-i", "/usr/bin/vmstat", &["-i"]),
    ("07-netstat-m", "/usr/bin/netstat", &["-m"]),
    ("08-netstat-s", "/usr/bin/netstat", &["-s"]),
    ("09-netstat-idn", "/usr/bin/netstat", &["-idn"]),
];

fn create_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

fn run_cmd(bin: &str, args: &[&str], timeout: Duration) -> String {
    let child = Command::new(bin)
        .args(args)
        .env_clear()
        .env("PATH", "/bin:/sbin:/usr/bin:/usr/sbin")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => return format!("exec {}: {}\n", bin, e),
    };
    // Read output on helper threads so a chatty command cannot block on a full pipe.
    let mut so = child.stdout.take().unwrap();
    let mut se = child.stderr.take().unwrap();
    let ho = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = so.read_to_end(&mut b);
        b
    });
    let he = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = se.read_to_end(&mut b);
        b
    });
    let start = Instant::now();
    let mut status = String::new();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                if !st.success() {
                    status = format!("\n[exit status: {}]\n", st);
                }
                break;
            }
            Ok(None) if start.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                status = format!("\n[killed after {:?}]\n", timeout);
                break;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => {
                status = format!("\n[wait error: {}]\n", e);
                break;
            }
        }
    }
    let mut out = String::from_utf8_lossy(&ho.join().unwrap_or_default()).into_owned();
    let err = he.join().unwrap_or_default();
    if !err.is_empty() {
        out.push_str("\n[stderr]\n");
        out.push_str(&String::from_utf8_lossy(&err));
    }
    out.push_str(&status);
    out
}

fn tail_file(path: &str, bytes: u64) -> String {
    let mut f = match File::open(path) {
        Ok(f) => f,
        Err(e) => return format!("open {}: {}\n", path, e),
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(bytes)));
    let mut b = Vec::new();
    let _ = f.read_to_end(&mut b);
    String::from_utf8_lossy(&b).into_owned()
}

fn queue_snapshot(ks: &mut Kstat) -> String {
    let mut s = format!("# captured {}\n", fmt_utc_iso(now_unix()));
    match ks.read_matching(|h| {
        h.name == "txq" || h.name == "rxq" || h.name.ends_with("-txq") || h.name.ends_with("-rxq")
    }) {
        Ok(recs) => {
            for r in &recs {
                s.push_str(&kstat::format_record(r));
            }
        }
        Err(e) => s.push_str(&format!("kstat read failed: {}\n", e)),
    }
    s.push_str("\n# interrupts (kern.intrcnt)\n");
    match intr::read() {
        Ok(v) => {
            for i in v {
                let name = match i.vector {
                    Some(vec) => format!("irq{}/{}", vec, i.name),
                    None => i.name.clone(),
                };
                s.push_str(&format!("{:<20} {:>20}\n", name, i.count));
            }
        }
        Err(e) => s.push_str(&format!("intrcnt read failed: {}\n", e)),
    }
    s
}

fn describe(events: &[Event]) -> String {
    let mut s = format!("bundle written by network_performance_exporter at {}\n", fmt_utc_iso(now_unix()));
    if events.is_empty() {
        s.push_str("manual capture (--diag-capture-now), no stall detected\n");
    }
    for e in events {
        if let Event::Onset {
            interface,
            queue,
            progress_last_seen_wall,
            detected_wall,
            oactive,
            qlen,
            maxqlen,
            qdrops_during_window,
        } = e
        {
            s.push_str(&format!(
                "stall onset {}:txq:{}\n  last progress seen: {}\n  detected:           {}\n  qlen/maxqlen:       {}/{}\n  oactive:            {}\n  qdrops in window:   {}\n",
                interface,
                queue,
                fmt_utc_iso(*progress_last_seen_wall),
                fmt_utc_iso(*detected_wall),
                qlen,
                maxqlen,
                oactive,
                qdrops_during_window
            ));
        }
    }
    s
}

fn write(dir: &Path, name: &str, body: &str) {
    match create_file(&dir.join(name)) {
        Ok(mut f) => {
            let _ = f.write_all(body.as_bytes());
        }
        Err(e) => eprintln!("diag: write {}: {}", name, e),
    }
}

pub fn capture(cfg: &Config, ks: &mut Kstat, events: &[Event]) -> io::Result<PathBuf> {
    let first = events.iter().find_map(|e| match e {
        Event::Onset { interface, queue, .. } => Some(format!("{}q{}", interface, queue)),
        _ => None,
    });
    let t0 = now_unix();
    let dir = cfg.dir.join(format!(
        "stall-{}-{}",
        fmt_utc_compact(t0),
        first.unwrap_or_else(|| "manual".into())
    ));
    DirBuilder::new().mode(0o700).create(&dir)?;

    write(&dir, "trigger.txt", &describe(events));
    write(&dir, "snap-t0.txt", &queue_snapshot(ks));
    let mut all = String::new();
    match ks.read_matching(|_| true) {
        Ok(recs) => {
            for r in &recs {
                all.push_str(&kstat::format_record(r));
            }
        }
        Err(e) => all.push_str(&format!("kstat read failed: {}\n", e)),
    }
    write(&dir, "kstat-all.txt", &all);
    for (name, bin, args) in COMMANDS {
        write(&dir, &format!("{}.txt", name), &run_cmd(bin, args, Duration::from_secs(20)));
    }
    if let Some(lf) = &cfg.log_file {
        write(&dir, "messages-tail.txt", &tail_file(lf, 64 * 1024));
    }
    for at in [5.0, 10.0] {
        let wait = t0 + at - now_unix();
        if wait > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(wait));
        }
        write(&dir, &format!("snap-t{}.txt", at as u32), &queue_snapshot(ks));
    }
    Ok(dir)
}

fn dir_size(p: &Path) -> u64 {
    fs::read_dir(p)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter_map(|e| e.metadata().ok())
                .map(|m| m.len())
                .sum()
        })
        .unwrap_or(0)
}

/// Remove oldest bundles beyond max count or total size. Never removes the newest.
pub fn prune(cfg: &Config) {
    let mut bundles: Vec<PathBuf> = match fs::read_dir(&cfg.dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.is_dir()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .map(|n| n.starts_with("stall-"))
                        .unwrap_or(false)
            })
            .collect(),
        Err(_) => return,
    };
    bundles.sort(); // names sort chronologically
    let mut total: u64 = bundles.iter().map(|b| dir_size(b)).sum();
    while bundles.len() > 1 && (bundles.len() > cfg.max_bundles || total > cfg.max_bytes) {
        let b = bundles.remove(0);
        total = total.saturating_sub(dir_size(&b));
        if let Err(e) = fs::remove_dir_all(&b) {
            eprintln!("diag: prune {}: {}", b.display(), e);
            break;
        }
        eprintln!("diag: pruned {}", b.display());
    }
}

/// Worker loop: one capture per batch of onset events, with a cooldown so
/// queues stalling together share one bundle.
pub fn run(cfg: Config, mut ks: Kstat, rx: Receiver<Vec<Event>>) {
    if let Err(e) = DirBuilder::new().mode(0o700).recursive(true).create(&cfg.dir) {
        eprintln!("diag: create {}: {}", cfg.dir.display(), e);
    }
    prune(&cfg);
    let mut last_capture = f64::NEG_INFINITY;
    while let Ok(mut events) = rx.recv() {
        // Coalesce onsets that arrive together.
        while let Ok(more) = rx.try_recv() {
            events.extend(more);
        }
        let now = now_unix();
        if now - last_capture < cfg.cooldown_secs {
            eprintln!(
                "diag: skipping capture, last one {:.0}s ago (cooldown {:.0}s)",
                now - last_capture,
                cfg.cooldown_secs
            );
            continue;
        }
        last_capture = now;
        match capture(&cfg, &mut ks, &events) {
            Ok(d) => eprintln!("diag: wrote {}", d.display()),
            Err(e) => eprintln!("diag: capture failed: {}", e),
        }
        prune(&cfg);
    }
}
