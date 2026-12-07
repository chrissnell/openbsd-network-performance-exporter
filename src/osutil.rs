//! Small OS helpers: ioctl request encoding, fd handling, and time formatting.

use std::io;
use std::os::unix::io::RawFd;
use std::time::{SystemTime, UNIX_EPOCH};

const IOCPARM_MASK: u64 = 0x1fff;
const IOC_OUT: u64 = 0x4000_0000;
const IOC_IN: u64 = 0x8000_0000;

/// <sys/ioccom.h> _IOWR(group, num, len)
pub const fn iowr(group: u8, num: u8, len: usize) -> u64 {
    (IOC_IN | IOC_OUT) | ((len as u64 & IOCPARM_MASK) << 16) | ((group as u64) << 8) | num as u64
}

/// <sys/ioccom.h> _IOR(group, num, len)
pub const fn ior(group: u8, num: u8, len: usize) -> u64 {
    IOC_OUT | ((len as u64 & IOCPARM_MASK) << 16) | ((group as u64) << 8) | num as u64
}

pub fn ioctl(fd: RawFd, req: u64, arg: *mut libc::c_void) -> io::Result<()> {
    let rc = unsafe { libc::ioctl(fd, req as _, arg) };
    if rc == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn set_cloexec(fd: RawFd) -> io::Result<()> {
    let rc = unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    if rc == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn open_rdonly(path: &str) -> io::Result<RawFd> {
    let c = std::ffi::CString::new(path).unwrap();
    let fd = unsafe { libc::open(c.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) };
    if fd == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(fd)
}

pub fn dup_cloexec(fd: RawFd) -> io::Result<RawFd> {
    let nfd = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0) };
    if nfd == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(nfd)
}

pub fn now_unix() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Days since 1970-01-01 to (year, month, day). Howard Hinnant's algorithm.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// UTC timestamp formatted as 20261207T141513Z.
pub fn fmt_utc_compact(secs: f64) -> String {
    let s = secs.floor() as i64;
    let (y, mo, d) = civil_from_days(s.div_euclid(86_400));
    let t = s.rem_euclid(86_400);
    format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}Z",
        y,
        mo,
        d,
        t / 3600,
        (t % 3600) / 60,
        t % 60
    )
}

/// UTC timestamp formatted as 2026-12-07T14:15:13.123Z.
pub fn fmt_utc_iso(secs: f64) -> String {
    let s = secs.floor() as i64;
    let ms = ((secs - secs.floor()) * 1000.0) as u32;
    let (y, mo, d) = civil_from_days(s.div_euclid(86_400));
    let t = s.rem_euclid(86_400);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        y,
        mo,
        d,
        t / 3600,
        (t % 3600) / 60,
        t % 60,
        ms
    )
}

/// Strip trailing unit digits: "ix0" -> "ix", "vlan12" -> "vlan".
pub fn driver_of(ifname: &str) -> &str {
    ifname.trim_end_matches(|c: char| c.is_ascii_digit())
}

/// True for names shaped like a device instance: lowercase letters then digits.
pub fn looks_like_device(s: &str) -> bool {
    let drv = driver_of(s);
    !drv.is_empty()
        && drv.len() < s.len()
        && drv.chars().all(|c| c.is_ascii_lowercase())
}
