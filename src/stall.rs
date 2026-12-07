//! Persistent transmit queue stall detector.
//!
//! A queue is stalled once, continuously for at least `hold` seconds:
//!   1. qlen >= maxqlen (and maxqlen > 0)
//!   2. the driver TX packet counter has not advanced (skipped if the driver
//!      exports no <drv>-txq kstat)
//!   3. the ifq software TX packet counter has not advanced
//! and the ifq qdrops counter increased over that window.
//! oactive is recorded but not required.
//!
//! A gap between samples longer than `max_gap` restarts the observation
//! window. Any counter going backwards or the kstat id changing (queue
//! recreated, interface reset, reboot) ends an active stall and restarts.

use crate::kstat::Record;
use crate::metrics::Metric;
use crate::netq::{classify, Class};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub kstat_id: u64,
    pub sw_packets: u64,
    pub sw_qdrops: u64,
    pub qlen: u64,
    pub maxqlen: u64,
    pub oactive: bool,
    pub drv_packets: Option<u64>,
}

pub type QueueKey = (String, u32);

/// Join ifq txq and driver txq records into per-queue samples.
pub fn samples_from_records(records: &[Record]) -> BTreeMap<QueueKey, Sample> {
    let mut drv: BTreeMap<QueueKey, u64> = BTreeMap::new();
    for r in records {
        if classify(r) == Some(Class::DrvTx) {
            if let Some(p) = r.get_u64("packets") {
                drv.insert((r.provider.clone(), r.unit), p);
            }
        }
    }
    let mut out = BTreeMap::new();
    for r in records {
        if classify(r) != Some(Class::SoftTx) {
            continue;
        }
        let key = (r.provider.clone(), r.unit);
        let (Some(p), Some(d), Some(ql), Some(mq)) = (
            r.get_u64("packets"),
            r.get_u64("qdrops"),
            r.get_u64("qlen"),
            r.get_u64("maxqlen"),
        ) else {
            continue;
        };
        out.insert(
            key.clone(),
            Sample {
                kstat_id: r.id,
                sw_packets: p,
                sw_qdrops: d,
                qlen: ql,
                maxqlen: mq,
                oactive: r.get_u64("oactive").unwrap_or(0) != 0,
                drv_packets: drv.get(&key).copied(),
            },
        );
    }
    out
}

#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub hold_secs: f64,
    pub max_gap_secs: f64,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            hold_secs: 45.0,
            max_gap_secs: 15.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Onset {
        interface: String,
        queue: u32,
        /// wall-clock time of the last sample that still showed progress
        progress_last_seen_wall: f64,
        detected_wall: f64,
        oactive: bool,
        qlen: u64,
        maxqlen: u64,
        qdrops_during_window: u64,
    },
    Recovered {
        interface: String,
        queue: u32,
        duration_secs: f64,
        reason: &'static str,
    },
}

#[derive(Clone, Copy, Debug)]
struct Candidate {
    since_mono: f64,
    since_wall: f64,
    start_qdrops: u64,
}

#[derive(Clone, Copy, Debug)]
struct Active {
    since_mono: f64,
}

#[derive(Clone, Debug)]
struct QState {
    last: Sample,
    last_mono: f64,
    last_wall: f64,
    candidate: Option<Candidate>,
    active: Option<Active>,
    incidents: u64,
    last_duration: f64,
    last_onset_wall: f64,
    seen_in_last_update: bool,
}

pub struct Detector {
    cfg: Config,
    queues: BTreeMap<QueueKey, QState>,
    last_mono: f64,
}

impl Detector {
    pub fn new(cfg: Config) -> Self {
        Detector {
            cfg,
            queues: BTreeMap::new(),
            last_mono: 0.0,
        }
    }

    pub fn update(&mut self, mono: f64, wall: f64, samples: &BTreeMap<QueueKey, Sample>) -> Vec<Event> {
        let mut events = Vec::new();
        self.last_mono = mono;
        for st in self.queues.values_mut() {
            st.seen_in_last_update = false;
        }
        for (key, s) in samples {
            let st = match self.queues.get_mut(key) {
                Some(st) => st,
                None => {
                    self.queues.insert(
                        key.clone(),
                        QState {
                            last: *s,
                            last_mono: mono,
                            last_wall: wall,
                            candidate: None,
                            active: None,
                            incidents: 0,
                            last_duration: 0.0,
                            last_onset_wall: 0.0,
                            seen_in_last_update: true,
                        },
                    );
                    continue;
                }
            };
            st.seen_in_last_update = true;
            let prev = st.last;
            let gap = mono - st.last_mono;

            let went_backwards = s.kstat_id != prev.kstat_id
                || s.sw_packets < prev.sw_packets
                || s.sw_qdrops < prev.sw_qdrops
                || matches!((s.drv_packets, prev.drv_packets), (Some(a), Some(b)) if a < b);

            if went_backwards {
                if let Some(a) = st.active.take() {
                    let d = mono - a.since_mono;
                    st.last_duration = d;
                    events.push(Event::Recovered {
                        interface: key.0.clone(),
                        queue: key.1,
                        duration_secs: d,
                        reason: "counter reset",
                    });
                }
                st.candidate = None;
            } else if gap > self.cfg.max_gap_secs {
                // Missing samples: we cannot claim continuity across the gap.
                st.candidate = None;
            } else {
                let drv_flat = match (s.drv_packets, prev.drv_packets) {
                    (Some(a), Some(b)) => a == b,
                    (None, None) => true,
                    _ => false,
                };
                let holds = s.maxqlen > 0
                    && s.qlen >= s.maxqlen
                    && s.sw_packets == prev.sw_packets
                    && drv_flat;

                if let Some(a) = st.active {
                    if !holds {
                        let d = mono - a.since_mono;
                        st.active = None;
                        st.last_duration = d;
                        events.push(Event::Recovered {
                            interface: key.0.clone(),
                            queue: key.1,
                            duration_secs: d,
                            reason: "progress resumed",
                        });
                    }
                } else if holds {
                    let c = *st.candidate.get_or_insert(Candidate {
                        since_mono: st.last_mono,
                        since_wall: st.last_wall,
                        start_qdrops: prev.sw_qdrops,
                    });
                    if mono - c.since_mono >= self.cfg.hold_secs && s.sw_qdrops > c.start_qdrops {
                        st.active = Some(Active {
                            since_mono: c.since_mono,
                        });
                        st.candidate = None;
                        st.incidents += 1;
                        st.last_onset_wall = c.since_wall;
                        events.push(Event::Onset {
                            interface: key.0.clone(),
                            queue: key.1,
                            progress_last_seen_wall: c.since_wall,
                            detected_wall: wall,
                            oactive: s.oactive,
                            qlen: s.qlen,
                            maxqlen: s.maxqlen,
                            qdrops_during_window: s.sw_qdrops - c.start_qdrops,
                        });
                    }
                } else {
                    st.candidate = None;
                }
            }
            st.last = *s;
            st.last_mono = mono;
            st.last_wall = wall;
        }
        events
    }

    pub fn is_active(&self, iface: &str, queue: u32) -> bool {
        self.queues
            .get(&(iface.to_string(), queue))
            .map(|s| s.active.is_some())
            .unwrap_or(false)
    }

    pub fn metrics(&self) -> Vec<Metric> {
        let mut active = Metric::gauge(
            "openbsd_net_txq_stall_active",
            "1 while the exporter considers this transmit queue persistently stalled",
        );
        let mut dur = Metric::gauge(
            "openbsd_net_txq_stall_duration_seconds",
            "Seconds since the stalled queue last made progress (0 when not stalled)",
        );
        let mut cand = Metric::gauge(
            "openbsd_net_txq_stall_candidate_seconds",
            "Seconds the stall conditions have held without yet meeting the hold time",
        );
        let mut inc = Metric::counter(
            "openbsd_net_txq_stall_incidents_total",
            "Stall incidents detected since the exporter started",
        );
        let mut last = Metric::gauge(
            "openbsd_net_txq_stall_last_duration_seconds",
            "Duration of the most recently ended stall",
        );
        let mut onset = Metric::gauge(
            "openbsd_net_txq_stall_last_onset_timestamp_seconds",
            "Unix time the queue last made progress before the most recent stall (0 if none)",
        );
        for ((iface, q), st) in &self.queues {
            if !st.seen_in_last_update {
                continue;
            }
            let qs = q.to_string();
            let l = [("interface", iface.as_str()), ("queue", qs.as_str())];
            active.push(&l, st.active.is_some() as u8 as f64);
            dur.push(
                &l,
                st.active.map(|a| self.last_mono - a.since_mono).unwrap_or(0.0),
            );
            cand.push(
                &l,
                st.candidate.map(|c| self.last_mono - c.since_mono).unwrap_or(0.0),
            );
            inc.push(&l, st.incidents as f64);
            last.push(&l, st.last_duration);
            onset.push(&l, st.last_onset_wall);
        }
        vec![active, dur, cand, inc, last, onset]
    }
}
