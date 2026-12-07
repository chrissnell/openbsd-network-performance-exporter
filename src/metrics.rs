use std::collections::BTreeMap;

pub type Labels = Vec<(String, String)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetricKind {
    Gauge,
    Counter,
}

#[derive(Clone, Debug)]
pub struct Metric {
    pub name: String,
    pub help: String,
    pub kind: MetricKind,
    pub samples: Vec<(Labels, f64)>,
}

impl Metric {
    pub fn new(name: &str, help: &str, kind: MetricKind) -> Self {
        Metric {
            name: name.to_string(),
            help: help.to_string(),
            kind,
            samples: Vec::new(),
        }
    }

    pub fn gauge(name: &str, help: &str) -> Self {
        Self::new(name, help, MetricKind::Gauge)
    }

    pub fn counter(name: &str, help: &str) -> Self {
        Self::new(name, help, MetricKind::Counter)
    }

    pub fn with(mut self, labels: &[(&str, &str)], value: f64) -> Self {
        self.push(labels, value);
        self
    }

    pub fn push(&mut self, labels: &[(&str, &str)], value: f64) {
        self.samples.push((
            labels
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            value,
        ));
    }
}

/// Collects samples for many metric families keyed by name, preserving
/// first-seen order so output is stable.
#[derive(Default)]
pub struct Families {
    order: Vec<String>,
    by_name: BTreeMap<String, Metric>,
}

impl Families {
    pub fn add(&mut self, name: &str, help: &str, kind: MetricKind, labels: &[(&str, &str)], v: f64) {
        if !self.by_name.contains_key(name) {
            self.order.push(name.to_string());
            self.by_name
                .insert(name.to_string(), Metric::new(name, help, kind));
        }
        self.by_name.get_mut(name).unwrap().push(labels, v);
    }

    pub fn into_vec(mut self) -> Vec<Metric> {
        self.order
            .iter()
            .filter_map(|n| self.by_name.remove(n))
            .collect()
    }
}

pub fn render(metrics: &[Metric]) -> String {
    let mut out = String::new();
    for m in metrics {
        out.push_str(&format!("# HELP {} {}\n", m.name, m.help));
        let kind = match m.kind {
            MetricKind::Gauge => "gauge",
            MetricKind::Counter => "counter",
        };
        out.push_str(&format!("# TYPE {} {}\n", m.name, kind));
        for (labels, value) in &m.samples {
            if labels.is_empty() {
                out.push_str(&format!("{} {}\n", m.name, format_value(*value)));
            } else {
                let label_str: Vec<String> = labels
                    .iter()
                    .map(|(k, v)| format!(r#"{}="{}""#, k, escape_label(v)))
                    .collect();
                out.push_str(&format!(
                    "{}{{{}}} {}\n",
                    m.name,
                    label_str.join(","),
                    format_value(*value)
                ));
            }
        }
    }
    out
}

fn format_value(v: f64) -> String {
    if v.fract() == 0.0 && v.is_finite() && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{}", v)
    }
}

fn escape_label(s: &str) -> String {
    s.replace('\\', r"\\").replace('"', r#"\""#).replace('\n', r"\n")
}

/// Lowercase and replace anything outside [a-z0-9_] with '_', collapsing runs.
pub fn sanitize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_us = true;
    for c in s.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            out.push(c);
            last_us = false;
        } else if !last_us {
            out.push('_');
            last_us = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    out
}
