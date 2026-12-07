//! Parsers for interface, interrupt, pf, system, and syslog sources.

use openbsd_network_performance_exporter::iface::{self, decode_media, parse_iflist, IF_MSGHDR_LEN};
use openbsd_network_performance_exporter::ifwatch::Tracker;
use openbsd_network_performance_exporter::intr::{self, split_source, Intr};
use openbsd_network_performance_exporter::logwatch::{classify, parse_line, Counts, Tailer};
use openbsd_network_performance_exporter::metrics::{render, sanitize};
use openbsd_network_performance_exporter::{osutil, pf, system};
use std::collections::BTreeSet;
use std::io::Write;

fn ifmsg(index: u16, name: &str, flags: i32, xflags: i32, link: u8, ipkts: u64, obytes: u64) -> Vec<u8> {
    let sdl_len = 8 + name.len() + 6;
    let total = IF_MSGHDR_LEN + ((sdl_len + 7) & !7);
    let mut b = vec![0u8; total];
    b[0..2].copy_from_slice(&(total as u16).to_ne_bytes());
    b[2] = 5; // RTM_VERSION
    b[3] = 0xe; // RTM_IFINFO
    b[4..6].copy_from_slice(&(IF_MSGHDR_LEN as u16).to_ne_bytes());
    b[6..8].copy_from_slice(&index.to_ne_bytes());
    b[12..16].copy_from_slice(&0x10i32.to_ne_bytes()); // RTA_IFP
    b[16..20].copy_from_slice(&flags.to_ne_bytes());
    b[20..24].copy_from_slice(&xflags.to_ne_bytes());
    let d = 24;
    b[d] = 6; // IFT_ETHER
    b[d + 3] = link;
    b[d + 4..d + 8].copy_from_slice(&1500u32.to_ne_bytes());
    b[d + 16..d + 24].copy_from_slice(&10_000_000_000u64.to_ne_bytes());
    b[d + 24..d + 32].copy_from_slice(&ipkts.to_ne_bytes());
    b[d + 72..d + 80].copy_from_slice(&obytes.to_ne_bytes());
    b[d + 104..d + 112].copy_from_slice(&372u64.to_ne_bytes()); // oqdrops
    b[d + 128..d + 136].copy_from_slice(&1_765_000_000i64.to_ne_bytes());
    let s = IF_MSGHDR_LEN;
    b[s] = sdl_len as u8;
    b[s + 1] = 18; // AF_LINK
    b[s + 5] = name.len() as u8;
    b[s + 8..s + 8 + name.len()].copy_from_slice(name.as_bytes());
    b
}

#[test]
fn iflist_parses_one_entry_per_interface() {
    let mut buf = ifmsg(1, "ix0", 0x1 | 0x40, 0x200, 4, 749240, 123);
    // An RTM_NEWADDR message in between must be ignored (no per-address dupes).
    let mut addr = vec![0u8; 32];
    addr[0..2].copy_from_slice(&32u16.to_ne_bytes());
    addr[2] = 5;
    addr[3] = 0xc;
    buf.extend(addr);
    buf.extend(ifmsg(2, "ix1", 0x1, 0, 2, 5, 6));
    let list = parse_iflist(&buf);
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].name, "ix0");
    assert_eq!(list[0].data.ipackets, 749240);
    assert_eq!(list[0].data.baudrate, 10_000_000_000);
    assert_eq!(list[0].data.lastchange, 1_765_000_000.0);

    let snap = iface::Snapshot {
        ifaces: list,
        media: vec![("ix0".into(), decode_media(0x3, 0x0000_0100_0006_0100 | 0x18))],
    };
    let out = render(&iface::to_metrics(&snap));
    assert!(out.contains(r#"openbsd_net_iface_rx_packets_total{interface="ix0"} 749240"#));
    assert!(out.contains(r#"openbsd_net_iface_tx_drops_total{interface="ix0"} 372"#));
    assert!(out.contains(r#"openbsd_net_iface_lro_enabled{interface="ix0"} 1"#));
    assert!(out.contains(r#"openbsd_net_iface_running{interface="ix1"} 0"#));
    assert!(out.contains(r#"openbsd_net_iface_link_up{interface="ix1"} 0"#));
    assert!(out.contains(r#"openbsd_net_iface_speed_bits_per_second{interface="ix0"} 10000000000"#));
    assert!(out.contains(r#"openbsd_net_iface_media_full_duplex{interface="ix0"} 1"#));
    assert!(out.contains(r#"openbsd_net_iface_flowcontrol_rx_pause{interface="ix0"} 1"#));
    assert!(out.contains(r#"openbsd_net_iface_flowcontrol_tx_pause{interface="ix0"} 1"#));
    assert_eq!(out.matches(r#"openbsd_net_iface_mtu_bytes{interface="ix0"}"#).count(), 1);
}

#[test]
fn route_messages_count_link_and_running_transitions() {
    let mut tr = Tracker::default();
    let up = &parse_iflist(&ifmsg(1, "ix0", 0x41, 0, 4, 0, 0))[0];
    let down = &parse_iflist(&ifmsg(1, "ix0", 0x41, 0, 2, 0, 0))[0];
    let stopped = &parse_iflist(&ifmsg(1, "ix0", 0x01, 0, 2, 0, 0))[0];
    tr.observe(up, 1.0); // seed only
    tr.observe(up, 2.0);
    tr.observe(down, 3.0);
    tr.observe(up, 4.0);
    tr.observe(stopped, 5.0);
    let t = &tr.by_name["ix0"];
    assert_eq!((t.link_transitions, t.running_transitions, t.last_transition), (3, 1, 5.0));
}

#[test]
fn interrupt_sources_split_into_interface_and_queue() {
    assert_eq!(split_source("ix0:2"), ("ix0", Some("2")));
    assert_eq!(split_source("ix0"), ("ix0", None));
    assert_eq!(split_source("clock"), ("clock", None));
    let v = vec![
        Intr { name: "ix0:3".into(), vector: Some(67), count: 107611 },
        Intr { name: "ix0".into(), vector: Some(68), count: 2 },
        Intr { name: "ahci0".into(), vector: Some(53), count: 9 },
        Intr { name: "clock".into(), vector: Some(0), count: 191585 },
    ];
    let nets: BTreeSet<String> = ["ix0".to_string()].into();
    let out = render(&intr::to_metrics(&v, &nets));
    assert!(out.contains(r#"openbsd_net_intr_total{source="ix0:3",irq="67",device="ix0",interface="ix0",queue="3"} 107611"#));
    assert!(out.contains(r#"openbsd_net_intr_total{source="ix0",irq="68",device="ix0",interface="ix0",queue=""} 2"#));
    assert!(out.contains(r#"openbsd_net_intr_total{source="ahci0",irq="53",device="ahci0",interface="",queue=""} 9"#));
    assert!(out.contains(r#"openbsd_net_intr_total{source="clock",irq="0",device="",interface="",queue=""} 191585"#));
}

#[test]
fn pf_status_offsets() {
    let mut b = vec![0u8; pf::PF_STATUS_LEN];
    let put = |b: &mut Vec<u8>, off: usize, v: u64| b[off..off + 8].copy_from_slice(&v.to_ne_bytes());
    put(&mut b, 7 * 8, 11); // counters[PFRES_CONGEST]
    put(&mut b, 5 * 8, 12); // counters[PFRES_MEMORY]
    put(&mut b, 136 + 8 * 8, 13); // lcounters[syncookies sent]
    put(&mut b, 240 + 8, 14); // scounters[insert]
    b[452..456].copy_from_slice(&8871u32.to_ne_bytes()); // states
    b[460..464].copy_from_slice(&3u32.to_ne_bytes()); // src_nodes
    let s = pf::parse_status(&b);
    assert_eq!((s.counters[7], s.counters[5], s.lcounters[8], s.scounters[1]), (11, 12, 13, 14));
    assert_eq!((s.states, s.src_nodes), (8871, 3));
    let out = render(&pf::to_metrics(&s, &[(0, 100000)]));
    assert!(out.contains(r#"openbsd_net_pf_reason_total{reason="congestion"} 11"#));
    assert!(out.contains(r#"openbsd_net_pf_reason_total{reason="memory"} 12"#));
    assert!(out.contains(r#"openbsd_net_pf_limit_counter_total{counter="syncookies_sent"} 13"#));
    assert!(out.contains(r#"openbsd_net_pf_limit{limit="states"} 100000"#));
    // pf_exporter already exports these.
    assert!(!out.contains("state_searches"));
}

#[test]
fn kernel_version_parsing() {
    let v = system::parse_version(
        "OpenBSD 8.0-current (GENERIC.MP) #161: Thu Nov 19 16:27:25 CST 2026\n    deraadt@amd64.openbsd.org:/usr/src/sys/arch/amd64/compile/GENERIC.MP\n",
    );
    assert_eq!(v.config, "GENERIC.MP");
    assert_eq!(v.build, "161");
    assert_eq!(v.build_date, "Thu Nov 19 16:27:25 CST 2026");
}

#[test]
fn misc_helpers() {
    assert_eq!(sanitize("max states per rule"), "max_states_per_rule");
    assert_eq!(sanitize("rx 1024-maxB"), "rx_1024_maxb");
    assert_eq!(osutil::fmt_utc_compact(1_765_116_913.0), "20251207T141513Z");
    assert!(osutil::looks_like_device("vlan12"));
    assert!(!osutil::looks_like_device("clock"));
}

#[test]
fn syslog_classification() {
    let l = "Dec  7 14:15:13 bermuda /bsd: ix0: Watchdog timeout -- resetting";
    let p = parse_line(l).unwrap();
    assert_eq!((p.program, p.msg), ("/bsd", "ix0: Watchdog timeout -- resetting"));
    assert_eq!(classify(&p), vec!["watchdog", "reset"]);

    // ENOBUFS and link messages are covered by kernel counters, not logs.
    let p = parse_line("Dec  7 14:15:13 bermuda dhcpleased[123]: sendto: No buffer space available").unwrap();
    assert!(classify(&p).is_empty());
    let p = parse_line("Dec  7 14:15:13 bermuda /bsd: ix0: link state changed to DOWN").unwrap();
    assert!(classify(&p).is_empty());
    // Userland "reset" chatter is not a kernel interface reset.
    let p = parse_line("Dec  7 14:15:13 bermuda sshd[9]: Connection reset by peer").unwrap();
    assert!(classify(&p).is_empty());
    let p = parse_line("Dec  7 14:15:13 bermuda /bsd: ix1: Unable to allocate TX ring memory").unwrap();
    assert_eq!(classify(&p), vec!["driver_error"]);

    let mut c = Counts::default();
    let now = 1_765_200_000.0;
    c.ingest(l, now, |d| d == "ix0");
    c.ingest("Dec  7 14:15:20 bermuda /bsd: foo9: watchdog timeout", now, |d| d == "ix0");
    let out = render(&c.metrics());
    assert!(out.contains(r#"openbsd_net_log_events_total{category="watchdog",interface="ix0"} 1"#));
    // Unknown device names do not become label values.
    assert!(out.contains(r#"openbsd_net_log_events_total{category="watchdog",interface=""} 1"#));
    assert!(out.contains(r#"openbsd_net_log_events_total{category="driver_error",interface=""} 0"#));
    assert!(out.contains(r#"openbsd_net_log_event_last_timestamp_seconds{category="watchdog",interface="ix0"}"#));
    assert!(!out.contains("enobufs") && !out.contains(r#"category="link""#));
}

#[test]
fn tailer_follows_rotation() {
    let dir = std::env::temp_dir().join(format!("nse-tail-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("messages");
    std::fs::write(&path, "old line before start\n").unwrap();
    let mut t = Tailer::new(path.to_str().unwrap());
    assert!(t.poll().unwrap().is_empty());

    let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
    writeln!(f, "a").unwrap();
    write!(f, "partial").unwrap();
    assert_eq!(t.poll().unwrap(), vec!["a"]);
    writeln!(f, " done").unwrap();
    drop(f);
    // Rotate: move old file away, new file appears.
    std::fs::rename(&path, dir.join("messages.0")).unwrap();
    std::fs::write(&path, "b\n").unwrap();
    assert_eq!(t.poll().unwrap(), vec!["partial done", "b"]);
    std::fs::remove_dir_all(&dir).unwrap();
}
