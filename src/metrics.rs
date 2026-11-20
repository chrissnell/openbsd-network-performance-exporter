pub enum MetricKind {
    Gauge,
    Counter,
}

pub struct Metric {
    pub name: String,
    pub help: String,
    pub kind: MetricKind,
    pub samples: Vec<(Vec<(String, String)>, f64)>,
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
