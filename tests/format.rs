use openbsd_netstat_exporter::mbstat::{to_metrics as mbstat_to_metrics, Mbstat};
use openbsd_netstat_exporter::metrics::{Metric, MetricKind, render};
use openbsd_netstat_exporter::pool::{to_metrics as pool_to_metrics, KinfoPool, PoolInfo};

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

#[test]
fn mbstat_converts_to_metrics() {
    let fixture = Mbstat {
        m_drops: 5,
        m_wait: 0,
        m_drain: 0,
        m_mtypes: [0; 20],
        m_defrag_alloc: 2,
        m_prepend_alloc: 0,
        m_pullup_alloc: 1,
        m_pullup_copy: 0,
        m_pulldown_alloc: 0,
        m_pulldown_copy: 0,
    };
    let metrics = mbstat_to_metrics(&fixture);
    let rendered = openbsd_netstat_exporter::metrics::render(&metrics);
    assert!(rendered.contains("netstat_mbuf_drops_total 5"));
    assert!(rendered.contains("netstat_mbuf_defrag_alloc_total 2"));
    assert!(rendered.contains("netstat_mbuf_pullup_alloc_total 1"));
}

#[test]
fn pool_filter_and_metrics() {
    let pools = vec![
        PoolInfo {
            name: "mcl4k".to_string(),
            info: KinfoPool {
                pr_size: 4096,
                pr_nout: 357,
                pr_hiwat: 816,
                pr_nfail: 0,
                ..Default::default()
            },
        },
        PoolInfo {
            name: "vnodepl".to_string(),
            info: KinfoPool::default(),
        },
    ];
    let metrics = pool_to_metrics(&pools);
    let rendered = openbsd_netstat_exporter::metrics::render(&metrics);
    assert!(rendered.contains(r#"netstat_mbuf_pool_in_use{pool="mcl4k",size="4096"} 357"#));
    assert!(!rendered.contains("vnodepl"));
}
