mod common;

use common::*;
use openbsd_network_performance_exporter::kstat::Record;
use openbsd_network_performance_exporter::metrics::render;
use openbsd_network_performance_exporter::stall::{samples_from_records, Config, Detector, Event};

fn cfg() -> Config {
    Config {
        hold_secs: 45.0,
        max_gap_secs: 15.0,
    }
}

struct Q {
    id: u64,
    pkts: u64,
    drops: u64,
    qlen: u64,
    drv: Option<u64>,
    oactive: bool,
}

impl Q {
    fn healthy() -> Self {
        Q { id: 10, pkts: 1000, drops: 0, qlen: 3, drv: Some(900), oactive: false }
    }
    fn recs(&self) -> Vec<Record> {
        let mut v = vec![txq(self.id, "ix0", 2, self.pkts, self.drops, self.qlen, self.oactive)];
        if let Some(d) = self.drv {
            v.push(drv_txq(self.id + 100, "ix0", 2, d));
        }
        v
    }
}

fn step(d: &mut Detector, t: f64, q: &Q) -> Vec<Event> {
    d.update(t, 1_700_000_000.0 + t, &samples_from_records(&q.recs()))
}

fn run_stalled(d: &mut Detector, q: &mut Q, from: f64, to: f64) -> Vec<Event> {
    let mut ev = Vec::new();
    let mut t = from;
    while t <= to {
        q.drops += 10;
        ev.extend(step(d, t, q));
        t += 5.0;
    }
    ev
}

#[test]
fn detects_stall_after_hold_time_with_oactive_false() {
    let mut d = Detector::new(cfg());
    let mut q = Q::healthy();
    step(&mut d, 0.0, &q);
    q.pkts += 50;
    q.drv = Some(950);
    step(&mut d, 5.0, &q);
    // Wedge: queue full, nothing moves, drops climb.
    q.qlen = 255;
    let early = run_stalled(&mut d, &mut q, 10.0, 45.0);
    assert!(early.is_empty(), "fired before hold time: {:?}", early);
    let ev = run_stalled(&mut d, &mut q, 50.0, 50.0);
    assert_eq!(ev.len(), 1);
    match &ev[0] {
        Event::Onset { interface, queue, oactive, progress_last_seen_wall, .. } => {
            assert_eq!((interface.as_str(), *queue, *oactive), ("ix0", 2, false));
            assert_eq!(*progress_last_seen_wall, 1_700_000_005.0);
        }
        e => panic!("unexpected {:?}", e),
    }
    assert!(d.is_active("ix0", 2));
    let out = render(&d.metrics());
    assert!(out.contains(r#"openbsd_net_txq_stall_active{interface="ix0",queue="2"} 1"#));
    assert!(out.contains(r#"openbsd_net_txq_stall_incidents_total{interface="ix0",queue="2"} 1"#));
    assert!(out.contains(r#"openbsd_net_txq_stall_duration_seconds{interface="ix0",queue="2"} 45"#));

    // Only one onset per incident.
    assert!(run_stalled(&mut d, &mut q, 55.0, 120.0).is_empty());

    // Progress resumes -> recovered, rearmed.
    q.pkts += 1;
    q.qlen = 10;
    let ev = step(&mut d, 125.0, &q);
    assert!(matches!(ev[0], Event::Recovered { reason: "progress resumed", .. }));
    assert!(!d.is_active("ix0", 2));
    q.qlen = 255;
    let ev = run_stalled(&mut d, &mut q, 130.0, 180.0);
    assert_eq!(ev.iter().filter(|e| matches!(e, Event::Onset { .. })).count(), 1);
    assert!(render(&d.metrics()).contains(r#"openbsd_net_txq_stall_incidents_total{interface="ix0",queue="2"} 2"#));
}

#[test]
fn also_detects_with_oactive_true() {
    let mut d = Detector::new(cfg());
    let mut q = Q { qlen: 255, oactive: true, ..Q::healthy() };
    step(&mut d, 0.0, &q);
    let ev = run_stalled(&mut d, &mut q, 5.0, 50.0);
    assert!(matches!(ev.as_slice(), [Event::Onset { oactive: true, .. }]));
}

#[test]
fn no_stall_when_drops_do_not_increase() {
    let mut d = Detector::new(cfg());
    let q = Q { qlen: 255, ..Q::healthy() };
    for i in 0..30 {
        assert!(step(&mut d, i as f64 * 5.0, &q).is_empty());
    }
}

#[test]
fn no_stall_when_driver_still_transmits() {
    let mut d = Detector::new(cfg());
    let mut q = Q { qlen: 255, ..Q::healthy() };
    for i in 0..30 {
        q.drops += 10;
        q.drv = q.drv.map(|v| v + 1);
        assert!(step(&mut d, i as f64 * 5.0, &q).is_empty());
    }
}

#[test]
fn no_stall_when_queue_not_full() {
    let mut d = Detector::new(cfg());
    let mut q = Q { qlen: 254, ..Q::healthy() };
    for i in 0..30 {
        q.drops += 10;
        assert!(step(&mut d, i as f64 * 5.0, &q).is_empty());
    }
}

#[test]
fn works_without_driver_level_counters() {
    let mut d = Detector::new(cfg());
    let mut q = Q { qlen: 255, drv: None, ..Q::healthy() };
    step(&mut d, 0.0, &q);
    let ev = run_stalled(&mut d, &mut q, 5.0, 50.0);
    assert_eq!(ev.len(), 1);
}

#[test]
fn sample_gap_restarts_window() {
    let mut d = Detector::new(cfg());
    let mut q = Q { qlen: 255, ..Q::healthy() };
    step(&mut d, 0.0, &q);
    assert!(run_stalled(&mut d, &mut q, 5.0, 30.0).is_empty());
    // 60s gap (exporter stalled / missed samples): no continuity claimed.
    assert!(run_stalled(&mut d, &mut q, 90.0, 130.0).is_empty());
    assert_eq!(run_stalled(&mut d, &mut q, 135.0, 135.0).len(), 1);
}

#[test]
fn counter_reset_ends_stall_and_does_not_fire() {
    let mut d = Detector::new(cfg());
    let mut q = Q { qlen: 255, ..Q::healthy() };
    step(&mut d, 0.0, &q);
    assert_eq!(run_stalled(&mut d, &mut q, 5.0, 50.0).len(), 1);
    // Interface reset / reboot: counters drop to zero, queue empties.
    q.pkts = 0;
    q.drops = 0;
    q.drv = Some(0);
    q.qlen = 0;
    let ev = step(&mut d, 55.0, &q);
    assert!(matches!(ev.as_slice(), [Event::Recovered { reason: "counter reset", .. }]));
    // A full but frozen queue right after a reset still needs the full hold time.
    q.qlen = 255;
    assert!(run_stalled(&mut d, &mut q, 60.0, 95.0).is_empty());
    assert_eq!(run_stalled(&mut d, &mut q, 100.0, 100.0).len(), 1);
}

#[test]
fn kstat_id_change_is_a_reset() {
    let mut d = Detector::new(cfg());
    let mut q = Q { qlen: 255, ..Q::healthy() };
    step(&mut d, 0.0, &q);
    run_stalled(&mut d, &mut q, 5.0, 30.0);
    q.id = 77;
    assert!(run_stalled(&mut d, &mut q, 35.0, 75.0).is_empty());
}

#[test]
fn queues_are_discovered_dynamically_and_independently() {
    let mut d = Detector::new(cfg());
    let mut stalled_drops = 0;
    for i in 0..12u64 {
        let t = i as f64 * 5.0;
        stalled_drops += 10;
        let mut recs = Vec::new();
        // ix0 with 6 queues; only queue 5 stalls. ix1 with 2 healthy queues.
        for q in 0..6u32 {
            let (p, dr, ql) = if q == 5 { (10, stalled_drops, 255) } else { (100 + i, 0, 1) };
            recs.push(txq(q as u64 + 1, "ix0", q, p, dr, ql, false));
            recs.push(drv_txq(q as u64 + 50, "ix0", q, p));
        }
        for q in 0..2u32 {
            recs.push(txq(q as u64 + 20, "ix1", q, 5 + i, 0, 0, false));
        }
        d.update(t, t, &samples_from_records(&recs));
    }
    assert!(d.is_active("ix0", 5));
    for q in 0..5 {
        assert!(!d.is_active("ix0", q));
    }
    let out = render(&d.metrics());
    assert!(out.contains(r#"openbsd_net_txq_stall_active{interface="ix1",queue="1"} 0"#));
    assert_eq!(out.matches("openbsd_net_txq_stall_active{").count(), 8);
}
