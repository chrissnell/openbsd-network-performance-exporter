use openbsd_network_performance_exporter::mbstat::{to_metrics as mbstat_to_metrics, Mbstat};
use openbsd_network_performance_exporter::metrics::{Metric, MetricKind, render};
use openbsd_network_performance_exporter::pool::{to_metrics as pool_to_metrics, KinfoPool, PoolInfo};

#[test]
fn renders_gauge_with_labels() {
    let metrics = vec![
        Metric {
            name: "openbsd_net_mbuf_clusters_in_use".to_string(),
            help: "Current mbuf clusters allocated, by size".to_string(),
            kind: MetricKind::Gauge,
            samples: vec![
                (vec![("size".to_string(), "2048".to_string())], 42.0),
                (vec![("size".to_string(), "4096".to_string())], 357.0),
            ],
        },
    ];
    let out = render(&metrics);
    assert!(out.contains("# HELP openbsd_net_mbuf_clusters_in_use Current mbuf clusters allocated, by size"));
    assert!(out.contains("# TYPE openbsd_net_mbuf_clusters_in_use gauge"));
    assert!(out.contains(r#"openbsd_net_mbuf_clusters_in_use{size="2048"} 42"#));
    assert!(out.contains(r#"openbsd_net_mbuf_clusters_in_use{size="4096"} 357"#));
}

#[test]
fn renders_counter_without_labels() {
    let metrics = vec![
        Metric {
            name: "openbsd_net_mbuf_drops_total".to_string(),
            help: "Times mbuf allocator failed".to_string(),
            kind: MetricKind::Counter,
            samples: vec![(vec![], 7.0)],
        },
    ];
    let out = render(&metrics);
    assert!(out.contains("# TYPE openbsd_net_mbuf_drops_total counter"));
    assert!(out.contains("openbsd_net_mbuf_drops_total 7"));
}

#[test]
fn mbstat_converts_to_metrics() {
    let fixture = Mbstat {
        m_drops: 5,
        m_wait: 0,
        m_drain: 0,
        m_mtypes: [0; 8],
        m_defrag_alloc: 2,
        m_prepend_alloc: 0,
        m_pullup_alloc: 1,
        m_pullup_copy: 0,
        m_pulldown_alloc: 0,
        m_pulldown_copy: 0,
    };
    let metrics = mbstat_to_metrics(&fixture);
    let rendered = openbsd_network_performance_exporter::metrics::render(&metrics);
    assert!(rendered.contains("openbsd_net_mbuf_drops_total 5"));
    assert!(rendered.contains("openbsd_net_mbuf_defrag_alloc_total 2"));
    assert!(rendered.contains("openbsd_net_mbuf_pullup_alloc_total 1"));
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
    let rendered = openbsd_network_performance_exporter::metrics::render(&metrics);
    assert!(rendered.contains(r#"openbsd_net_mbuf_pool_in_use{pool="mcl4k",size="4096"} 357"#));
    assert!(!rendered.contains("vnodepl"));
}

#[test]
fn mbstat_exports_all_netstat_m_fields() {
    let mut m_mtypes = [0; 8];
    m_mtypes[1] = 10; // data
    m_mtypes[2] = 5; // header
    m_mtypes[0] = 99; // free: excluded from in-use
    let fixture = Mbstat {
        m_drops: 0,
        m_wait: 3,
        m_drain: 4,
        m_mtypes,
        m_defrag_alloc: 0,
        m_prepend_alloc: 6,
        m_pullup_alloc: 0,
        m_pullup_copy: 7,
        m_pulldown_alloc: 8,
        m_pulldown_copy: 9,
    };
    let r = render(&mbstat_to_metrics(&fixture));
    assert!(r.contains("openbsd_net_mbufs_in_use 15"));
    assert!(r.contains(r#"openbsd_net_mbuf_type_in_use{type="header"} 5"#));
    assert!(r.contains("openbsd_net_mbuf_wait_total 3"));
    assert!(r.contains("openbsd_net_mbuf_prepend_alloc_total 6"));
    assert!(r.contains("openbsd_net_mbuf_pullup_copy_total 7"));
    assert!(r.contains("openbsd_net_mbuf_pulldown_alloc_total 8"));
    assert!(r.contains("openbsd_net_mbuf_pulldown_copy_total 9"));
}

#[test]
fn network_memory_matches_netstat_m_formula() {
    use openbsd_network_performance_exporter::pool::network_memory;
    let pools = vec![
        PoolInfo {
            name: "mbufpl".to_string(),
            info: KinfoPool { pr_pgsize: 4096, pr_npages: 10, pr_hiwat: 20, ..Default::default() },
        },
        PoolInfo {
            name: "mcl2k".to_string(),
            info: KinfoPool { pr_pgsize: 8192, pr_npages: 2, pr_hiwat: 3, ..Default::default() },
        },
        PoolInfo {
            name: "vnodepl".to_string(),
            info: KinfoPool { pr_pgsize: 4096, pr_npages: 1000, pr_hiwat: 1000, ..Default::default() },
        },
    ];
    let r = render(&[network_memory(&pools, Some(100))]);
    assert!(r.contains(r#"openbsd_net_mbuf_network_memory_bytes{kind="current"} 57344"#));
    assert!(r.contains(r#"openbsd_net_mbuf_network_memory_bytes{kind="peak"} 106496"#));
    assert!(r.contains(r#"openbsd_net_mbuf_network_memory_bytes{kind="max"} 204800"#));
}
