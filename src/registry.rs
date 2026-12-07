//! Latest output of each collector, shared between sampler threads and the
//! HTTP handler. A failed collector drops its metrics (no stale values) and
//! reports up=0 without affecting the others.

use crate::metrics::{render, Metric};
use crate::osutil::now_unix;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Instant;

struct Section {
    metrics: Vec<Metric>,
    ok: bool,
    duration: f64,
    last_success: f64,
    last_error: Option<String>,
}

#[derive(Default)]
pub struct Registry {
    sections: Mutex<BTreeMap<String, Section>>,
}

impl Registry {
    pub fn set(&self, name: &str, result: Result<Vec<Metric>, String>, started: Instant) {
        let duration = started.elapsed().as_secs_f64();
        let mut g = self.sections.lock().unwrap();
        let prev = g.remove(name);
        let last_success_prev = prev.as_ref().map(|p| p.last_success).unwrap_or(0.0);
        let prev_err = prev.and_then(|p| p.last_error);
        let s = match result {
            Ok(metrics) => {
                if prev_err.is_some() {
                    eprintln!("collector {}: recovered", name);
                }
                Section {
                    metrics,
                    ok: true,
                    duration,
                    last_success: now_unix(),
                    last_error: None,
                }
            }
            Err(e) => {
                // Log only on change to keep syslog quiet during long outages.
                if prev_err.as_deref() != Some(e.as_str()) {
                    eprintln!("collector {}: {}", name, e);
                }
                Section {
                    metrics: Vec::new(),
                    ok: false,
                    duration,
                    last_success: last_success_prev,
                    last_error: Some(e),
                }
            }
        };
        g.insert(name.to_string(), s);
    }

    pub fn render(&self) -> String {
        let g = self.sections.lock().unwrap();
        let mut all: Vec<Metric> = Vec::new();
        let mut up = Metric::gauge("openbsd_net_exporter_collector_up", "1 if the collector's last run succeeded");
        let mut dur = Metric::gauge(
            "openbsd_net_exporter_collector_duration_seconds",
            "Wall time of the collector's last run",
        );
        let mut last = Metric::gauge(
            "openbsd_net_exporter_collector_last_success_timestamp_seconds",
            "Unix time of the collector's last successful run",
        );
        let mut all_ok = true;
        for (name, s) in g.iter() {
            all.extend(s.metrics.iter().cloned());
            let l = [("collector", name.as_str())];
            up.push(&l, s.ok as u8 as f64);
            dur.push(&l, s.duration);
            last.push(&l, s.last_success);
            all_ok &= s.ok;
        }
        all.push(up);
        all.push(dur);
        all.push(last);
        all.push(
            Metric::gauge(
                "openbsd_net_exporter_up",
                "1 if all sources were read successfully, 0 otherwise",
            )
            .with(&[], all_ok as u8 as f64),
        );
        render(&all)
    }
}
