use libc::{c_int, c_void, size_t, sysctl};
use std::io;
use std::mem::{size_of, MaybeUninit};

#[cfg(target_os = "openbsd")]
pub fn read_struct<T>(mib: &[c_int]) -> io::Result<T> {
    let mut mib_mut = mib.to_vec();
    let mut out: MaybeUninit<T> = MaybeUninit::uninit();
    let mut len: size_t = size_of::<T>();
    let rc = unsafe {
        sysctl(
            mib_mut.as_mut_ptr(),
            mib.len() as u32,
            out.as_mut_ptr() as *mut c_void,
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    if len != size_of::<T>() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("sysctl returned {} bytes, expected {}", len, size_of::<T>()),
        ));
    }
    Ok(unsafe { out.assume_init() })
}

#[cfg(target_os = "openbsd")]
pub fn read_string(mib: &[c_int], max_len: usize) -> io::Result<String> {
    let mut mib_mut = mib.to_vec();
    let mut buf = vec![0u8; max_len];
    let mut len: size_t = buf.len();
    let rc = unsafe {
        sysctl(
            mib_mut.as_mut_ptr(),
            mib.len() as u32,
            buf.as_mut_ptr() as *mut c_void,
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    buf.truncate(len);
    if let Some(&0) = buf.last() {
        buf.pop();
    }
    String::from_utf8(buf).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(not(target_os = "openbsd"))]
pub fn read_struct<T>(_mib: &[c_int]) -> io::Result<T> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "sysctl only supported on OpenBSD",
    ))
}

#[cfg(not(target_os = "openbsd"))]
pub fn read_string(_mib: &[c_int], _max_len: usize) -> io::Result<String> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "sysctl only supported on OpenBSD",
    ))
}
