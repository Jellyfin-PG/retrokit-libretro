//! Audited subset of libretro.h at the Play! revision in ../PLAY-UPSTREAM.lock.
//! C layouts/constants are independently exercised by the native host harness.
use std::ffi::{c_char, c_void};
pub const API_VERSION: u32 = 1;
pub const SET_PIXEL_FORMAT: u32 = 10;
pub const SET_SUPPORT_NO_GAME: u32 = 18;
pub const SET_MEMORY_MAPS: u32 = 36 | 0x10000;
pub const SET_SUPPORT_ACHIEVEMENTS: u32 = 42 | 0x10000;
pub const PIXEL_XRGB8888: i32 = 1;
pub const DEVICE_JOYPAD: u32 = 1;
pub const DEVICE_ANALOG: u32 = 5;
pub const MEMORY_SAVE_RAM: u32 = 0;
pub const MEMORY_SYSTEM_RAM: u32 = 2;

pub type Environment = unsafe extern "C" fn(u32, *mut c_void) -> bool;
pub type Video = unsafe extern "C" fn(*const c_void, u32, u32, usize);
pub type Audio = unsafe extern "C" fn(i16, i16);
pub type AudioBatch = unsafe extern "C" fn(*const i16, usize) -> usize;
pub type InputPoll = unsafe extern "C" fn();
pub type InputState = unsafe extern "C" fn(u32, u32, u32, u32) -> i16;

#[repr(C)]
pub struct GameInfo {
    pub path: *const c_char,
    pub data: *const c_void,
    pub size: usize,
    pub meta: *const c_char,
}
#[repr(C)]
pub struct SystemInfo {
    pub library_name: *const c_char,
    pub library_version: *const c_char,
    pub valid_extensions: *const c_char,
    pub need_fullpath: bool,
    pub block_extract: bool,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Geometry {
    pub base_width: u32,
    pub base_height: u32,
    pub max_width: u32,
    pub max_height: u32,
    pub aspect_ratio: f32,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Timing {
    pub fps: f64,
    pub sample_rate: f64,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AvInfo {
    pub geometry: Geometry,
    pub timing: Timing,
}
#[repr(C)]
pub struct MemoryDescriptor {
    pub flags: u64,
    pub ptr: *mut c_void,
    pub offset: usize,
    pub start: usize,
    pub select: usize,
    pub disconnect: usize,
    pub len: usize,
    pub addrspace: *const c_char,
}
#[repr(C)]
pub struct MemoryMap {
    pub descriptors: *const MemoryDescriptor,
    pub num_descriptors: u32,
}

pub const GET_CAN_DUPE: u32 = 3;
pub const SET_MESSAGE: u32 = 6;
pub const GET_SYSTEM_DIRECTORY: u32 = 9;
pub const SET_INPUT_DESCRIPTORS: u32 = 11;
pub const SET_HW_RENDER: u32 = 14;
pub const GET_RUMBLE_INTERFACE: u32 = 23;
pub const GET_LOG_INTERFACE: u32 = 27;
pub const GET_SAVE_DIRECTORY: u32 = 31;
pub const SET_SYSTEM_AV_INFO: u32 = 32;
pub const SET_CONTROLLER_INFO: u32 = 35;
pub const SET_GEOMETRY: u32 = 37;
pub const GET_INPUT_BITMASKS: u32 = 51 | 0x10000;
pub const DEVICE_ID_JOYPAD_MASK: u32 = 256;
pub const DEVICE_MASK: u32 = 0xff;
pub const MEMORY_RTC: u32 = 1;
pub const MEMORY_VIDEO_RAM: u32 = 3;
pub const HW_FRAME_BUFFER_VALID: *const c_void = usize::MAX as *const c_void;

#[repr(C)]
pub struct InputDescriptor {
    pub port: u32,
    pub device: u32,
    pub index: u32,
    pub id: u32,
    pub description: *const c_char,
}

#[repr(C)]
pub struct ControllerDescription {
    pub description: *const c_char,
    pub id: u32,
}

#[repr(C)]
pub struct ControllerInfo {
    pub types: *const ControllerDescription,
    pub num_types: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RumbleInterface {
    pub set_rumble_state: Option<unsafe extern "C" fn(u32, i32, u16) -> bool>,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct LogInterface {
    pub log: Option<unsafe extern "C" fn(i32, *const c_char, ...)>,
}

#[repr(C)]
pub struct Message {
    pub msg: *const c_char,
    pub frames: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct HardwareRenderCallback {
    pub context_type: i32,
    pub context_reset: Option<unsafe extern "C" fn()>,
    pub get_current_framebuffer: Option<unsafe extern "C" fn() -> usize>,
    pub get_proc_address:
        Option<unsafe extern "C" fn(*const c_char) -> Option<unsafe extern "C" fn()>>,
    pub depth: bool,
    pub stencil: bool,
    pub bottom_left_origin: bool,
    pub version_major: u32,
    pub version_minor: u32,
    pub cache_context: bool,
    pub context_destroy: Option<unsafe extern "C" fn()>,
    pub debug_context: bool,
}

pub const GET_INPUT_DEVICE_CAPABILITIES: u32 = 24;
pub const GET_LANGUAGE: u32 = 39;
pub const SET_SERIALIZATION_QUIRKS: u32 = 44;
pub const GET_AUDIO_VIDEO_ENABLE: u32 = 47 | 0x10000;
pub const GET_FASTFORWARDING: u32 = 49 | 0x10000;
pub const GET_TARGET_REFRESH_RATE: u32 = 50 | 0x10000;
pub const SET_CORE_OPTIONS_DISPLAY: u32 = 55;
pub const GET_PREFERRED_HW_RENDER: u32 = 56;

#[repr(C)]
pub struct CoreOptionDisplay {
    pub key: *const c_char,
    pub visible: bool,
}
