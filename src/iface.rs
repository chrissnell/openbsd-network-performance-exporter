//! Per-interface statistics from sysctl net.route.0.0.iflist (RTM_IFINFO
//! messages: struct if_msghdr + struct if_data, <net/if.h>), and media
//! state (duplex, flow control) from SIOCGIFMEDIA. One sample per
//! interface regardless of how many addresses it has.

use crate::metrics::Metric;
use crate::osutil;
use crate::sysctl;
use libc::c_int;
use std::io;

const CTL_NET: c_int = 4;
const PF_ROUTE: c_int = 17;
const NET_RT_IFLIST: c_int = 3;
pub const RTM_VERSION: u8 = 5;
pub const RTM_IFINFO: u8 = 0xe;
const RTA_IFP: i32 = 0x10;
const AF_LINK: u8 = 18;

pub const IFF_UP: i32 = 0x1;
pub const IFF_RUNNING: i32 = 0x40;
pub const IFXF_LRO: i32 = 0x200;
pub const IF_MSGHDR_LEN: usize = 168;
const IFM_DATA_OFF: usize = 24;

const IFM_NMASK: u64 = 0x0000_0000_0000_ff00;
const IFM_ETHER: u64 = 0x0000_0000_0000_0100;
const IFM_FDX: u64 = 0x0000_0100_0000_0000;
const IFM_ETH_RXPAUSE: u64 = 0x0000_0000_0002_0000;
const IFM_ETH_TXPAUSE: u64 = 0x0000_0000_0004_0000;
const IFM_AVALID: u64 = 0x1;
const IFM_ACTIVE: u64 = 0x2;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct IfData {
    pub itype: u8,
    pub link_state: u8,
    pub mtu: u32,
    pub rdomain: u32,
    pub baudrate: u64,
    pub ipackets: u64,
    pub ierrors: u64,
    pub opackets: u64,
    pub oerrors: u64,
    pub collisions: u64,
    pub ibytes: u64,
    pub obytes: u64,
    pub imcasts: u64,
    pub omcasts: u64,
    pub iqdrops: u64,
    pub oqdrops: u64,
    pub noproto: u64,
    pub lastchange: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct IfInfo {
    pub index: u16,
    pub name: String,
    pub flags: i32,
    pub xflags: i32,
    pub data: IfData,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Media {
    pub status_valid: bool,
    pub status_active: bool,
    pub ethernet: bool,
    pub full_duplex: bool,
    pub rx_pause: bool,
    pub tx_pause: bool,
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_ne_bytes(b[o..o + 2].try_into().unwrap())
}
fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_ne_bytes(b[o..o + 4].try_into().unwrap())
}
fn i32_at(b: &[u8], o: usize) -> i32 {
    i32::from_ne_bytes(b[o..o + 4].try_into().unwrap())
}
fn u64_at(b: &[u8], o: usize) -> u64 {
    u64::from_ne_bytes(b[o..o + 8].try_into().unwrap())
}

/// Parse one RTM_IFINFO message (header + optional sockaddr_dl). Returns
/// None for other message types or versions.
pub fn parse_ifinfo(msg: &[u8]) -> Option<IfInfo> {
    if msg.len() < IF_MSGHDR_LEN || msg[2] != RTM_VERSION || msg[3] != RTM_IFINFO {
        return None;
    }
    let hdrlen = u16_at(msg, 4) as usize;
    let index = u16_at(msg, 6);
    let addrs = i32_at(msg, 12);
    let flags = i32_at(msg, 16);
    let xflags = i32_at(msg, 20);
    let d = &msg[IFM_DATA_OFF..IFM_DATA_OFF + 144];
    let data = IfData {
        itype: d[0],
        link_state: d[3],
        mtu: u32_at(d, 4),
        rdomain: u32_at(d, 12),
        baudrate: u64_at(d, 16),
        ipackets: u64_at(d, 24),
        ierrors: u64_at(d, 32),
        opackets: u64_at(d, 40),
        oerrors: u64_at(d, 48),
        collisions: u64_at(d, 56),
        ibytes: u64_at(d, 64),
        obytes: u64_at(d, 72),
        imcasts: u64_at(d, 80),
        omcasts: u64_at(d, 88),
        iqdrops: u64_at(d, 96),
        oqdrops: u64_at(d, 104),
        noproto: u64_at(d, 112),
        lastchange: u64_at(d, 128) as i64 as f64 + u64_at(d, 136) as i64 as f64 / 1e6,
    };
    // struct sockaddr_dl: len, family, index(2), type, nlen, alen, slen, data[]
    let mut name = String::new();
    if addrs & RTA_IFP != 0 && msg.len() >= hdrlen + 8 {
        let sdl = &msg[hdrlen..];
        let nlen = sdl[5] as usize;
        if sdl[1] == AF_LINK && sdl.len() >= 8 + nlen {
            name = String::from_utf8_lossy(&sdl[8..8 + nlen]).into_owned();
        }
    }
    Some(IfInfo {
        index,
        name,
        flags,
        xflags,
        data,
    })
}

/// Walk a buffer of routing messages and return the RTM_IFINFO entries.
pub fn parse_iflist(buf: &[u8]) -> Vec<IfInfo> {
    let mut out = Vec::new();
    let mut off = 0;
    while off + 4 <= buf.len() {
        let len = u16_at(buf, off) as usize;
        if len == 0 || off + len > buf.len() {
            break;
        }
        if let Some(mut i) = parse_ifinfo(&buf[off..off + len]) {
            if i.name.is_empty() {
                i.name = index_to_name(i.index).unwrap_or_else(|| format!("if{}", i.index));
            }
            out.push(i);
        }
        off += len;
    }
    out
}

pub fn index_to_name(index: u16) -> Option<String> {
    let mut buf = [0 as libc::c_char; libc::IF_NAMESIZE];
    let p = unsafe { libc::if_indextoname(index as libc::c_uint, buf.as_mut_ptr()) };
    if p.is_null() {
        return None;
    }
    let s = unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) };
    Some(s.to_string_lossy().into_owned())
}

pub fn read_iflist() -> io::Result<Vec<IfInfo>> {
    let buf = sysctl::read_bytes(&[CTL_NET, PF_ROUTE, 0, 0, NET_RT_IFLIST, 0])?;
    Ok(parse_iflist(&buf))
}

pub fn decode_media(status: u64, active: u64) -> Media {
    let ethernet = active & IFM_NMASK == IFM_ETHER;
    Media {
        status_valid: status & IFM_AVALID != 0,
        status_active: status & IFM_ACTIVE != 0,
        ethernet,
        full_duplex: active & IFM_FDX != 0,
        rx_pause: ethernet && active & IFM_ETH_RXPAUSE != 0,
        tx_pause: ethernet && active & IFM_ETH_TXPAUSE != 0,
    }
}

#[repr(C)]
struct IfMediaReq {
    ifm_name: [u8; 16],
    ifm_current: u64,
    ifm_mask: u64,
    ifm_status: u64,
    ifm_active: u64,
    ifm_count: c_int,
    ifm_ulist: *mut u64,
}

const SIOCGIFMEDIA: u64 = osutil::iowr(b'i', 56, std::mem::size_of::<IfMediaReq>());

/// Media for one interface; None if the interface has no media (lo, wg, ...).
pub fn read_media(sock: c_int, name: &str) -> Option<Media> {
    let mut req: IfMediaReq = unsafe { std::mem::zeroed() };
    let n = name.as_bytes();
    if n.len() >= req.ifm_name.len() {
        return None;
    }
    req.ifm_name[..n.len()].copy_from_slice(n);
    osutil::ioctl(sock, SIOCGIFMEDIA, &mut req as *mut _ as *mut _).ok()?;
    Some(decode_media(req.ifm_status, req.ifm_active))
}

const SIOCGIFXFLAGS: u64 = osutil::iowr(b'i', 158, 32);

/// if_xflags via SIOCGIFXFLAGS. The iflist sysctl leaves ifm_xflags zero
/// (rtsock.c sysctl_iflist sets only ifm_flags), so LRO must come from here.
pub fn read_xflags(sock: c_int, name: &str) -> Option<i32> {
    let mut req = [0u8; 32]; // struct ifreq: name[16] + union; ifr_flags is a short
    let n = name.as_bytes();
    if n.len() >= 16 {
        return None;
    }
    req[..n.len()].copy_from_slice(n);
    osutil::ioctl(sock, SIOCGIFXFLAGS, req.as_mut_ptr() as *mut _).ok()?;
    Some(i16::from_ne_bytes([req[16], req[17]]) as u16 as i32)
}

pub struct Snapshot {
    pub ifaces: Vec<IfInfo>,
    pub media: Vec<(String, Media)>,
}

pub fn read() -> io::Result<Snapshot> {
    let mut ifaces = read_iflist()?;
    let mut media = Vec::new();
    let sock = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0) };
    if sock >= 0 {
        let _ = osutil::set_cloexec(sock);
        for i in ifaces.iter_mut() {
            if let Some(x) = read_xflags(sock, &i.name) {
                i.xflags = x;
            }
            if let Some(m) = read_media(sock, &i.name) {
                media.push((i.name.clone(), m));
            }
        }
        unsafe { libc::close(sock) };
    }
    Ok(Snapshot { ifaces, media })
}

/// LINK_STATE_IS_UP from <net/if.h>.
pub fn link_is_up(state: u8) -> bool {
    state >= 4 || state == 0
}

pub fn to_metrics(s: &Snapshot) -> Vec<Metric> {
    macro_rules! c {
        ($n:expr, $h:expr) => {
            Metric::counter($n, $h)
        };
    }
    macro_rules! g {
        ($n:expr, $h:expr) => {
            Metric::gauge($n, $h)
        };
    }
    let mut counters = [
        c!("openbsd_net_iface_rx_packets_total", "Packets received (if_data.ifi_ipackets)"),
        c!("openbsd_net_iface_tx_packets_total", "Packets sent (ifi_opackets)"),
        c!("openbsd_net_iface_rx_bytes_total", "Bytes received (ifi_ibytes)"),
        c!("openbsd_net_iface_tx_bytes_total", "Bytes sent (ifi_obytes)"),
        c!("openbsd_net_iface_rx_errors_total", "Input errors (ifi_ierrors)"),
        c!("openbsd_net_iface_tx_errors_total", "Output errors (ifi_oerrors)"),
        c!("openbsd_net_iface_rx_drops_total", "Input queue drops (ifi_iqdrops)"),
        c!("openbsd_net_iface_tx_drops_total", "Output queue drops (ifi_oqdrops; sum of ifq qdrops)"),
        c!("openbsd_net_iface_collisions_total", "Collisions (ifi_collisions)"),
        c!("openbsd_net_iface_rx_multicast_total", "Multicast packets received (ifi_imcasts)"),
        c!("openbsd_net_iface_tx_multicast_total", "Multicast packets sent (ifi_omcasts)"),
        c!("openbsd_net_iface_rx_noproto_total", "Packets for unsupported protocols (ifi_noproto)"),
    ];
    let mut gauges = [
        g!("openbsd_net_iface_admin_up", "1 if IFF_UP is set (administratively up)"),
        g!("openbsd_net_iface_running", "1 if IFF_RUNNING is set (driver resources allocated)"),
        g!("openbsd_net_iface_link_state", "Raw ifi_link_state (0 unknown, 2 down, 4 up, 5 half-duplex, 6 full-duplex)"),
        g!("openbsd_net_iface_link_up", "1 if LINK_STATE_IS_UP(ifi_link_state)"),
        g!("openbsd_net_iface_mtu_bytes", "MTU (ifi_mtu)"),
        g!("openbsd_net_iface_speed_bits_per_second", "Negotiated line rate (ifi_baudrate)"),
        g!("openbsd_net_iface_lro_enabled", "1 if IFXF_LRO (TCP large receive offload) is enabled"),
        g!("openbsd_net_iface_last_change_timestamp_seconds", "Unix time of the last operational state change (ifi_lastchange)"),
    ];
    for i in &s.ifaces {
        let l = [("interface", i.name.as_str())];
        let d = &i.data;
        let cv = [
            d.ipackets, d.opackets, d.ibytes, d.obytes, d.ierrors, d.oerrors, d.iqdrops, d.oqdrops,
            d.collisions, d.imcasts, d.omcasts, d.noproto,
        ];
        for (m, v) in counters.iter_mut().zip(cv) {
            m.push(&l, v as f64);
        }
        let gv = [
            (i.flags & IFF_UP != 0) as u8 as f64,
            (i.flags & IFF_RUNNING != 0) as u8 as f64,
            d.link_state as f64,
            link_is_up(d.link_state) as u8 as f64,
            d.mtu as f64,
            d.baudrate as f64,
            (i.xflags & IFXF_LRO != 0) as u8 as f64,
            d.lastchange,
        ];
        for (m, v) in gauges.iter_mut().zip(gv) {
            m.push(&l, v);
        }
    }
    let mut out: Vec<Metric> = counters.into_iter().chain(gauges).collect();

    let mut active = g!("openbsd_net_iface_media_active", "1 if SIOCGIFMEDIA reports an active link (IFM_ACTIVE)");
    let mut fdx = g!("openbsd_net_iface_media_full_duplex", "1 if the active media is full duplex (IFM_FDX)");
    let mut rxp = g!("openbsd_net_iface_flowcontrol_rx_pause", "1 if receive PAUSE (flow control) is negotiated (IFM_ETH_RXPAUSE)");
    let mut txp = g!("openbsd_net_iface_flowcontrol_tx_pause", "1 if transmit PAUSE (flow control) is negotiated (IFM_ETH_TXPAUSE)");
    for (name, m) in &s.media {
        if !m.status_valid {
            continue;
        }
        let l = [("interface", name.as_str())];
        active.push(&l, m.status_active as u8 as f64);
        fdx.push(&l, m.full_duplex as u8 as f64);
        if m.ethernet {
            rxp.push(&l, m.rx_pause as u8 as f64);
            txp.push(&l, m.tx_pause as u8 as f64);
        }
    }
    out.extend([active, fdx, rxp, txp]);
    out
}
