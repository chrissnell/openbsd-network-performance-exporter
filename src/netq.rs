//! Converts interface kstat records into metrics:
//!   ifq software queues   (<if>:0:txq:<q>, <if>:0:rxq:<q>)      -> openbsd_net_ifq_{tx,rx}_*
//!   driver queues         (<if>:0:<drv>-txq:<q>, <drv>-rxq)      -> openbsd_net_nic_{txq,rxq}_*
//!   driver hw statistics  (<if>:0:<drv>-stats:0)                 -> openbsd_net_nic_hw_*
//! Metric names come from the kernel's kv keys so other drivers work unchanged.

use crate::kstat::{KvValue, Record};
use crate::metrics::{sanitize, Families, Metric, MetricKind};
use crate::osutil::driver_of;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    SoftTx,
    SoftRx,
    DrvTx,
    DrvRx,
    DrvStats,
}

pub fn classify(r: &Record) -> Option<Class> {
    match r.name.as_str() {
        "txq" => return Some(Class::SoftTx),
        "rxq" => return Some(Class::SoftRx),
        _ => {}
    }
    let drv = driver_of(&r.provider);
    match r.name.strip_prefix(drv)?.strip_prefix('-')? {
        "txq" => Some(Class::DrvTx),
        "rxq" => Some(Class::DrvRx),
        "stats" => Some(Class::DrvStats),
        _ => None,
    }
}

fn help_for(class: Class, key: &str) -> String {
    let layer = match class {
        Class::SoftTx => "ifq software transmit queue",
        Class::SoftRx => "ifiq software receive queue",
        Class::DrvTx => "driver transmit ring",
        Class::DrvRx => "driver receive ring",
        Class::DrvStats => "NIC hardware",
    };
    let what = match key {
        "packets" => "packets",
        "bytes" => "bytes",
        "qdrops" => "packets dropped because the queue was full",
        "fdrops" => "packets dropped by the input filter (e.g. bpf)",
        "errors" => "packets counted as errors",
        "qlen" => "packets currently queued",
        "maxqlen" => "maximum queue length in packets",
        "oactive" => "1 if the queue is marked output-active (ring full), else 0",
        "oactives" => "times the queue was marked output-active (32-bit kernel counter)",
        "enqueues" => "enqueue operations (batches of packets)",
        "dequeues" => "dequeue operations (batches of packets)",
        other => other,
    };
    format!("kstat {}: {} (key \"{}\")", layer, what, key)
}

/// Build metrics from interface kstat records. Strings/bytes are skipped.
pub fn to_metrics(records: &[Record]) -> Vec<Metric> {
    let mut f = Families::default();
    for r in records {
        let class = match classify(r) {
            Some(c) => c,
            None => continue,
        };
        let iface = r.provider.as_str();
        let drv = driver_of(iface);
        let queue = r.unit.to_string();
        let mut em_align_seen = false;
        for kv in &r.kvs {
            let v = match kv.value.as_f64() {
                Some(v) => v,
                None => continue,
            };
            let is_counter = matches!(kv.value, KvValue::Counter(_));
            let kind = if is_counter {
                MetricKind::Counter
            } else {
                MetricKind::Gauge
            };
            let suffix = if is_counter { "_total" } else { "" };
            match class {
                Class::SoftTx | Class::SoftRx | Class::DrvTx | Class::DrvRx => {
                    let prefix = match class {
                        Class::SoftTx => "openbsd_net_ifq_tx_",
                        Class::SoftRx => "openbsd_net_ifq_rx_",
                        Class::DrvTx => "openbsd_net_nic_txq_",
                        _ => "openbsd_net_nic_rxq_",
                    };
                    let name = format!("{}{}{}", prefix, sanitize(&kv.key), suffix);
                    let help = help_for(class, &kv.key);
                    if matches!(class, Class::SoftTx | Class::SoftRx) {
                        f.add(&name, &help, kind, &[("interface", iface), ("queue", &queue)], v);
                    } else {
                        f.add(
                            &name,
                            &help,
                            kind,
                            &[("interface", iface), ("queue", &queue), ("driver", drv)],
                            v,
                        );
                    }
                }
                Class::DrvStats => {
                    // Keys repeat with different units ("tx good" packets vs bytes),
                    // so the unit is part of the identity.
                    let mut stat = sanitize(&kv.key);
                    // if_em.c labels the SYMERRS slot "rx align errs" too (since the
                    // 2020 kstat import); the second one is symbol errors.
                    if drv == "em" && stat == "rx_align_errs" {
                        if em_align_seen {
                            stat = "rx_symbol_errs".into();
                        }
                        em_align_seen = true;
                    }
                    let unit = match kv.unit_name() {
                        "" => "none",
                        u => u,
                    };
                    let (name, help) = if is_counter {
                        (
                            "openbsd_net_nic_hw_stat_total",
                            "NIC hardware counter from the driver's <drv>-stats kstat; stat is the sanitized kstat key",
                        )
                    } else {
                        (
                            "openbsd_net_nic_hw_value",
                            "NIC hardware non-counter value from the driver's <drv>-stats kstat",
                        )
                    };
                    f.add(
                        name,
                        help,
                        kind,
                        &[
                            ("interface", iface),
                            ("driver", drv),
                            ("stat", &stat),
                            ("unit", unit),
                        ],
                        v,
                    );
                }
            }
        }
    }
    f.into_vec()
}
