use libc::c_int;
use std::io;

#[cfg(target_os = "openbsd")]
mod imp {
    use libc::{c_int, c_void, size_t, sysctl};
    use std::io;
    use std::mem::{size_of, MaybeUninit};

    fn raw(mib: &[c_int], buf: *mut c_void, len: &mut size_t) -> io::Result<()> {
        let mut mib_mut = mib.to_vec();
        let rc = unsafe {
            sysctl(
                mib_mut.as_mut_ptr(),
                mib.len() as u32,
                buf,
                len,
                std::ptr::null_mut(),
                0,
            )
        };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn read_struct<T>(mib: &[c_int]) -> io::Result<T> {
        let mut out: MaybeUninit<T> = MaybeUninit::zeroed();
        let mut len: size_t = size_of::<T>();
        raw(mib, out.as_mut_ptr() as *mut c_void, &mut len)?;
        if len != size_of::<T>() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("sysctl returned {} bytes, expected {}", len, size_of::<T>()),
            ));
        }
        Ok(unsafe { out.assume_init() })
    }

    pub fn read_bytes(mib: &[c_int]) -> io::Result<Vec<u8>> {
        for _ in 0..5 {
            let mut len: size_t = 0;
            raw(mib, std::ptr::null_mut(), &mut len)?;
            // Slack for data that grows between the two calls.
            let mut buf = vec![0u8; len + len / 4 + 1024];
            let mut got: size_t = buf.len();
            match raw(mib, buf.as_mut_ptr() as *mut c_void, &mut got) {
                Ok(()) => {
                    buf.truncate(got);
                    return Ok(buf);
                }
                Err(e) if e.raw_os_error() == Some(libc::ENOMEM) => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::new(io::ErrorKind::Other, "sysctl buffer kept growing"))
    }
}

#[cfg(target_os = "openbsd")]
pub use imp::{read_bytes, read_struct};

#[cfg(not(target_os = "openbsd"))]
pub fn read_struct<T>(_mib: &[c_int]) -> io::Result<T> {
    Err(unsupported())
}

#[cfg(not(target_os = "openbsd"))]
pub fn read_bytes(_mib: &[c_int]) -> io::Result<Vec<u8>> {
    Err(unsupported())
}

#[cfg(not(target_os = "openbsd"))]
fn unsupported() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "sysctl only supported on OpenBSD")
}

pub fn read_string(mib: &[c_int], _max_len: usize) -> io::Result<String> {
    let mut buf = read_bytes(mib)?;
    if let Some(n) = buf.iter().position(|&b| b == 0) {
        buf.truncate(n);
    }
    String::from_utf8(buf).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn read_int(mib: &[c_int]) -> io::Result<c_int> {
    read_struct::<c_int>(mib)
}
