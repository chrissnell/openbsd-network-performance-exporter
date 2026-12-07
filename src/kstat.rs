//! kstat(4) reader: /dev/kstat ioctls and key/value record parsing.
//! Layouts from <sys/kstat.h> (OpenBSD 8.0), verified with sizeof/offsetof.

use crate::osutil;
use std::io;
use std::os::unix::io::RawFd;

pub const KSTAT_STRLEN: usize = 32;
pub const KSTAT_KV_NAMELEN: usize = 16;
pub const KSTAT_KV_SIZE: usize = 40;
const KSTATIOC_F_IGNVER: u32 = 1;

pub const KSTAT_T_RAW: u32 = 0;
pub const KSTAT_T_KV: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Timespec {
    pub tv_sec: i64,
    pub tv_nsec: i64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct KstatReq {
    pub ks_rflags: u32,
    pub ks_version: u32,
    pub ks_id: u64,
    pub ks_provider: [u8; KSTAT_STRLEN],
    pub ks_instance: u32,
    pub ks_name: [u8; KSTAT_STRLEN],
    pub ks_unit: u32,
    pub ks_created: Timespec,
    pub ks_updated: Timespec,
    pub ks_interval: Timespec,
    pub ks_type: u32,
    pub ks_state: u32,
    pub ks_data: *mut libc::c_void,
    pub ks_datalen: usize,
    pub ks_dataver: u32,
}

impl Default for KstatReq {
    fn default() -> Self {
        // All-zero is a valid initial request.
        unsafe { std::mem::zeroed() }
    }
}

pub const KSTATIOC_VERSION: u64 = osutil::ior(b'k', 1, 4);
pub const KSTATIOC_FIND_ID: u64 = osutil::iowr(b'k', 2, std::mem::size_of::<KstatReq>());
pub const KSTATIOC_NFIND_ID: u64 = osutil::iowr(b'k', 3, std::mem::size_of::<KstatReq>());

// enum kstat_kv_type
pub const KV_T_NULL: u32 = 0;
pub const KV_T_BOOL: u32 = 1;
pub const KV_T_COUNTER64: u32 = 2;
pub const KV_T_COUNTER32: u32 = 3;
pub const KV_T_UINT64: u32 = 4;
pub const KV_T_INT64: u32 = 5;
pub const KV_T_UINT32: u32 = 6;
pub const KV_T_INT32: u32 = 7;
pub const KV_T_ISTR: u32 = 8;
pub const KV_T_STR: u32 = 9;
pub const KV_T_BYTES: u32 = 10;
pub const KV_T_TEMP: u32 = 11;
pub const KV_T_COUNTER16: u32 = 12;
pub const KV_T_UINT16: u32 = 13;
pub const KV_T_INT16: u32 = 14;
pub const KV_T_FREQ: u32 = 15;
pub const KV_T_WATTS: u32 = 19;

#[derive(Clone, Debug, PartialEq)]
pub enum KvValue {
    Counter(u64),
    Unsigned(u64),
    Signed(i64),
    Bool(bool),
    Str(String),
    Bytes(Vec<u8>),
    Null,
}

impl KvValue {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            KvValue::Counter(v) | KvValue::Unsigned(v) => Some(*v as f64),
            KvValue::Signed(v) => Some(*v as f64),
            KvValue::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self {
            KvValue::Counter(v) | KvValue::Unsigned(v) => Some(*v),
            KvValue::Signed(v) if *v >= 0 => Some(*v as u64),
            KvValue::Bool(b) => Some(*b as u64),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Kv {
    pub key: String,
    pub ktype: u32,
    pub unit: u32,
    pub value: KvValue,
}

impl Kv {
    pub fn unit_name(&self) -> &'static str {
        match self.unit {
            1 => "packets",
            2 => "bytes",
            3 => "cycles",
            _ => "",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Record {
    pub id: u64,
    pub provider: String,
    pub instance: u32,
    pub name: String,
    pub unit: u32,
    pub ks_type: u32,
    pub updated: Timespec,
    pub kvs: Vec<Kv>,
    pub raw: Vec<u8>,
}

impl Record {
    pub fn get(&self, key: &str) -> Option<&KvValue> {
        self.kvs.iter().find(|k| k.key == key).map(|k| &k.value)
    }

    pub fn get_u64(&self, key: &str) -> Option<u64> {
        self.get(key).and_then(|v| v.as_u64())
    }
}

fn cstr(b: &[u8]) -> String {
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..n]).into_owned()
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_ne_bytes(b[o..o + 2].try_into().unwrap())
}
fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_ne_bytes(b[o..o + 4].try_into().unwrap())
}
fn u64_at(b: &[u8], o: usize) -> u64 {
    u64::from_ne_bytes(b[o..o + 8].try_into().unwrap())
}

/// Parse a KSTAT_T_KV data buffer, mirroring kstat(1)'s walk including
/// trailing STR/BYTES payloads rounded to 8-byte alignment.
pub fn parse_kv(data: &[u8]) -> Vec<Kv> {
    let mut out = Vec::new();
    let mut off = 0usize;
    while off + KSTAT_KV_SIZE <= data.len() {
        let kv = &data[off..off + KSTAT_KV_SIZE];
        off += KSTAT_KV_SIZE;
        let key = cstr(&kv[..KSTAT_KV_NAMELEN]);
        let v = &kv[16..32];
        let ktype = u32_at(kv, 32);
        let unit = u32_at(kv, 36);
        let value = match ktype {
            KV_T_NULL => KvValue::Null,
            KV_T_BOOL => KvValue::Bool(u32_at(v, 0) != 0),
            KV_T_COUNTER64 => KvValue::Counter(u64_at(v, 0)),
            KV_T_COUNTER32 => KvValue::Counter(u32_at(v, 0) as u64),
            KV_T_COUNTER16 => KvValue::Counter(u16_at(v, 0) as u64),
            KV_T_UINT64 | KV_T_TEMP | KV_T_FREQ..=KV_T_WATTS => {
                KvValue::Unsigned(u64_at(v, 0))
            }
            KV_T_UINT32 => KvValue::Unsigned(u32_at(v, 0) as u64),
            KV_T_UINT16 => KvValue::Unsigned(u16_at(v, 0) as u64),
            KV_T_INT64 => KvValue::Signed(u64_at(v, 0) as i64),
            KV_T_INT32 => KvValue::Signed(u32_at(v, 0) as i32 as i64),
            KV_T_INT16 => KvValue::Signed(u16_at(v, 0) as i16 as i64),
            KV_T_ISTR => KvValue::Str(cstr(v)),
            KV_T_STR | KV_T_BYTES => {
                let blen = (u64_at(v, 0) as usize).min(data.len() - off);
                let payload = data[off..off + blen].to_vec();
                off += (blen + 7) & !7;
                if ktype == KV_T_STR {
                    KvValue::Str(cstr(&payload))
                } else {
                    KvValue::Bytes(payload)
                }
            }
            _ => KvValue::Null,
        };
        out.push(Kv {
            key,
            ktype,
            unit,
            value,
        });
    }
    out
}

/// Which kstats the exporter reads on every cycle. Generic over drivers:
/// ifq software queues ("txq"/"rxq") on any interface, plus "<drv>-txq",
/// "<drv>-rxq", "<drv>-stats" where <drv> is the provider's driver name.
pub fn is_wanted(provider: &str, name: &str) -> bool {
    if !osutil::looks_like_device(provider) {
        return false;
    }
    if name == "txq" || name == "rxq" {
        return true;
    }
    let drv = osutil::driver_of(provider);
    match name.strip_prefix(drv).and_then(|r| r.strip_prefix('-')) {
        Some(rest) => rest == "txq" || rest == "rxq" || rest == "stats",
        None => false,
    }
}

/// Format a record like kstat(1) does, for diagnostic bundles.
pub fn format_record(r: &Record) -> String {
    let mut s = format!("{}:{}:{}:{}\n", r.provider, r.instance, r.name, r.unit);
    if r.ks_type != KSTAT_T_KV {
        s.push_str(&format!("\t<{} bytes of type {} data>\n", r.raw.len(), r.ks_type));
        return s;
    }
    for kv in &r.kvs {
        let val = match &kv.value {
            KvValue::Counter(v) | KvValue::Unsigned(v) => v.to_string(),
            KvValue::Signed(v) => v.to_string(),
            KvValue::Bool(b) => b.to_string(),
            KvValue::Str(x) => x.clone(),
            KvValue::Bytes(b) => format!("<{} bytes>", b.len()),
            KvValue::Null => "null".to_string(),
        };
        let unit = kv.unit_name();
        if unit.is_empty() {
            s.push_str(&format!("{:>16}: {}\n", kv.key, val));
        } else {
            s.push_str(&format!("{:>16}: {} {}\n", kv.key, val, unit));
        }
    }
    s
}

pub struct Kstat {
    fd: RawFd,
    buf: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Header {
    pub id: u64,
    pub provider: String,
    pub name: String,
}

impl Kstat {
    /// Use an inherited descriptor (opened by rc.d as root) or open /dev/kstat.
    pub fn open(fd: Option<RawFd>) -> io::Result<Self> {
        let fd = match fd {
            Some(fd) => {
                osutil::set_cloexec(fd)?;
                fd
            }
            None => osutil::open_rdonly("/dev/kstat")?,
        };
        let mut version: u32 = 0;
        osutil::ioctl(fd, KSTATIOC_VERSION, &mut version as *mut u32 as *mut _)?;
        Ok(Kstat {
            fd,
            buf: vec![0u8; 16 * 1024],
        })
    }

    pub fn try_clone(&self) -> io::Result<Self> {
        Ok(Kstat {
            fd: osutil::dup_cloexec(self.fd)?,
            buf: vec![0u8; 16 * 1024],
        })
    }

    /// Enumerate all kstats without reading their data (no driver ks_read).
    pub fn list(&self) -> io::Result<Vec<Header>> {
        let mut out = Vec::new();
        let mut id = 0u64;
        loop {
            let mut req = KstatReq {
                ks_rflags: KSTATIOC_F_IGNVER,
                ks_id: id + 1,
                ..Default::default()
            };
            match osutil::ioctl(self.fd, KSTATIOC_NFIND_ID, &mut req as *mut _ as *mut _) {
                Ok(()) => {}
                Err(e) if e.raw_os_error() == Some(libc::ENOENT) => break,
                Err(e) => return Err(e),
            }
            id = req.ks_id;
            out.push(Header {
                id,
                provider: cstr(&req.ks_provider),
                name: cstr(&req.ks_name),
            });
        }
        Ok(out)
    }

    /// Read one kstat by id. Ok(None) if it disappeared since listing.
    pub fn read(&mut self, id: u64) -> io::Result<Option<Record>> {
        for _ in 0..3 {
            let mut req = KstatReq {
                ks_rflags: KSTATIOC_F_IGNVER,
                ks_id: id,
                ks_data: self.buf.as_mut_ptr() as *mut _,
                ks_datalen: self.buf.len(),
                ..Default::default()
            };
            match osutil::ioctl(self.fd, KSTATIOC_FIND_ID, &mut req as *mut _ as *mut _) {
                Ok(()) => {}
                Err(e) if e.raw_os_error() == Some(libc::ENOENT) => return Ok(None),
                Err(e) => return Err(e),
            }
            if req.ks_datalen > self.buf.len() {
                self.buf.resize(req.ks_datalen, 0);
                continue;
            }
            let raw = self.buf[..req.ks_datalen].to_vec();
            let kvs = if req.ks_type == KSTAT_T_KV {
                parse_kv(&raw)
            } else {
                Vec::new()
            };
            return Ok(Some(Record {
                id: req.ks_id,
                provider: cstr(&req.ks_provider),
                instance: req.ks_instance,
                name: cstr(&req.ks_name),
                unit: req.ks_unit,
                ks_type: req.ks_type,
                updated: req.ks_updated,
                kvs,
                raw,
            }));
        }
        Err(io::Error::new(io::ErrorKind::Other, "kstat data kept growing"))
    }

    /// Read every kstat accepted by `filter`.
    pub fn read_matching<F: Fn(&Header) -> bool>(&mut self, filter: F) -> io::Result<Vec<Record>> {
        let headers = self.list()?;
        let mut out = Vec::with_capacity(headers.len());
        for h in headers.iter().filter(|h| filter(h)) {
            if let Some(r) = self.read(h.id)? {
                out.push(r);
            }
        }
        Ok(out)
    }
}

impl Drop for Kstat {
    fn drop(&mut self) {
        unsafe {
            libc::close(self.fd);
        }
    }
}
