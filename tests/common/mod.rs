#![allow(dead_code)]
use openbsd_network_performance_exporter::kstat::{Kv, KvValue, Record, Timespec, KSTAT_T_KV};

pub fn kv(key: &str, value: KvValue, unit: u32) -> Kv {
    let ktype = match value {
        KvValue::Counter(_) => 2,
        KvValue::Unsigned(_) => 6,
        KvValue::Bool(_) => 1,
        _ => 0,
    };
    Kv {
        key: key.into(),
        ktype,
        unit,
        value,
    }
}

pub fn record(id: u64, provider: &str, name: &str, unit: u32, kvs: Vec<Kv>) -> Record {
    Record {
        id,
        provider: provider.into(),
        instance: 0,
        name: name.into(),
        unit,
        ks_type: KSTAT_T_KV,
        updated: Timespec::default(),
        kvs,
        raw: Vec::new(),
    }
}

pub fn txq(id: u64, ifname: &str, q: u32, packets: u64, qdrops: u64, qlen: u64, oactive: bool) -> Record {
    use KvValue::*;
    record(
        id,
        ifname,
        "txq",
        q,
        vec![
            kv("packets", Counter(packets), 1),
            kv("bytes", Counter(packets * 100), 2),
            kv("qdrops", Counter(qdrops), 1),
            kv("errors", Counter(0), 1),
            kv("qlen", Unsigned(qlen), 1),
            kv("maxqlen", Unsigned(255), 1),
            kv("oactive", Bool(oactive), 0),
            kv("oactives", Counter(0), 0),
        ],
    )
}

pub fn drv_txq(id: u64, ifname: &str, q: u32, packets: u64) -> Record {
    use KvValue::*;
    let drv = ifname.trim_end_matches(|c: char| c.is_ascii_digit());
    record(
        id,
        ifname,
        &format!("{}-txq", drv),
        q,
        vec![
            kv("packets", Counter(packets), 1),
            kv("bytes", Counter(packets * 100), 2),
        ],
    )
}
