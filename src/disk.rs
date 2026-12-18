//! Versioned libretro disc control for cores with interchangeable media.
//!
//! The emulator owns the tray, playlist, and any media data retained after a
//! callback. This module only negotiates the frontend's callback ABI.
//! The callback layouts and command IDs follow the [upstream libretro header](https://github.com/libretro/RetroArch/blob/f6f15811a9ecc2eb29e32871941aaedca7487846/libretro-common/include/libretro.h#L8152-L8424).

use crate::{
    Content,
    abi::{Environment, GameInfo},
};
use std::{
    ffi::{CStr, c_char},
    ptr, slice,
};

const SET_DISK_CONTROL_INTERFACE: u32 = 13;
const GET_DISK_CONTROL_INTERFACE_VERSION: u32 = 57;
const SET_DISK_CONTROL_EXT_INTERFACE: u32 = 58;

/// Extended callbacks that the emulator can actually provide. An older frontend
/// can still use all seven base operations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiskExtensions {
    /// Enable saving the last used disc together with `image_path`.
    pub initial_image: bool,
    /// Expose the path for each available disc.
    pub image_path: bool,
    /// Expose a display label for each available disc.
    pub image_label: bool,
}

/// The emulator-side device behind the libretro disc callbacks.
///
/// A disc index at or above `num_images()` denotes an empty drive. To change
/// the selection, eject first and close the tray afterwards. Implementations
/// may reject an operation if the device cannot perform it at that moment.
///
/// All callbacks are serialized with the rest of the core lifecycle. Paths and
/// replacement content borrowed from a frontend last only for that call.
pub trait DiskControl {
    /// Open or close the tray. Return true if it already has the requested state.
    fn set_eject_state(&mut self, ejected: bool) -> bool;
    fn eject_state(&self) -> bool;
    fn image_index(&self) -> u32;
    fn set_image_index(&mut self, index: u32) -> bool;
    fn num_images(&self) -> u32;

    /// Replace a slot while ejected. If `content` is `None`, remove the slot and
    /// shift all later slots down. A fixed playlist may leave this unsupported.
    fn replace_image(&mut self, _index: u32, _content: Option<Content<'_>>) -> bool {
        false
    }

    /// Append an empty slot to the playlist for a later `replace_image`.
    fn add_image(&mut self) -> bool {
        false
    }

    /// Declare extended callbacks before loading content.
    fn extensions(&self) -> DiskExtensions {
        DiskExtensions::default()
    }

    /// Remember a requested initial disc, but do not open it here. During
    /// content load, check that both the index and path match the playlist;
    /// otherwise use disc zero. Discard the request once the load consumes it.
    fn set_initial_image(&mut self, _index: u32, _path: &CStr) -> bool {
        false
    }

    fn image_path(&self, _index: u32) -> Option<&CStr> {
        None
    }

    fn image_label(&self, _index: u32) -> Option<&CStr> {
        None
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
#[doc(hidden)]
pub struct DiskControlCallback {
    pub set_eject_state: unsafe extern "C" fn(bool) -> bool,
    pub get_eject_state: unsafe extern "C" fn() -> bool,
    pub get_image_index: unsafe extern "C" fn() -> u32,
    pub set_image_index: unsafe extern "C" fn(u32) -> bool,
    pub get_num_images: unsafe extern "C" fn() -> u32,
    pub replace_image_index: unsafe extern "C" fn(u32, *const GameInfo) -> bool,
    pub add_image_index: unsafe extern "C" fn() -> bool,
}

type SetInitialImage = unsafe extern "C" fn(u32, *const c_char) -> bool;
type GetImageString = unsafe extern "C" fn(u32, *mut c_char, usize) -> bool;

#[repr(C)]
#[derive(Clone, Copy)]
#[doc(hidden)]
pub struct DiskControlExtCallback {
    pub basic: DiskControlCallback,
    pub set_initial_image: Option<SetInitialImage>,
    pub get_image_path: Option<GetImageString>,
    pub get_image_label: Option<GetImageString>,
}

impl DiskControlExtCallback {
    pub(crate) fn select(&mut self, extensions: DiskExtensions) {
        if !extensions.initial_image {
            self.set_initial_image = None;
        }
        if !extensions.image_path {
            self.get_image_path = None;
        }
        if !extensions.image_label {
            self.get_image_label = None;
        }
    }
}

/// Try v1 only if advertised; fall back to v0 if unrecognized or rejected.
pub(crate) fn register(environment: Environment, mut extended: DiskControlExtCallback) -> bool {
    let mut version = 0u32;
    let has_version = unsafe {
        environment(
            GET_DISK_CONTROL_INTERFACE_VERSION,
            ptr::from_mut(&mut version).cast(),
        )
    };
    if has_version
        && version >= 1
        && unsafe {
            environment(
                SET_DISK_CONTROL_EXT_INTERFACE,
                ptr::from_mut(&mut extended).cast(),
            )
        }
    {
        return true;
    }
    let mut basic = extended.basic;
    unsafe { environment(SET_DISK_CONTROL_INTERFACE, ptr::from_mut(&mut basic).cast()) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub struct InvalidGameInfo;

/// Convert a frontend pointer into borrowed content. A null descriptor differs
/// from a malformed descriptor: disc replacement uses null to remove a slot.
///
/// # Safety
/// A non-null descriptor, path and buffer must be readable with their supplied
/// types, length and terminator and be valid for the returned lifetime.
#[doc(hidden)]
pub unsafe fn content_from_game_info<'a>(
    info: *const GameInfo,
    need_fullpath: bool,
) -> Result<Option<Content<'a>>, InvalidGameInfo> {
    let Some(info) = (unsafe { info.as_ref() }) else {
        return Ok(None);
    };
    if info.size > isize::MAX as usize || (info.size > 0 && info.data.is_null()) {
        return Err(InvalidGameInfo);
    }
    let path = if info.path.is_null() {
        None
    } else {
        Some(unsafe { CStr::from_ptr(info.path) })
    };
    if need_fullpath && path.is_none_or(CStr::is_empty) {
        return Err(InvalidGameInfo);
    }
    let bytes = if info.size == 0 {
        &[]
    } else {
        unsafe { slice::from_raw_parts(info.data.cast(), info.size) }
    };
    Ok(Some(Content { path, bytes }))
}

/// Fill a caller-owned C string buffer only when the entire string fits.
///
/// # Safety
/// When non-null and large enough, `out` must be writable for the returned
/// string's bytes, including the trailing NUL, and must not overlap the source.
#[doc(hidden)]
pub unsafe fn write_c_string(value: Option<&CStr>, out: *mut c_char, len: usize) -> bool {
    let Some(value) = value else { return false };
    let value = value.to_bytes_with_nul();
    if out.is_null() || len < value.len() {
        return false;
    }
    unsafe { ptr::copy_nonoverlapping(value.as_ptr(), out.cast::<u8>(), value.len()) };
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::RefCell,
        ffi::c_void,
        mem::{offset_of, size_of},
    };

    thread_local! {
        static HOST: RefCell<(Option<u32>, bool, Vec<u32>)> =
            const { RefCell::new((None, false, Vec::new())) };
    }

    unsafe extern "C" fn environment(command: u32, data: *mut c_void) -> bool {
        HOST.with_borrow_mut(|(version, accept_extended, seen)| {
            seen.push(command);
            match command {
                GET_DISK_CONTROL_INTERFACE_VERSION => {
                    if let Some(version) = version {
                        unsafe { data.cast::<u32>().write(*version) };
                        true
                    } else {
                        false
                    }
                }
                SET_DISK_CONTROL_EXT_INTERFACE => *accept_extended,
                SET_DISK_CONTROL_INTERFACE => true,
                _ => false,
            }
        })
    }

    unsafe extern "C" fn flag(_: bool) -> bool {
        true
    }
    unsafe extern "C" fn get_flag() -> bool {
        true
    }
    unsafe extern "C" fn index(_: u32) -> bool {
        true
    }
    unsafe extern "C" fn get_index() -> u32 {
        0
    }
    unsafe extern "C" fn replace(_: u32, _: *const GameInfo) -> bool {
        true
    }
    unsafe extern "C" fn initial(_: u32, _: *const c_char) -> bool {
        false
    }
    unsafe extern "C" fn text(_: u32, _: *mut c_char, _: usize) -> bool {
        false
    }

    fn callbacks() -> DiskControlExtCallback {
        DiskControlExtCallback {
            basic: DiskControlCallback {
                set_eject_state: flag,
                get_eject_state: get_flag,
                get_image_index: get_index,
                set_image_index: index,
                get_num_images: get_index,
                replace_image_index: replace,
                add_image_index: get_flag,
            },
            set_initial_image: Some(initial),
            get_image_path: Some(text),
            get_image_label: Some(text),
        }
    }

    #[test]
    fn disk_abi_prefix_and_negotiation() {
        assert_eq!(size_of::<DiskControlCallback>(), 7 * size_of::<usize>());
        assert_eq!(
            offset_of!(DiskControlExtCallback, set_initial_image),
            size_of::<DiskControlCallback>()
        );
        assert_eq!(size_of::<DiskControlExtCallback>(), 10 * size_of::<usize>());

        let mut c = callbacks();
        c.select(DiskExtensions {
            image_label: true,
            ..DiskExtensions::default()
        });
        assert!(
            c.set_initial_image.is_none()
                && c.get_image_path.is_none()
                && c.get_image_label.is_some()
        );

        for (version, accept_extended, commands) in [
            (None, false, vec![57, 13]),
            (Some(0), false, vec![57, 13]),
            (Some(1), true, vec![57, 58]),
            (Some(2), false, vec![57, 58, 13]),
        ] {
            HOST.with_borrow_mut(|host| *host = (version, accept_extended, Vec::new()));
            assert!(register(environment, c));
            HOST.with_borrow(|host| assert_eq!(host.2, commands));
        }
    }

    #[test]
    fn buffer_writes_are_atomic_and_nul_terminated() {
        let mut out = [120u8; 8];
        assert!(!unsafe { write_c_string(Some(c"disc"), out.as_mut_ptr().cast(), 4) });
        assert!(!unsafe { write_c_string(Some(c"disc"), ptr::null_mut(), 8) });
        assert!(!unsafe { write_c_string(None, out.as_mut_ptr().cast(), out.len()) });
        assert_eq!(out, [120; 8]);
        assert!(unsafe { write_c_string(Some(c"disc"), out.as_mut_ptr().cast(), 5) });
        assert_eq!(out, *b"disc\0xxx");
    }

    #[test]
    fn null_means_remove_not_malformed_replacement() {
        assert!(
            unsafe { content_from_game_info(ptr::null(), true) }
                .unwrap()
                .is_none()
        );
        let mut info = GameInfo {
            path: c"disc.bin".as_ptr(),
            data: ptr::null(),
            size: 0,
            meta: ptr::null(),
        };
        let content = unsafe { content_from_game_info(&info, true) }
            .unwrap()
            .unwrap();
        assert_eq!(content.path, Some(c"disc.bin"));
        assert!(content.bytes.is_empty());

        info.size = 1;
        assert!(unsafe { content_from_game_info(&info, false) }.is_err());
        info.data = c"a".as_ptr().cast();
        assert_eq!(
            unsafe { content_from_game_info(&info, false) }
                .unwrap()
                .unwrap()
                .bytes,
            b"a"
        );
        info.path = ptr::null();
        assert!(unsafe { content_from_game_info(&info, true) }.is_err());
    }
}
