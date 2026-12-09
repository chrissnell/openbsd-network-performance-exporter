mod common;

use common::*;
use openbsd_network_performance_exporter::kstat::{self, parse_kv, KvValue, KstatReq, KSTAT_KV_SIZE};
use openbsd_network_performance_exporter::metrics::render;
use openbsd_network_performance_exporter::netq;

fn raw_kv(key: &str, ktype: u32, unit: u32, val: &[u8]) -> Vec<u8> {
    let mut b = vec![0u8; KSTAT_KV_SIZE];
    b[..key.len()].copy_from_slice(key.as_bytes());
    b[16..16 + val.len()].copy_from_slice(val);
    b[32..36].copy_from_slice(&ktype.to_ne_bytes());
    b[36..40].copy_from_slice(&unit.to_ne_bytes());
    b
}

#[test]
fn layout_matches_openbsd_80() {
    // sizeof/offsetof measured on OpenBSD 8.0 amd64 (GENERIC.MP #161).
    assert_eq!(std::mem::size_of::<KstatReq>(), 168);
    assert_eq!(kstat::KSTATIOC_VERSION, 0x40046b01);
    assert_eq!(kstat::KSTATIOC_FIND_ID, 0xc0a86b02);
    assert_eq!(kstat::KSTATIOC_NFIND_ID, 0xc0a86b03);
    assert_eq!(std::mem::size_of::<openbsd_network_performance_exporter::cpu::CpuStats>(), 56);
    assert_eq!(std::mem::size_of::<openbsd_network_performance_exporter::cpu::ClockInfo>(), 16);
    assert_eq!(std::mem::size_of::<openbsd_network_performance_exporter::pool::KinfoPool>(), 96);
    assert_eq!(std::mem::size_of::<openbsd_network_performance_exporter::mbstat::Mbstat>(), 136);
}

#[test]
fn parses_ifq_kv_layout() {
    let mut buf = Vec::new();
    buf.extend(raw_kv("packets", 2, 1, &85967u64.to_ne_bytes()));
    buf.extend(raw_kv("qlen", 6, 1, &255u32.to_ne_bytes()));
    buf.extend(raw_kv("oactive", 1, 0, &0u32.to_ne_bytes()));
    buf.extend(raw_kv("oactives", 3, 0, &7u32.to_ne_bytes()));
    let kvs = parse_kv(&buf);
    assert_eq!(kvs.len(), 4);
    assert_eq!(kvs[0].key, "packets");
    assert_eq!(kvs[0].value, KvValue::Counter(85967));
    assert_eq!(kvs[0].unit_name(), "packets");
    assert_eq!(kvs[1].value, KvValue::Unsigned(255));
    assert_eq!(kvs[2].value, KvValue::Bool(false));
    assert_eq!(kvs[3].value, KvValue::Counter(7));
}

#[test]
fn parses_trailing_string_with_alignment() {
    let mut buf = Vec::new();
    buf.extend(raw_kv("name", 9, 0, &5u64.to_ne_bytes()));
    buf.extend(b"hello\0\0\0"); // 5 bytes rounded to 8
    buf.extend(raw_kv("after", 2, 0, &42u64.to_ne_bytes()));
    let kvs = parse_kv(&buf);
    assert_eq!(kvs[0].value, KvValue::Str("hello".into()));
    assert_eq!(kvs[1].value, KvValue::Counter(42));
}

#[test]
fn wanted_filter_is_driver_generic() {
    assert!(kstat::is_wanted("ix0", "txq"));
    assert!(kstat::is_wanted("ix1", "ix-txq"));
    assert!(kstat::is_wanted("em0", "em-stats"));
    assert!(kstat::is_wanted("mcx2", "mcx-rxq"));
    assert!(!kstat::is_wanted("ix0", "em-stats"));
    assert!(!kstat::is_wanted("mainbus0", "dma"));
    assert!(!kstat::is_wanted("cpu", "txq"));
}

#[test]
fn queue_metrics_keep_interface_and_queue_labels() {
    let recs = vec![
        txq(1, "ix0", 2, 100, 5, 255, false),
        drv_txq(2, "ix0", 2, 90),
        txq(3, "em0", 0, 7, 0, 0, true),
    ];
    let out = render(&netq::to_metrics(&recs));
    assert!(out.contains(r#"openbsd_net_ifq_tx_packets_total{interface="ix0",queue="2"} 100"#));
    assert!(out.contains(r#"openbsd_net_ifq_tx_qdrops_total{interface="ix0",queue="2"} 5"#));
    assert!(out.contains("# TYPE openbsd_net_ifq_tx_qlen gauge"));
    assert!(out.contains(r#"openbsd_net_ifq_tx_maxqlen{interface="ix0",queue="2"} 255"#));
    assert!(out.contains(r#"openbsd_net_ifq_tx_oactive{interface="em0",queue="0"} 1"#));
    assert!(out.contains("# TYPE openbsd_net_ifq_tx_oactives_total counter"));
    assert!(out.contains(r#"openbsd_net_nic_txq_packets_total{interface="ix0",queue="2",driver="ix"} 90"#));
}

#[test]
fn hw_stats_disambiguate_duplicate_keys_by_unit() {
    use KvValue::Counter;
    let recs = vec![record(
        9,
        "ix0",
        "ix-stats",
        0,
        vec![
            kv("crc errs", Counter(0), 1),
            kv("tx good", Counter(317304), 1),
            kv("tx good", Counter(130867151), 2),
            kv("rx 1024-maxB", Counter(718693), 1),
        ],
    )];
    let out = render(&netq::to_metrics(&recs));
    assert!(out.contains(r#"openbsd_net_nic_hw_stat_total{interface="ix0",driver="ix",stat="crc_errs",unit="packets"} 0"#));
    assert!(out.contains(r#"stat="tx_good",unit="packets"} 317304"#));
    assert!(out.contains(r#"stat="tx_good",unit="bytes"} 130867151"#));
    assert!(out.contains(r#"stat="rx_1024_maxb",unit="packets"} 718693"#));
}

#[test]
fn rx_queues_export_every_key() {
    use KvValue::*;
    let recs = vec![record(
        4,
        "ix1",
        "rxq",
        3,
        vec![
            kv("packets", Counter(1), 1),
            kv("fdrops", Counter(2), 1),
            kv("qlen", Unsigned(0), 1),
            kv("enqueues", Counter(3), 0),
            kv("dequeues", Counter(4), 0),
        ],
    )];
    let out = render(&netq::to_metrics(&recs));
    for n in ["packets_total", "fdrops_total", "enqueues_total", "dequeues_total"] {
        assert!(out.contains(&format!("openbsd_net_ifq_rx_{}{{interface=\"ix1\",queue=\"3\"}}", n)), "{}", n);
    }
    assert!(out.contains(r#"openbsd_net_ifq_rx_qlen{interface="ix1",queue="3"} 0"#));
}

#[test]
fn hw_stats_em_second_align_errs_is_symbol_errs() {
    // em(4) labels both ALGNERRC and SYMERRS "rx align errs".
    use KvValue::Counter;
    let recs = vec![record(
        10,
        "em0",
        "em-stats",
        0,
        vec![
            kv("rx align errs", Counter(3), 1),
            kv("rx align errs", Counter(7), 1),
        ],
    )];
    let out = render(&netq::to_metrics(&recs));
    assert!(out.contains(r#"stat="rx_align_errs",unit="packets"} 3"#));
    assert!(out.contains(r#"stat="rx_symbol_errs",unit="packets"} 7"#));
}
