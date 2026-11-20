use openbsd_netstat_exporter::metrics::{Metric, MetricKind, render};

#[test]
fn renders_gauge_with_labels() {
    let metrics = vec![
        Metric {
            name: "netstat_mbuf_clusters_in_use".to_string(),
            help: "Current mbuf clusters allocated, by size".to_string(),
            kind: MetricKind::Gauge,
            samples: vec![
                (vec![("size".to_string(), "2048".to_string())], 42.0),
                (vec![("size".to_string(), "4096".to_string())], 357.0),
            ],
        },
    ];
    let out = render(&metrics);
    assert!(out.contains("# HELP netstat_mbuf_clusters_in_use Current mbuf clusters allocated, by size"));
    assert!(out.contains("# TYPE netstat_mbuf_clusters_in_use gauge"));
    assert!(out.contains(r#"netstat_mbuf_clusters_in_use{size="2048"} 42"#));
    assert!(out.contains(r#"netstat_mbuf_clusters_in_use{size="4096"} 357"#));
}

#[test]
fn renders_counter_without_labels() {
    let metrics = vec![
        Metric {
            name: "netstat_mbuf_drops_total".to_string(),
            help: "Times mbuf allocator failed".to_string(),
            kind: MetricKind::Counter,
            samples: vec![(vec![], 7.0)],
        },
    ];
    let out = render(&metrics);
    assert!(out.contains("# TYPE netstat_mbuf_drops_total counter"));
    assert!(out.contains("netstat_mbuf_drops_total 7"));
}
