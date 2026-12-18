//! Version 1 of libretro's frontend-owned virtual filesystem.
//!
//! File access stays with the frontend, so virtual paths are not assumed to
//! correspond to locations accessible through Rust's host filesystem API.
//! [Upstream ABI](https://github.com/libretro/RetroArch/blob/f6f15811a9ecc2eb29e32871941aaedca7487846/libretro-common/include/libretro.h#L5789-L5939).

use crate::abi::Environment;
use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    io::{self, Read, Seek, SeekFrom, Write},
    marker::PhantomData,
    ptr::{self, NonNull},
};

const GET_VFS_INTERFACE: u32 = 45 | 0x10000;
const VERSION: u32 = 1;

type Open = unsafe extern "C" fn(*const c_char, u32, u32) -> *mut c_void;
type Close = unsafe extern "C" fn(*mut c_void) -> c_int;
type Number = unsafe extern "C" fn(*mut c_void) -> i64;

#[repr(C)]
#[derive(Clone, Copy)]
struct RawVfsV1 {
    get_path: Option<unsafe extern "C" fn(*mut c_void) -> *const c_char>,
    open: Option<Open>,
    close: Option<Close>,
    size: Option<Number>,
    tell: Option<Number>,
    seek: Option<unsafe extern "C" fn(*mut c_void, i64, c_int) -> i64>,
    read: Option<unsafe extern "C" fn(*mut c_void, *mut c_void, u64) -> i64>,
    write: Option<unsafe extern "C" fn(*mut c_void, *const c_void, u64) -> i64>,
    flush: Option<unsafe extern "C" fn(*mut c_void) -> c_int>,
    remove: Option<unsafe extern "C" fn(*const c_char) -> c_int>,
    rename: Option<unsafe extern "C" fn(*const c_char, *const c_char) -> c_int>,
}

#[repr(C)]
struct RawVfsInfo {
    required_interface_version: u32,
    iface: *mut RawVfsV1,
}

/// Requested access. Write modes that don't specify `Update` may truncate a
/// file that already exists.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read = 1,
    Write = 2,
    ReadWrite = 3,
    /// Open an existing file for reading and writing without truncation.
    Update = 7,
}

/// An advisory hint; the frontend may ignore it.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AccessHint {
    #[default]
    None = 0,
    Frequent = 1,
}

/// A frontend-owned filesystem interface borrowed from the current core call.
/// It does not implement `Send` or `Sync`: use it on the frontend's thread.
pub struct Vfs<'a> {
    interface: RawVfsV1,
    open: Open,
    close: Close,
    _frontend: PhantomData<&'a *mut ()>,
}

impl<'a> Vfs<'a> {
    /// # Safety
    /// The environment callback and returned function pointers must satisfy the
    /// libretro VFS ABI and remain callable on this thread for `'a`. Tie the
    /// returned lifetime to the current frontend borrow.
    pub(crate) unsafe fn query(environment: Environment) -> Option<Self> {
        let mut info = RawVfsInfo {
            required_interface_version: VERSION,
            iface: ptr::null_mut(),
        };
        let accepted = unsafe { environment(GET_VFS_INTERFACE, ptr::from_mut(&mut info).cast()) };
        if !accepted || info.required_interface_version < VERSION || info.iface.is_null() {
            return None;
        }
        // Read only the v1 prefix, even if the frontend also exposes later versions.
        let interface = unsafe { info.iface.read() };
        Some(Self {
            open: interface.open?,
            close: interface.close?,
            interface,
            _frontend: PhantomData,
        })
    }

    pub fn open(&self, path: &CStr, access: Access) -> io::Result<File<'_>> {
        self.open_with_hint(path, access, AccessHint::None)
    }

    pub fn open_with_hint(
        &self,
        path: &CStr,
        access: Access,
        hint: AccessHint,
    ) -> io::Result<File<'_>> {
        let handle = unsafe { (self.open)(path.as_ptr(), access as u32, hint as u32) };
        Ok(File {
            handle: Some(NonNull::new(handle).ok_or_else(|| failure("open"))?),
            interface: &self.interface,
            close: self.close,
            access,
        })
    }

    pub fn remove(&self, path: &CStr) -> io::Result<()> {
        let remove = self.interface.remove.ok_or_else(|| unsupported("remove"))?;
        status(unsafe { remove(path.as_ptr()) }, "remove")
    }

    pub fn rename(&self, old: &CStr, new: &CStr) -> io::Result<()> {
        let rename = self.interface.rename.ok_or_else(|| unsupported("rename"))?;
        status(unsafe { rename(old.as_ptr(), new.as_ptr()) }, "rename")
    }
}

/// A frontend file handle with exclusive cursor access. Close it explicitly to
/// check for close errors; otherwise it is closed once automatically on drop.
pub struct File<'a> {
    handle: Option<NonNull<c_void>>,
    interface: &'a RawVfsV1,
    close: Close,
    access: Access,
}

impl File<'_> {
    pub fn size(&mut self) -> io::Result<u64> {
        let size = self.interface.size.ok_or_else(|| unsupported("size"))?;
        checked_number(unsafe { size(self.raw()) }, "size")
    }

    pub fn tell(&mut self) -> io::Result<u64> {
        let tell = self.interface.tell.ok_or_else(|| unsupported("tell"))?;
        checked_number(unsafe { tell(self.raw()) }, "tell")
    }

    /// Copy the path while the host's returned string is still valid.
    pub fn path(&mut self) -> io::Result<CString> {
        let get = self
            .interface
            .get_path
            .ok_or_else(|| unsupported("get path"))?;
        let path = unsafe { get(self.raw()) };
        if path.is_null() {
            return Err(failure("get path"));
        }
        Ok(unsafe { CStr::from_ptr(path) }.to_owned())
    }

    pub fn close(mut self) -> io::Result<()> {
        self.close_inner()
    }

    fn raw(&self) -> *mut c_void {
        self.handle
            .expect("the file handle has not been closed")
            .as_ptr()
    }

    fn close_inner(&mut self) -> io::Result<()> {
        if let Some(handle) = self.handle.take() {
            // A close failure still consumes the C handle; Drop must not retry.
            status(unsafe { (self.close)(handle.as_ptr()) }, "close")
        } else {
            Ok(())
        }
    }
}

impl Drop for File<'_> {
    fn drop(&mut self) {
        let _ = self.close_inner();
    }
}

impl Read for File<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if self.access == Access::Write {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "file was opened for writing only",
            ));
        }
        if bytes.is_empty() {
            return Ok(0);
        }
        let read = self.interface.read.ok_or_else(|| unsupported("read"))?;
        let count = unsafe { read(self.raw(), bytes.as_mut_ptr().cast(), bytes.len() as u64) };
        checked_count(count, bytes.len(), "read")
    }
}

impl Write for File<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.access == Access::Read {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "file was opened for reading only",
            ));
        }
        if bytes.is_empty() {
            return Ok(0);
        }
        let write = self.interface.write.ok_or_else(|| unsupported("write"))?;
        let count = unsafe { write(self.raw(), bytes.as_ptr().cast(), bytes.len() as u64) };
        checked_count(count, bytes.len(), "write")
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.access == Access::Read {
            return Ok(());
        }
        let flush = self.interface.flush.ok_or_else(|| unsupported("flush"))?;
        status(unsafe { flush(self.raw()) }, "flush")
    }
}

impl Seek for File<'_> {
    fn seek(&mut self, seek_from: SeekFrom) -> io::Result<u64> {
        let seek = self.interface.seek.ok_or_else(|| unsupported("seek"))?;
        // The ABI permits status-only success. Ask tell for the actual offset.
        if self.interface.tell.is_none() {
            return Err(unsupported("tell"));
        }
        let (offset, origin) = match seek_from {
            SeekFrom::Start(offset) => (
                i64::try_from(offset).map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidInput, "seek offset exceeds i64")
                })?,
                0,
            ),
            SeekFrom::Current(offset) => (offset, 1),
            SeekFrom::End(offset) => (offset, 2),
        };
        checked_number(unsafe { seek(self.raw(), offset, origin) }, "seek")?;
        self.tell()
    }
}

fn checked_count(count: i64, len: usize, name: &'static str) -> io::Result<usize> {
    let count = checked_number(count, name)?;
    if count > len as u64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "frontend reported more bytes than the buffer length",
        ));
    }
    Ok(count as usize)
}

fn checked_number(value: i64, name: &'static str) -> io::Result<u64> {
    u64::try_from(value).map_err(|_| failure(name))
}

fn status(result: c_int, name: &'static str) -> io::Result<()> {
    if result == 0 {
        Ok(())
    } else {
        Err(failure(name))
    }
}

fn unsupported(name: &'static str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!("libretro VFS does not expose {name}"),
    )
}

fn failure(name: &'static str) -> io::Error {
    io::Error::other(format!("libretro VFS could not {name}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, io::Cursor, slice};

    thread_local! {
        static CLOSED: Cell<usize> = const { Cell::new(0) };
        static CLOSE_FAILURE: Cell<bool> = const { Cell::new(false) };
        static OVERSIZE_READ: Cell<bool> = const { Cell::new(false) };
        static MODE_AND_HINTS: Cell<(u32, u32)> = const { Cell::new((0, 0)) };
    }

    type MockFile = Cursor<Vec<u8>>;

    unsafe extern "C" fn get_path(_: *mut c_void) -> *const c_char {
        c"mock://disc".as_ptr()
    }

    unsafe extern "C" fn open(path: *const c_char, mode: u32, hints: u32) -> *mut c_void {
        if unsafe { CStr::from_ptr(path) } != c"mock://disc" {
            return ptr::null_mut();
        }
        MODE_AND_HINTS.set((mode, hints));
        Box::into_raw(Box::new(Cursor::new(b"abc".to_vec()))).cast()
    }

    unsafe extern "C" fn close(file: *mut c_void) -> c_int {
        drop(unsafe { Box::from_raw(file.cast::<MockFile>()) });
        CLOSED.set(CLOSED.get() + 1);
        if CLOSE_FAILURE.get() { -1 } else { 0 }
    }

    unsafe extern "C" fn size(file: *mut c_void) -> i64 {
        unsafe { (&*file.cast::<MockFile>()).get_ref().len() as i64 }
    }

    unsafe extern "C" fn tell(file: *mut c_void) -> i64 {
        unsafe { (&*file.cast::<MockFile>()).position() as i64 }
    }

    unsafe extern "C" fn seek(file: *mut c_void, offset: i64, origin: c_int) -> i64 {
        let from = match origin {
            0 => SeekFrom::Start(offset as u64),
            1 => SeekFrom::Current(offset),
            2 => SeekFrom::End(offset),
            _ => return -1,
        };
        if unsafe { (&mut *file.cast::<MockFile>()).seek(from) }.is_ok() {
            0
        } else {
            -1
        }
    }

    unsafe extern "C" fn read(file: *mut c_void, out: *mut c_void, len: u64) -> i64 {
        if OVERSIZE_READ.get() {
            return (len + 1) as i64;
        }
        unsafe {
            (&mut *file.cast::<MockFile>())
                .read(slice::from_raw_parts_mut(out.cast(), len as usize))
        }
        .map_or(-1, |n| n as i64)
    }

    unsafe extern "C" fn write(file: *mut c_void, src: *const c_void, len: u64) -> i64 {
        unsafe {
            (&mut *file.cast::<MockFile>()).write(slice::from_raw_parts(src.cast(), len as usize))
        }
        .map_or(-1, |n| n as i64)
    }

    unsafe extern "C" fn flush(_: *mut c_void) -> c_int {
        0
    }

    static TABLE: RawVfsV1 = RawVfsV1 {
        get_path: Some(get_path),
        open: Some(open),
        close: Some(close),
        size: Some(size),
        tell: Some(tell),
        seek: Some(seek),
        read: Some(read),
        write: Some(write),
        flush: Some(flush),
        remove: None,
        rename: None,
    };

    unsafe extern "C" fn environment(command: u32, data: *mut c_void) -> bool {
        if command != GET_VFS_INTERFACE {
            return false;
        }
        let info = unsafe { &mut *data.cast::<RawVfsInfo>() };
        if info.required_interface_version != 1 {
            return false;
        }
        info.required_interface_version = 3;
        info.iface = ptr::from_ref(&TABLE).cast_mut();
        true
    }

    unsafe extern "C" fn false_environment(_: u32, _: *mut c_void) -> bool {
        false
    }
    unsafe extern "C" fn null_environment(_: u32, _: *mut c_void) -> bool {
        true
    }

    #[test]
    fn requests_v1_and_accepts_a_newer_prefix() {
        let vfs = unsafe { Vfs::query(environment) }.unwrap();
        assert!(unsafe { Vfs::query(false_environment) }.is_none());
        assert!(unsafe { Vfs::query(null_environment) }.is_none());
        assert!(vfs.open(c"missing", Access::Read).is_err());
        let mut file = vfs
            .open_with_hint(c"mock://disc", Access::Update, AccessHint::Frequent)
            .unwrap();
        assert_eq!(MODE_AND_HINTS.get(), (7, 1));
        assert_eq!(file.path().unwrap().as_c_str(), c"mock://disc");
        assert_eq!(file.size().unwrap(), 3);
        assert_eq!(file.seek(SeekFrom::End(-1)).unwrap(), 2);
        assert_eq!(file.tell().unwrap(), 2);
        file.write_all(b"Z").unwrap();
        file.flush().unwrap();
        assert!(file.seek(SeekFrom::Start(u64::MAX)).is_err());
        assert_eq!(file.seek(SeekFrom::Start(0)).unwrap(), 0);
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"abZ");
        assert_eq!(
            vfs.rename(c"a", c"b").unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!(
            vfs.remove(c"a").unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }

    #[test]
    fn handles_drop_once_even_after_close_error_and_reject_bad_counts() {
        CLOSED.set(0);
        let vfs = unsafe { Vfs::query(environment) }.unwrap();
        let mut reader = vfs.open(c"mock://disc", Access::Read).unwrap();
        assert_eq!(
            reader.write(b"x").unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        OVERSIZE_READ.set(true);
        assert_eq!(
            reader.read(&mut [0; 1]).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        OVERSIZE_READ.set(false);
        drop(reader);
        assert_eq!(CLOSED.get(), 1);
        let writer = vfs.open(c"mock://disc", Access::Write).unwrap();
        CLOSE_FAILURE.set(true);
        assert!(writer.close().is_err());
        CLOSE_FAILURE.set(false);
        assert_eq!(CLOSED.get(), 2);
    }
}
