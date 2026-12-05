//! Streaming helpers over the host's `IBStream`, plus our own in-memory stream
//! used by tests and by the CLI/offline renderer.

#![allow(dead_code)]

use core::ffi::c_void;
use core::sync::atomic::{AtomicU32, Ordering};

use crate::abi::*;

/// Seek mode: from start.
pub const K_SEEK_SET: i32 = 0;
/// Seek mode: from current position.
pub const K_SEEK_CUR: i32 = 1;
/// Seek mode: from end.
pub const K_SEEK_END: i32 = 2;

/// Read exactly `out.len()` bytes from the host stream.
pub unsafe fn read_exact(stream: *mut c_void, out: &mut [u8]) -> bool {
    if stream.is_null() {
        return false;
    }
    let vtbl = *(stream as *mut *const StreamVtbl);
    let mut got: i32 = 0;
    let r = ((*vtbl).read)(
        stream,
        out.as_mut_ptr() as *mut c_void,
        out.len() as i32,
        &mut got,
    );
    // A host stream reports success even for a short read; the byte count is
    // the contract. Returning true here would let a truncated state load.
    (r == K_RESULT_OK || r == K_RESULT_TRUE) && got as usize == out.len()
}

/// Write all bytes to the host stream.
pub unsafe fn write_all(stream: *mut c_void, data: &[u8]) -> bool {
    if stream.is_null() {
        return false;
    }
    let vtbl = *(stream as *mut *const StreamVtbl);
    let mut put: i32 = 0;
    let r = ((*vtbl).write)(
        stream,
        data.as_ptr() as *const c_void,
        data.len() as i32,
        &mut put,
    );
    (r == K_RESULT_OK || r == K_RESULT_TRUE) && put as usize == data.len()
}

/// Read up to `out.len()` bytes; returns how many were read.
pub unsafe fn read_some(stream: *mut c_void, out: &mut [u8]) -> usize {
    if stream.is_null() {
        return 0;
    }
    let vtbl = *(stream as *mut *const StreamVtbl);
    let mut got: i32 = 0;
    let _ = ((*vtbl).read)(
        stream,
        out.as_mut_ptr() as *mut c_void,
        out.len() as i32,
        &mut got,
    );
    got.max(0) as usize
}

/// Read until the stream ends.
pub unsafe fn read_to_end(stream: *mut c_void, limit: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 1024];
    while out.len() < limit {
        let want = buf.len().min(limit - out.len());
        let n = read_some(stream, &mut buf[..want]);
        if n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n]);
    }
    out
}

/// Read a little-endian u32.
pub unsafe fn read_u32(stream: *mut c_void) -> Option<u32> {
    let mut b = [0u8; 4];
    if read_exact(stream, &mut b) {
        Some(u32::from_le_bytes(b))
    } else {
        None
    }
}

/// Read a little-endian f32.
pub unsafe fn read_f32(stream: *mut c_void) -> Option<f32> {
    let mut b = [0u8; 4];
    if read_exact(stream, &mut b) {
        Some(f32::from_le_bytes(b))
    } else {
        None
    }
}

/// Write a little-endian u32.
pub unsafe fn write_u32(stream: *mut c_void, v: u32) -> bool {
    write_all(stream, &v.to_le_bytes())
}

/// Seek the host stream.
pub unsafe fn seek(stream: *mut c_void, pos: i64, mode: i32) -> bool {
    if stream.is_null() {
        return false;
    }
    let vtbl = *(stream as *mut *const StreamVtbl);
    let mut res: i64 = 0;
    ((*vtbl).seek)(stream, pos, mode, &mut res) == K_RESULT_OK
}

/// Current stream position.
pub unsafe fn tell(stream: *mut c_void) -> Option<i64> {
    if stream.is_null() {
        return None;
    }
    let vtbl = *(stream as *mut *const StreamVtbl);
    let mut pos: i64 = 0;
    if ((*vtbl).tell)(stream, &mut pos) == K_RESULT_OK {
        Some(pos)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// In-memory stream
// ---------------------------------------------------------------------------

static MEMORY_STREAM_VTBL: StreamVtbl = StreamVtbl {
    base: FUnknownVtbl {
        query_interface: mem_query,
        add_ref: mem_add_ref,
        release: mem_release,
    },
    read: mem_read,
    write: mem_write,
    seek: mem_seek,
    tell: mem_tell,
};

/// A growable in-memory `IBStream`. Useful for tests and for building a
/// component state blob without a host.
#[repr(C)]
pub struct MemoryStream {
    vtbl: *const StreamVtbl,
    refs: AtomicU32,
    data: Vec<u8>,
    pos: usize,
}

impl MemoryStream {
    /// Create an empty stream.
    pub fn new() -> Self {
        Self {
            vtbl: &MEMORY_STREAM_VTBL,
            refs: AtomicU32::new(1),
            data: Vec::new(),
            pos: 0,
        }
    }

    /// Create a stream over existing bytes.
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        Self {
            vtbl: &MEMORY_STREAM_VTBL,
            refs: AtomicU32::new(1),
            data: bytes,
            pos: 0,
        }
    }

    /// Raw `IBStream*` pointer (owned by this object).
    pub fn as_ptr(&mut self) -> *mut c_void {
        self as *mut Self as *mut c_void
    }

    /// The bytes written so far.
    pub fn bytes(&self) -> &[u8] {
        &self.data
    }
}

impl Default for MemoryStream {
    fn default() -> Self {
        Self::new()
    }
}

unsafe extern "system" fn mem_query(
    this: *mut c_void,
    iid: *const TUID,
    out: *mut *mut c_void,
) -> TResult {
    if out.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    if !iid.is_null() && iid_eq(&*iid, &IID_IBSTREAM) {
        *out = this;
        mem_add_ref(this);
        return K_RESULT_OK;
    }
    *out = core::ptr::null_mut();
    K_NO_INTERFACE
}

unsafe extern "system" fn mem_add_ref(this: *mut c_void) -> u32 {
    let s = &*(this as *mut MemoryStream);
    s.refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn mem_release(this: *mut c_void) -> u32 {
    let s = &*(this as *mut MemoryStream);
    let n = s.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if n == 0 {
        drop(Box::from_raw(this as *mut MemoryStream));
    }
    n
}

unsafe extern "system" fn mem_read(
    this: *mut c_void,
    buffer: *mut c_void,
    num_bytes: i32,
    num_read: *mut i32,
) -> TResult {
    let s = &mut *(this as *mut MemoryStream);
    let want = num_bytes.max(0) as usize;
    let avail = s.data.len().saturating_sub(s.pos);
    let n = want.min(avail);
    if n > 0 && !buffer.is_null() {
        core::ptr::copy_nonoverlapping(s.data.as_ptr().add(s.pos), buffer as *mut u8, n);
    }
    s.pos += n;
    if !num_read.is_null() {
        *num_read = n as i32;
    }
    K_RESULT_OK
}

unsafe extern "system" fn mem_write(
    this: *mut c_void,
    buffer: *const c_void,
    num_bytes: i32,
    num_written: *mut i32,
) -> TResult {
    let s = &mut *(this as *mut MemoryStream);
    let n = num_bytes.max(0) as usize;
    if n > 0 && !buffer.is_null() {
        let src = core::slice::from_raw_parts(buffer as *const u8, n);
        let end = s.pos + n;
        if end > s.data.len() {
            // Truncate/zero-fill up to the write position, then append exactly
            // the bytes being written. (extending by `n` from the old length
            // would overshoot when the write starts inside the buffer.)
            s.data.resize(s.pos, 0);
            s.data.extend_from_slice(src);
        } else {
            s.data[s.pos..end].copy_from_slice(src);
        }
        s.pos = end;
    }
    if !num_written.is_null() {
        *num_written = n as i32;
    }
    K_RESULT_OK
}

unsafe extern "system" fn mem_seek(
    this: *mut c_void,
    pos: i64,
    mode: i32,
    result: *mut i64,
) -> TResult {
    let s = &mut *(this as *mut MemoryStream);
    let base = match mode {
        K_SEEK_SET => 0i64,
        K_SEEK_CUR => s.pos as i64,
        K_SEEK_END => s.data.len() as i64,
        _ => return K_RESULT_INVALID_ARGUMENT,
    };
    let target = (base + pos).max(0) as usize;
    s.pos = target.min(s.data.len().max(target));
    if s.pos > s.data.len() {
        s.data.resize(s.pos, 0);
    }
    if !result.is_null() {
        *result = s.pos as i64;
    }
    K_RESULT_OK
}

unsafe extern "system" fn mem_tell(this: *mut c_void, pos: *mut i64) -> TResult {
    let s = &*(this as *mut MemoryStream);
    if pos.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    *pos = s.pos as i64;
    K_RESULT_OK
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_stream_round_trips() {
        let mut s = MemoryStream::new();
        let p = s.as_ptr();
        unsafe {
            assert!(write_all(p, b"hello world"));
            assert_eq!(tell(p), Some(11));
            assert!(seek(p, 6, K_SEEK_SET));
            let mut buf = [0u8; 5];
            assert!(read_exact(p, &mut buf));
            assert_eq!(&buf, b"world");
            assert!(seek(p, 0, K_SEEK_SET));
            assert_eq!(read_u32(p), Some(0x6c6c6568));
            assert!(seek(p, 0, K_SEEK_END));
            assert!(write_u32(p, 7));
            assert_eq!(s.bytes().len(), 15);
        }
    }

    #[test]
    fn short_reads_and_writes_are_reported() {
        let mut s = MemoryStream::from_bytes(b"abc".to_vec());
        unsafe {
            let mut buf = [0u8; 5];
            assert!(!read_exact(s.as_ptr(), &mut buf), "short read claimed success");
            assert_eq!(&buf[..3], b"abc");
        }
        // A read-only host stream would report fewer bytes than requested.
        let mut empty = MemoryStream::new();
        unsafe {
            let mut buf = [0u8; 4];
            assert!(!read_exact(empty.as_ptr(), &mut buf));
            assert!(write_all(empty.as_ptr(), b"hello"));
            assert!(!read_exact(empty.as_ptr(), &mut buf));
        }
    }

    #[test]
    fn memory_stream_overwrites_across_the_end() {
        let mut s = MemoryStream::from_bytes(b"abcdefghij".to_vec());
        let p = s.as_ptr();
        unsafe {
            assert!(seek(p, 8, K_SEEK_SET));
            assert!(write_all(p, b"XYZ"));
            assert_eq!(s.bytes(), b"abcdefghXYZ");
        }
    }

    #[test]
    fn memory_stream_extends_across_holes() {
        let mut s = MemoryStream::new();
        let p = s.as_ptr();
        unsafe {
            assert!(seek(p, 8, K_SEEK_SET));
            assert!(write_all(p, b"x"));
            assert_eq!(s.bytes().len(), 9);
            assert_eq!(s.bytes()[8], b'x');
        }
    }
}
