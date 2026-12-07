use openbsd_network_performance_exporter::{
    cpu, diag, iface, ifwatch, intr, kstat, logwatch, mbstat, netq, osutil, pf, pool,
    registry::Registry, stall, system,
};
use std::collections::BTreeSet;
use std::os::unix::io::RawFd;
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tiny_http::{Method, Response, Server};

const USAGE: &str = "usage: openbsd-network-performance-exporter [options]
  --listen HOST:PORT        HTTP listen address (default 127.0.0.1:9108)
  --kstat-fd N              inherited read-only /dev/kstat descriptor
  --pf-fd N                 inherited read-only /dev/pf descriptor
  --fast-interval SECS      queues, NIC, interrupts, CPU, interfaces (default 5)
  --slow-interval SECS      pf, mbuf, pools (default 15)
  --log-file PATH|none      syslog file to watch (default /var/log/messages)
  --no-stall-detect         disable the TX queue stall detector
  --stall-hold SECS         seconds conditions must hold (default 45)
  --diag-dir PATH           write diagnostic bundles here on stall (default off)
  --diag-max-bundles N      keep at most N bundles (default 50)
  --diag-max-mb N           keep at most N MiB of bundles (default 512)
  --diag-cooldown SECS      minimum time between bundles (default 300)
  --once                    collect once, print metrics, exit
  --diag-capture-now        write one diagnostic bundle to --diag-dir and exit";

struct Opts {
    listen: String,
    kstat_fd: Option<RawFd>,
    pf_fd: Option<RawFd>,
    fast: f64,
    slow: f64,
    log_file: Option<String>,
    stall: bool,
    stall_hold: f64,
    diag_dir: Option<PathBuf>,
    diag_max_bundles: usize,
    diag_max_mb: u64,
    diag_cooldown: f64,
    once: bool,
    capture_now: bool,
}

fn parse_args() -> Opts {
    let mut o = Opts {
        listen: "127.0.0.1:9108".into(),
        kstat_fd: None,
        pf_fd: None,
        fast: 5.0,
        slow: 15.0,
        log_file: Some("/var/log/messages".into()),
        stall: true,
        stall_hold: 45.0,
        diag_dir: None,
        diag_max_bundles: 50,
        diag_max_mb: 512,
        diag_cooldown: 300.0,
        once: false,
        capture_now: false,
    };
    let mut args = std::env::args().skip(1);
    fn val(args: &mut impl Iterator<Item = String>, flag: &str) -> String {
        args.next().unwrap_or_else(|| {
            eprintln!("{} requires a value\n{}", flag, USAGE);
            std::process::exit(2)
        })
    }
    fn num<T: std::str::FromStr>(s: String, flag: &str) -> T {
        s.parse().unwrap_or_else(|_| {
            eprintln!("{}: invalid value {:?}", flag, s);
            std::process::exit(2)
        })
    }
    while let Some(a) = args.next() {
        match a.as_str() {
            "--listen" => o.listen = val(&mut args, &a),
            "--kstat-fd" => o.kstat_fd = Some(num(val(&mut args, &a), &a)),
            "--pf-fd" => o.pf_fd = Some(num(val(&mut args, &a), &a)),
            "--fast-interval" => o.fast = num(val(&mut args, &a), &a),
            "--slow-interval" => o.slow = num(val(&mut args, &a), &a),
            "--log-file" => {
                let v = val(&mut args, &a);
                o.log_file = if v == "none" { None } else { Some(v) };
            }
            "--no-stall-detect" => o.stall = false,
            "--stall-hold" => o.stall_hold = num(val(&mut args, &a), &a),
            "--diag-dir" => o.diag_dir = Some(PathBuf::from(val(&mut args, &a))),
            "--diag-max-bundles" => o.diag_max_bundles = num(val(&mut args, &a), &a),
            "--diag-max-mb" => o.diag_max_mb = num(val(&mut args, &a), &a),
            "--diag-cooldown" => o.diag_cooldown = num(val(&mut args, &a), &a),
            "--once" => o.once = true,
            "--diag-capture-now" => o.capture_now = true,
            "-h" | "--help" => {
                eprintln!("{}", USAGE);
                std::process::exit(0);
            }
            other => {
                eprintln!("unknown argument: {}\n{}", other, USAGE);
                std::process::exit(2);
            }
        }
    }
    if o.fast < 1.0 || o.slow < 1.0 {
        eprintln!("intervals must be >= 1s");
        std::process::exit(2);
    }
    o
}

/// Runs `f` every `period`, on a fixed schedule (no drift from run time).
fn every<F: FnMut()>(period: f64, mut f: F) -> ! {
    let period = Duration::from_secs_f64(period);
    let mut next = Instant::now();
    loop {
        f();
        next += period;
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else {
            next = now; // fell behind; don't burst
        }
    }
}

struct Fast {
    ks: Option<kstat::Kstat>,
    kstat_fd: Option<RawFd>,
    detector: Option<stall::Detector>,
    diag_tx: Option<Sender<Vec<stall::Event>>>,
    t0: Instant,
}

impl Fast {
    fn tick(&mut self, reg: &Registry) {
        // kstat queues first and interrupts right after, so they line up in time.
        let t = Instant::now();
        if self.ks.is_none() {
            match kstat::Kstat::open(self.kstat_fd.take()) {
                Ok(k) => self.ks = Some(k),
                Err(e) => {
                    reg.set("kstat", Err(format!("open /dev/kstat: {}", e)), t);
                }
            }
        }
        let mut netifs = BTreeSet::new();
        if let Some(ks) = self.ks.as_mut() {
            match ks.read_matching(|h| kstat::is_wanted(&h.provider, &h.name)) {
                Ok(recs) => {
                    let mono = self.t0.elapsed().as_secs_f64();
                    let wall = osutil::now_unix();
                    for r in &recs {
                        if r.name == "txq" {
                            netifs.insert(r.provider.clone());
                        }
                    }
                    reg.set("kstat", Ok(netq::to_metrics(&recs)), t);
                    if let Some(det) = self.detector.as_mut() {
                        let ts = Instant::now();
                        let events = det.update(mono, wall, &stall::samples_from_records(&recs));
                        log_events(&events);
                        let onsets: Vec<_> = events
                            .into_iter()
                            .filter(|e| matches!(e, stall::Event::Onset { .. }))
                            .collect();
                        if !onsets.is_empty() {
                            if let Some(tx) = &self.diag_tx {
                                let _ = tx.send(onsets);
                            }
                        }
                        reg.set("stall", Ok(det.metrics()), ts);
                    }
                }
                Err(e) => {
                    reg.set("kstat", Err(e.to_string()), t);
                    if self.detector.is_some() {
                        reg.set("stall", Err("no kstat data this cycle".into()), t);
                    }
                }
            }
        }

        let t = Instant::now();
        reg.set(
            "intr",
            intr::read()
                .map(|v| intr::to_metrics(&v, &netifs))
                .map_err(|e| e.to_string()),
            t,
        );
        let t = Instant::now();
        reg.set(
            "iface",
            iface::read().map(|s| iface::to_metrics(&s)).map_err(|e| e.to_string()),
            t,
        );
        let t = Instant::now();
        reg.set(
            "cpu",
            cpu::read().map(|s| cpu::to_metrics(&s)).map_err(|e| e.to_string()),
            t,
        );
        let t = Instant::now();
        reg.set("system", system::collect().map_err(|e| e.to_string()), t);
    }
}

fn log_events(events: &[stall::Event]) {
    for e in events {
        match e {
            stall::Event::Onset {
                interface,
                queue,
                progress_last_seen_wall,
                oactive,
                qlen,
                maxqlen,
                qdrops_during_window,
                ..
            } => eprintln!(
                "STALL onset {}:txq:{} last_progress={} qlen={}/{} oactive={} qdrops_in_window={}",
                interface,
                queue,
                osutil::fmt_utc_iso(*progress_last_seen_wall),
                qlen,
                maxqlen,
                oactive,
                qdrops_during_window
            ),
            stall::Event::Recovered {
                interface,
                queue,
                duration_secs,
                reason,
            } => eprintln!(
                "STALL recovered {}:txq:{} after {:.0}s ({})",
                interface, queue, duration_secs, reason
            ),
        }
    }
}

struct Slow {
    pf: Option<pf::Pf>,
    pf_fd: Option<RawFd>,
}

impl Slow {
    fn tick(&mut self, reg: &Registry) {
        let t = Instant::now();
        if self.pf.is_none() {
            match pf::Pf::open(self.pf_fd.take()) {
                Ok(p) => self.pf = Some(p),
                Err(e) => reg.set("pf", Err(format!("open /dev/pf: {}", e)), t),
            }
        }
        if let Some(p) = &self.pf {
            reg.set(
                "pf",
                p.status()
                    .map(|s| pf::to_metrics(&s, &p.limits()))
                    .map_err(|e| e.to_string()),
                t,
            );
        }
        let t = Instant::now();
        reg.set(
            "mbstat",
            mbstat::read()
                .map(|m| mbstat::to_metrics(&m))
                .map_err(|e| e.to_string()),
            t,
        );
        let t = Instant::now();
        reg.set(
            "pool",
            pool::enumerate()
                .map(|pools| {
                    let mut m = pool::to_metrics(&pools);
                    m.push(pool::network_memory(&pools, pool::read_maxclusters().ok()));
                    m
                })
                .map_err(|e| e.to_string()),
            t,
        );
    }
}

fn iface_exists(name: &str) -> bool {
    let c = match std::ffi::CString::new(name) {
        Ok(c) => c,
        Err(_) => return false,
    };
    unsafe { libc::if_nametoindex(c.as_ptr()) != 0 }
}

fn main() {
    let o = parse_args();
    // Diagnostic bundles and anything else we create stay private.
    unsafe { libc::umask(0o077) };

    if o.capture_now {
        let dir = o.diag_dir.clone().unwrap_or_else(|| {
            eprintln!("--diag-capture-now requires --diag-dir");
            std::process::exit(2)
        });
        let cfg = diag::Config {
            dir,
            max_bundles: o.diag_max_bundles.max(1),
            max_bytes: o.diag_max_mb * 1024 * 1024,
            cooldown_secs: 0.0,
            log_file: o.log_file.clone(),
        };
        let mut ks = kstat::Kstat::open(o.kstat_fd).unwrap_or_else(|e| {
            eprintln!("kstat: {}", e);
            std::process::exit(1)
        });
        let _ = std::fs::DirBuilder::new().recursive(true).create(&cfg.dir);
        match diag::capture(&cfg, &mut ks, &[]) {
            Ok(d) => println!("{}", d.display()),
            Err(e) => {
                eprintln!("capture failed: {}", e);
                std::process::exit(1)
            }
        }
        diag::prune(&cfg);
        return;
    }

    let reg = Arc::new(Registry::default());
    let kstat_fd = o.kstat_fd;

    let diag_tx = match (&o.diag_dir, o.stall, o.once) {
        (Some(dir), true, false) => {
            let cfg = diag::Config {
                dir: dir.clone(),
                max_bundles: o.diag_max_bundles.max(1),
                max_bytes: o.diag_max_mb * 1024 * 1024,
                cooldown_secs: o.diag_cooldown,
                log_file: o.log_file.clone(),
            };
            // The diag worker gets its own kstat handle (dup of the same fd).
            match kstat::Kstat::open(kstat_fd).and_then(|k| k.try_clone().map(|c| (k, c))) {
                Ok((main_ks, diag_ks)) => {
                    let (tx, rx) = mpsc::channel();
                    std::thread::spawn(move || diag::run(cfg, diag_ks, rx));
                    Some((tx, Some(main_ks)))
                }
                Err(e) => {
                    eprintln!("diag disabled: kstat: {}", e);
                    None
                }
            }
        }
        _ => None,
    };
    let (diag_sender, pre_ks) = match diag_tx {
        Some((tx, ks)) => (Some(tx), ks),
        None => (None, None),
    };

    let mut fast = Fast {
        kstat_fd: if pre_ks.is_some() { None } else { kstat_fd },
        ks: pre_ks,
        detector: if o.stall {
            Some(stall::Detector::new(stall::Config {
                hold_secs: o.stall_hold,
                max_gap_secs: (o.fast * 3.0).max(15.0),
            }))
        } else {
            None
        },
        diag_tx: diag_sender,
        t0: Instant::now(),
    };
    let mut slow = Slow {
        pf: None,
        pf_fd: o.pf_fd,
    };

    if o.once {
        fast.tick(&reg);
        slow.tick(&reg);
        print!("{}", reg.render());
        return;
    }

    {
        let reg = reg.clone();
        let period = o.fast;
        std::thread::spawn(move || every(period, || fast.tick(&reg)));
    }
    {
        let reg = reg.clone();
        let period = o.slow;
        std::thread::spawn(move || every(period, || slow.tick(&reg)));
    }
    if let Some(path) = o.log_file.clone() {
        let reg = reg.clone();
        let period = o.fast;
        std::thread::spawn(move || {
            let mut tail = logwatch::Tailer::new(&path);
            let mut counts = logwatch::Counts::default();
            every(period, || {
                let t = Instant::now();
                let res = tail.poll().map(|lines| {
                    let now = osutil::now_unix();
                    for l in &lines {
                        counts.ingest(l, now, iface_exists);
                    }
                    counts.metrics()
                });
                reg.set("logwatch", res.map_err(|e| format!("{}: {}", path, e)), t);
            })
        });
    }
    {
        let reg = reg.clone();
        std::thread::spawn(move || {
            ifwatch::run(|m| reg.set("ifwatch", Ok(m), Instant::now()));
        });
    }

    let server = Server::http(&o.listen).unwrap_or_else(|e| {
        eprintln!("bind {}: {}", o.listen, e);
        std::process::exit(1);
    });
    eprintln!("listening on http://{}/metrics", o.listen);

    for mut req in server.incoming_requests() {
        if req.method() != &Method::Get || req.url() != "/metrics" {
            let _ = req.respond(Response::from_string("not found").with_status_code(404));
            continue;
        }
        let mut _body = Vec::new();
        let _ = req.as_reader().read_to_end(&mut _body);
        let resp = Response::from_string(reg.render()).with_header(
            "Content-Type: text/plain; version=0.0.4; charset=utf-8"
                .parse::<tiny_http::Header>()
                .unwrap(),
        );
        let _ = req.respond(resp);
    }
}
