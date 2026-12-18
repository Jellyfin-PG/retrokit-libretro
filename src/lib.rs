//! Reusable core-side libretro ABI adapter. No emulator or graphics API is required.
pub mod abi;
pub mod disk;
pub mod frontend;
pub mod options;
pub mod raw;
pub mod subsystems;
pub mod vfs;
use abi::*;
use frontend::Phase;
pub use frontend::{
    AudioVideoEnable, ControllerPort, ControllerType, Frontend, InputBinding, LogLevel,
    RumbleEffect,
};
pub use options::{OptionCategory, OptionDefinition, OptionValue};
use std::{
    any::TypeId,
    cell::RefCell,
    ffi::{CStr, c_void},
    panic::{AssertUnwindSafe, catch_unwind},
    ptr, slice,
    sync::{Mutex, OnceLock},
};
pub use subsystems::{Subsystem, SubsystemMemory, SubsystemRom};

pub struct Metadata {
    pub name: &'static CStr,
    pub version: &'static CStr,
    pub extensions: &'static CStr,
    pub need_fullpath: bool,
    pub block_extract: bool,
    pub no_game: bool,
}
pub struct Content<'a> {
    pub path: Option<&'a CStr>,
    pub bytes: &'a [u8],
}
#[derive(Clone, Copy, Default)]
pub struct Pad {
    pub buttons: u16,
    pub axes: [[i16; 2]; 2],
}
pub struct Frame<'a> {
    pub width: u32,
    pub height: u32,
    pub video: &'a [u32],
    pub stereo: &'a [[i16; 2]],
}
/// Typed frame delivery; existing users can keep returning an XRGB8888 Frame.
pub enum VideoFrame<'a> {
    Xrgb8888 {
        pixels: &'a [u32],
        width: u32,
        height: u32,
    },
    Rgb565 {
        pixels: &'a [u16],
        width: u32,
        height: u32,
    },
    Rgb1555 {
        pixels: &'a [u16],
        width: u32,
        height: u32,
    },
    Hardware {
        width: u32,
        height: u32,
    },
    Duplicate {
        width: u32,
        height: u32,
    },
    None,
}

pub struct Output<'a> {
    pub video: VideoFrame<'a>,
    pub stereo: &'a [[i16; 2]],
}

#[repr(i32)]
#[derive(PartialEq, Eq, Clone, Copy)]
pub enum PixelFormat {
    Rgb1555 = 0,
    Xrgb8888 = PIXEL_XRGB8888,
    Rgb565 = 2,
}

#[derive(Clone, Copy)]
pub enum Memory {
    Save,
    System,
    Rtc,
    Video,
}

/// One frontend memory descriptor. Address decoding follows libretro.h. Its
/// region comes from stable RAM or a raw region with the same lifetime contract.
pub struct MemoryMapping {
    pub region: MemoryRegion,
    pub flags: u64,
    pub offset: usize,
    pub start: usize,
    pub select: usize,
    pub disconnect: usize,
    pub len: usize,
    pub address_space: Option<&'static CStr>,
}
impl MemoryMapping {
    pub fn linear(region: MemoryRegion, start: usize) -> Option<Self> {
        let len = region.len();
        (len.is_power_of_two() && start.is_multiple_of(len)).then_some(Self {
            region,
            flags: 0,
            offset: 0,
            start,
            select: 0,
            disconnect: 0,
            len,
            address_space: None,
        })
    }

    fn descriptor(self) -> Option<MemoryDescriptor> {
        if self.len == 0 || self.offset.checked_add(self.len)? > self.region.len() {
            return None;
        }
        Some(MemoryDescriptor {
            flags: self.flags,
            ptr: self.region.as_ptr().cast(),
            offset: self.offset,
            start: self.start,
            select: self.select,
            disconnect: self.disconnect,
            len: self.len,
            addrspace: self.address_space.map_or(ptr::null(), CStr::as_ptr),
        })
    }
}
/// Raw view of frontend-visible memory. The owner keeps this address and length
/// stable until unload and prevents simultaneous host and core access.
pub struct MemoryRegion {
    ptr: std::ptr::NonNull<u8>,
    len: usize,
}
impl MemoryRegion {
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn as_ptr(&self) -> *mut u8 {
        self.ptr.as_ptr()
    }
    /// # Safety
    /// The allocation must stay valid through unload, the pointer must retain
    /// write provenance, and all host/core accesses must be sequenced. Use
    /// `StableRam` when the backend does not already enforce these guarantees.
    pub unsafe fn from_raw_parts(ptr: std::ptr::NonNull<u8>, len: usize) -> Self {
        Self { ptr, len }
    }
}
/// Fixed address storage that does not hand overlapping Rust slice references
/// to a caller while the C frontend holds a raw pointer to the same bytes.
pub struct StableRam<const N: usize>(std::ptr::NonNull<[std::cell::UnsafeCell<u8>]>);

// SAFETY: the allocation is owned by this StableRam, and its safe methods do
// not allow shared concurrent mutation. Frontend raw access is subject to the
// same-thread, sequential ABI contract. StableRam is intentionally not Sync.
unsafe impl<const N: usize> Send for StableRam<N> {}

impl<const N: usize> Default for StableRam<N> {
    fn default() -> Self {
        let ram: Box<[_]> = (0..N).map(|_| std::cell::UnsafeCell::new(0)).collect();
        // SAFETY: Box::into_raw is never null, including an empty slice.
        Self(unsafe { std::ptr::NonNull::new_unchecked(Box::into_raw(ram)) })
    }
}
impl<const N: usize> Drop for StableRam<N> {
    fn drop(&mut self) {
        // SAFETY: this owner has the sole allocation handle, reconstructed once.
        unsafe { drop(Box::from_raw(self.0.as_ptr())) };
    }
}
impl<const N: usize> StableRam<N> {
    pub fn region(&self) -> MemoryRegion {
        // Keep provenance for the whole allocation, not the first byte only.
        // Avoid recreating a Box or mutable slice while the frontend may hold it.
        MemoryRegion {
            ptr: self.0.cast(),
            len: N,
        }
    }
    pub fn read(&self, index: usize) -> u8 {
        assert!(index < N, "RAM read out of bounds");
        unsafe { self.0.cast::<u8>().as_ptr().add(index).read() }
    }
    pub fn write(&mut self, offset: usize, data: &[u8]) {
        assert!(
            offset <= N && data.len() <= N - offset,
            "RAM write out of bounds"
        );
        unsafe {
            ptr::copy_nonoverlapping(
                data.as_ptr(),
                self.0.cast::<u8>().as_ptr().add(offset),
                data.len(),
            );
        }
    }
    pub fn clear(&mut self) {
        unsafe { self.0.cast::<u8>().as_ptr().write_bytes(0, N) };
    }
}

pub trait Core: Default + Send + 'static {
    const METADATA: Metadata;
    const PIXEL_FORMAT: PixelFormat = PixelFormat::Xrgb8888;
    const OPTION_CATEGORIES: &'static [OptionCategory] = &[];
    const OPTIONS: &'static [OptionDefinition] = &[];
    const INPUT_BINDINGS: &'static [InputBinding] = &[];
    const CONTROLLER_PORTS: &'static [ControllerPort] = &[];
    const SUBSYSTEMS: &'static [Subsystem] = &[];
    /// Set this only once the frontend memory map, game identification and unlocks
    /// are verified. Exposing ordinary system RAM alone does not enable achievements.
    const ACHIEVEMENT_SUPPORT: bool = false;
    fn av_info() -> AvInfo;
    /// Register static optional interfaces for which the crate has no wrapper.
    /// Runs as part of retro_set_environment, before init.
    fn configure(&mut self, _frontend: &mut Frontend<'_>) {}
    fn init(&mut self) {}
    fn deinit(&mut self) {}
    fn init_with_frontend(&mut self, _frontend: &mut Frontend<'_>) {
        self.init();
    }
    fn load(&mut self, content: Option<Content<'_>>) -> bool;
    fn load_with_frontend(
        &mut self,
        content: Option<Content<'_>>,
        _frontend: &mut Frontend<'_>,
    ) -> bool {
        self.load(content)
    }
    /// Opt in to subsystem loads through SUBSYSTEMS or custom configure metadata.
    fn load_special(
        &mut self,
        _kind: u32,
        _content: &[Option<Content<'_>>],
        _frontend: &mut Frontend<'_>,
    ) -> bool {
        false
    }
    fn option_changed(&mut self, _key: &CStr, _value: &CStr) {}
    fn controller_changed(&mut self, _port: u32, _device: u32) {}
    fn disk(&mut self) -> Option<&mut dyn disk::DiskControl> {
        None
    }
    fn cheat_reset(&mut self) {}
    fn cheat_set(&mut self, _index: u32, _enabled: bool, _code: &CStr) {}
    fn unload(&mut self) {}
    fn reset(&mut self);
    fn run(&mut self, pads: [Pad; 2]) -> Frame<'_>;
    /// Backends with different pixel formats or hardware rendering override
    /// this method. Use the frontend handle for e.g. rumble or video geometry.
    fn run_with_frontend(&mut self, pads: [Pad; 2], _frontend: &mut Frontend<'_>) -> Output<'_> {
        let frame = self.run(pads);
        Output {
            video: VideoFrame::Xrgb8888 {
                pixels: frame.video,
                width: frame.width,
                height: frame.height,
            },
            stereo: frame.stereo,
        }
    }
    fn region(&self) -> u32 {
        0
    }
    fn state_size(&self) -> usize {
        0
    }
    fn save_state(&self, _output: &mut [u8]) -> bool {
        false
    }
    fn load_state(&mut self, _input: &[u8]) -> bool {
        false
    }
    /// Exposed allocations must stay at a fixed address through run/reset/state load,
    /// until unload. Frontend and core must not access them concurrently.
    fn memory(&mut self, _kind: Memory) -> Option<MemoryRegion> {
        None
    }
    /// Optional fallback for a single aligned system RAM range.
    /// Overriding memory_map takes precedence when it returns any descriptors.
    /// Raw memory IDs can identify a subsystem's custom persistent memory.
    /// Override this to expose those IDs while keeping normal regions available.
    fn memory_id(&mut self, id: u32) -> Option<MemoryRegion> {
        let kind = match id {
            MEMORY_SAVE_RAM => Memory::Save,
            MEMORY_SYSTEM_RAM => Memory::System,
            MEMORY_RTC => Memory::Rtc,
            MEMORY_VIDEO_RAM => Memory::Video,
            _ => return None,
        };
        self.memory(kind)
    }
    fn system_ram_base(&self) -> Option<usize> {
        None
    }
    fn memory_map(&mut self) -> Vec<MemoryMapping> {
        Vec::new()
    }
}
#[derive(Default, Clone, Copy)]
struct Callbacks {
    environment: Option<Environment>,
    video: Option<Video>,
    audio: Option<Audio>,
    audio_batch: Option<AudioBatch>,
    poll: Option<InputPoll>,
    input: Option<InputState>,
}
#[doc(hidden)]
pub struct Runtime<T: Core> {
    core: T,
    callbacks: Callbacks,
    devices: [u32; 2],
    option_values: options::OptionsState,
    input_registration: Option<frontend::InputRegistration>,
    subsystem_registrations: Vec<subsystems::SubsystemRegistration>,
    rumble: RumbleInterface,
    logger: LogInterface,
    input_bitmask: bool,
    video_dupe: bool,
    hardware_accepted: bool,
    variable_states: bool,
    initialized: bool,
    loaded: bool,
}
impl<T: Core> Default for Runtime<T> {
    fn default() -> Self {
        Self {
            core: T::default(),
            callbacks: Callbacks::default(),
            devices: [DEVICE_JOYPAD; 2],
            option_values: options::OptionsState::default(),
            input_registration: None,
            subsystem_registrations: Vec::new(),
            rumble: RumbleInterface::default(),
            logger: LogInterface::default(),
            input_bitmask: false,
            video_dupe: false,
            hardware_accepted: false,
            variable_states: false,
            initialized: false,
            loaded: false,
        }
    }
}
impl<T: Core> Runtime<T> {
    pub fn set_env(&mut self, cb: Option<Environment>) {
        self.callbacks.environment = cb;
        if let Some(cb) = cb {
            let mut no_game = T::METADATA.no_game;
            unsafe {
                cb(SET_SUPPORT_NO_GAME, ptr::from_mut(&mut no_game).cast());
            }
            options::register(cb, T::OPTION_CATEGORIES, T::OPTIONS);
            if let Some(registration) = &mut self.input_registration {
                registration.publish(cb);
            } else {
                self.input_registration = Some(frontend::register_input(
                    cb,
                    T::INPUT_BINDINGS,
                    T::CONTROLLER_PORTS,
                ));
            }
            if !T::SUBSYSTEMS.is_empty() {
                // Keep earlier registrations alive; a frontend may retain a
                // shallow copy across repeated environment setup calls.
                self.subsystem_registrations
                    .push(subsystems::register(cb, T::SUBSYSTEMS));
            }
            let mut frontend = Self::frontend(
                cb,
                self.rumble,
                self.logger,
                self.callbacks.input,
                (&mut self.hardware_accepted, &mut self.variable_states),
                Phase::Configure,
            );
            // Avoid aliasing the scoped hardware flag with a mutable core borrow.
            self.core.configure(&mut frontend);
        }
    }
    pub fn set_video(&mut self, v: Option<Video>) {
        self.callbacks.video = v;
    }
    pub fn set_audio(&mut self, v: Option<Audio>) {
        self.callbacks.audio = v;
    }
    pub fn set_audio_batch(&mut self, v: Option<AudioBatch>) {
        self.callbacks.audio_batch = v;
    }
    pub fn set_poll(&mut self, v: Option<InputPoll>) {
        self.callbacks.poll = v;
    }
    pub fn set_input(&mut self, v: Option<InputState>) {
        self.callbacks.input = v;
    }
    fn frontend<'a>(
        environment: Environment,
        rumble: RumbleInterface,
        logger: LogInterface,
        input: Option<InputState>,
        video_state: (&'a mut bool, &'a mut bool),
        phase: Phase,
    ) -> Frontend<'a> {
        Frontend {
            environment,
            rumble,
            logger,
            input,
            hardware_accepted: video_state.0,
            variable_states: video_state.1,
            phase,
            _scope: std::marker::PhantomData,
        }
    }

    fn sync_options(&mut self, env: Environment, force: bool) {
        for (key, value) in self.option_values.sync(env, T::OPTIONS, force) {
            self.core.option_changed(key, value);
        }
    }

    pub fn device(&mut self, port: u32, device: u32) {
        if let Some(p) = self.devices.get_mut(port as usize) {
            *p = device;
        }
        self.core.controller_changed(port, device);
    }

    pub fn init(&mut self, mut disk_callbacks: disk::DiskControlExtCallback) {
        if self.initialized {
            return;
        }
        if let Some(env) = self.callbacks.environment {
            let mut can_dupe = false;
            unsafe {
                self.input_bitmask = env(GET_INPUT_BITMASKS, ptr::null_mut());
                self.video_dupe =
                    env(GET_CAN_DUPE, ptr::from_mut(&mut can_dupe).cast()) && can_dupe;
                let mut rumble = RumbleInterface::default();
                if env(GET_RUMBLE_INTERFACE, ptr::from_mut(&mut rumble).cast()) {
                    self.rumble = rumble;
                }
                let mut logger = LogInterface::default();
                if env(GET_LOG_INTERFACE, ptr::from_mut(&mut logger).cast()) {
                    self.logger = logger;
                }
            }
            let mut frontend = Self::frontend(
                env,
                self.rumble,
                self.logger,
                self.callbacks.input,
                (&mut self.hardware_accepted, &mut self.variable_states),
                Phase::Init,
            );
            self.core.init_with_frontend(&mut frontend);
        } else {
            self.core.init();
        }
        self.initialized = true;
        if let Some(env) = self.callbacks.environment
            && let Some(disk) = self.core.disk()
        {
            disk_callbacks.select(disk.extensions());
            disk::register(env, disk_callbacks);
        }
    }
    /// Dispatch frontend disk callbacks with phase checking. Initial image
    /// selection is the only callback that may run before content is loaded.
    pub fn disk_with<R>(
        &mut self,
        during_load_setup: bool,
        unavailable: R,
        operation: impl FnOnce(&mut dyn disk::DiskControl) -> R,
    ) -> R {
        if !self.initialized || self.loaded == during_load_setup {
            return unavailable;
        }
        self.core.disk().map_or(unavailable, operation)
    }
    pub fn deinit(&mut self) {
        self.unload();
        if self.initialized {
            self.core.deinit();
        }
        self.initialized = false;
        self.core = T::default();
        self.devices = [DEVICE_JOYPAD; 2];
        self.option_values = options::OptionsState::default();
        self.rumble = RumbleInterface::default();
        self.logger = LogInterface::default();
        self.input_bitmask = false;
        self.video_dupe = false;
        self.variable_states = false;
    }
    pub fn unload(&mut self) {
        if !self.loaded {
            return;
        }
        if let Some(cb) = self.callbacks.environment {
            let mut empty = MemoryMap {
                descriptors: ptr::null(),
                num_descriptors: 0,
            };
            let mut achievements = false;
            unsafe {
                cb(
                    SET_SUPPORT_ACHIEVEMENTS,
                    ptr::from_mut(&mut achievements).cast(),
                );
                cb(SET_MEMORY_MAPS, ptr::from_mut(&mut empty).cast());
            }
        }
        self.core.unload();
        self.loaded = false;
        self.hardware_accepted = false;
    }
    /// # Safety
    /// The frontend must supply a valid libretro content descriptor and borrowed storage.
    pub unsafe fn load(&mut self, info: *const GameInfo) -> bool {
        if !self.initialized || self.loaded {
            return false;
        }
        let Ok(content) =
            (unsafe { disk::content_from_game_info(info, T::METADATA.need_fullpath) })
        else {
            return false;
        };
        if content.is_none() && !T::METADATA.no_game {
            return false;
        }
        self.begin_load(|core, frontend| core.load_with_frontend(content, frontend))
    }

    /// # Safety
    /// For a nonzero count, info must point to that many valid descriptors.
    pub unsafe fn load_special(&mut self, kind: u32, info: *const GameInfo, count: usize) -> bool {
        if !self.initialized
            || self.loaded
            || count > isize::MAX as usize / size_of::<GameInfo>()
            || (count > 0 && info.is_null())
        {
            return false;
        }
        let definition = T::SUBSYSTEMS.iter().find(|subsystem| subsystem.id == kind);
        if !T::SUBSYSTEMS.is_empty()
            && !definition.is_some_and(|subsystem| subsystem.roms.len() == count)
        {
            return false;
        }
        let mut content = Vec::new();
        if count > 0 {
            for (index, entry) in unsafe { slice::from_raw_parts(info, count) }
                .iter()
                .enumerate()
            {
                let role = definition.and_then(|d| d.roms.get(index));
                // A wholly zero slot represents omitted optional subsystem data.
                if entry.path.is_null()
                    && entry.data.is_null()
                    && entry.meta.is_null()
                    && entry.size == 0
                {
                    if role.is_some_and(|role| role.required) {
                        return false;
                    }
                    content.push(None);
                } else {
                    let need_path =
                        role.map_or(T::METADATA.need_fullpath, |role| role.need_fullpath);
                    let Ok(parsed) = (unsafe { disk::content_from_game_info(entry, need_path) })
                    else {
                        return false;
                    };
                    content.push(parsed);
                }
            }
        }
        self.begin_load(|core, frontend| core.load_special(kind, &content, frontend))
    }

    fn begin_load(&mut self, load: impl FnOnce(&mut T, &mut Frontend<'_>) -> bool) -> bool {
        let Some(cb) = self.callbacks.environment else {
            return false;
        };
        self.hardware_accepted = false;
        let mut format = T::PIXEL_FORMAT as i32;
        if !unsafe { cb(SET_PIXEL_FORMAT, ptr::from_mut(&mut format).cast()) }
            && T::PIXEL_FORMAT != PixelFormat::Rgb1555
        {
            return false;
        }
        self.sync_options(cb, true);
        let mut frontend = Self::frontend(
            cb,
            self.rumble,
            self.logger,
            self.callbacks.input,
            (&mut self.hardware_accepted, &mut self.variable_states),
            Phase::Load,
        );
        if !load(&mut self.core, &mut frontend) {
            self.hardware_accepted = false;
            return false;
        }
        self.loaded = true;
        // RetroArch can query retro_get_memory_* synchronously while refreshing
        // its cheat or achievement maps. Only these read-only queries may reenter.
        let regions = self.memory_snapshot();
        let _scope = MemoryPublication::enter::<T>(regions);
        let stable_map = self.publish_ram(cb);
        let mut achievements = T::ACHIEVEMENT_SUPPORT && stable_map;
        unsafe {
            cb(
                SET_SUPPORT_ACHIEVEMENTS,
                ptr::from_mut(&mut achievements).cast(),
            )
        };
        true
    }

    fn memory_snapshot(&mut self) -> Vec<(u32, MemoryRegion)> {
        let mut ids = vec![
            MEMORY_SAVE_RAM,
            MEMORY_SYSTEM_RAM,
            MEMORY_RTC,
            MEMORY_VIDEO_RAM,
        ];
        ids.extend(
            T::SUBSYSTEMS
                .iter()
                .flat_map(|system| system.roms)
                .flat_map(|role| role.memory)
                .map(|region| region.id),
        );
        ids.sort_unstable();
        ids.dedup();
        ids.into_iter()
            .filter_map(|id| self.memory(id).map(|region| (id, region)))
            .collect()
    }
    fn publish_ram(&mut self, cb: Environment) -> bool {
        let mut mappings = self.core.memory_map();
        if mappings.is_empty()
            && let Some(start) = self.core.system_ram_base()
            && let Some(data) = self.core.memory(Memory::System)
            && let Some(linear) = MemoryMapping::linear(data, start)
        {
            mappings.push(linear);
        }
        let Ok(count) = u32::try_from(mappings.len()) else {
            return false;
        };
        if count == 0 {
            return false;
        }
        let Some(descriptors) = mappings
            .into_iter()
            .map(MemoryMapping::descriptor)
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        let mut map = MemoryMap {
            descriptors: descriptors.as_ptr(),
            num_descriptors: count,
        };
        unsafe { cb(SET_MEMORY_MAPS, ptr::from_mut(&mut map).cast()) }
    }

    pub fn cheat_reset(&mut self) {
        if self.loaded {
            self.core.cheat_reset();
        }
    }

    /// # Safety
    /// code must be null or point to a valid NUL-terminated string for this call.
    pub unsafe fn cheat_set(&mut self, index: u32, enabled: bool, code: *const std::ffi::c_char) {
        if self.loaded && !code.is_null() {
            self.core
                .cheat_set(index, enabled, unsafe { CStr::from_ptr(code) });
        }
    }

    pub fn reset(&mut self) {
        if self.loaded {
            self.core.reset();
        }
    }
    pub fn region(&self) -> u32 {
        self.core.region()
    }
    pub fn run(&mut self) {
        if !self.loaded {
            return;
        }
        let Some(env) = self.callbacks.environment else {
            return;
        };
        self.sync_options(env, false);
        let mut pads = [Pad::default(); 2];
        if let Some(poll) = self.callbacks.poll {
            unsafe {
                poll();
            }
        }
        if let Some(input) = self.callbacks.input {
            for (port, pad) in pads.iter_mut().enumerate() {
                if !matches!(
                    self.devices[port] & DEVICE_MASK,
                    DEVICE_JOYPAD | DEVICE_ANALOG
                ) {
                    continue;
                }
                let port = port as u32;
                if self.input_bitmask {
                    pad.buttons =
                        unsafe { input(port, DEVICE_JOYPAD, 0, DEVICE_ID_JOYPAD_MASK) } as u16;
                } else {
                    for id in 0..16 {
                        if unsafe { input(port, DEVICE_JOYPAD, 0, id) } != 0 {
                            pad.buttons |= 1 << id;
                        }
                    }
                }
                for (stick, xy) in pad.axes.iter_mut().enumerate() {
                    for (axis, value) in xy.iter_mut().enumerate() {
                        *value = unsafe { input(port, DEVICE_ANALOG, stick as u32, axis as u32) };
                    }
                }
            }
        }
        let mut frontend = Self::frontend(
            env,
            self.rumble,
            self.logger,
            self.callbacks.input,
            (&mut self.hardware_accepted, &mut self.variable_states),
            Phase::Run,
        );
        let f = self.core.run_with_frontend(pads, &mut frontend);
        if let Some(video) = self.callbacks.video {
            deliver_video(
                video,
                f.video,
                T::PIXEL_FORMAT,
                self.hardware_accepted,
                self.video_dupe,
            );
        }
        if !f.stereo.is_empty() {
            if let Some(batch) = self.callbacks.audio_batch {
                // A non-blocking frontend is allowed to consume fewer frames.
                let _ = unsafe { batch(f.stereo.as_ptr().cast(), f.stereo.len()) };
            } else if let Some(sample) = self.callbacks.audio {
                for &[left, right] in f.stereo {
                    unsafe {
                        sample(left, right);
                    }
                }
            }
        }
    }
    pub fn state_size(&self) -> usize {
        if self.loaded {
            self.core.state_size()
        } else {
            0
        }
    }
    /// # Safety
    /// The frontend must provide a valid, writable buffer of at least the supplied size.
    pub unsafe fn serialize(&self, data: *mut c_void, size: usize) -> bool {
        let need = self.state_size();
        !data.is_null()
            && need > 0
            && need <= isize::MAX as usize
            && size >= need
            && self
                .core
                .save_state(unsafe { slice::from_raw_parts_mut(data.cast(), need) })
    }
    /// # Safety
    /// The frontend must provide a valid, readable buffer of the supplied size.
    pub unsafe fn unserialize(&mut self, data: *const c_void, size: usize) -> bool {
        let need = self.state_size();
        !data.is_null()
            && need > 0
            && need <= isize::MAX as usize
            && size > 0
            && size <= isize::MAX as usize
            && (size == need || self.variable_states)
            && self
                .core
                .load_state(unsafe { slice::from_raw_parts(data.cast(), size) })
    }
    pub fn memory(&mut self, id: u32) -> Option<MemoryRegion> {
        if !self.loaded {
            return None;
        }
        self.core.memory_id(id).filter(|region| !region.is_empty())
    }
}

struct PublishedMemory {
    core: TypeId,
    regions: Vec<(u32, MemoryRegion)>,
}

thread_local! {
    static PUBLISHED_MEMORY: RefCell<Option<PublishedMemory>> = const { RefCell::new(None) };
}

struct MemoryPublication(Option<PublishedMemory>);
impl MemoryPublication {
    fn enter<T: Core>(regions: Vec<(u32, MemoryRegion)>) -> Self {
        Self(PUBLISHED_MEMORY.replace(Some(PublishedMemory {
            core: TypeId::of::<T>(),
            regions,
        })))
    }
}
impl Drop for MemoryPublication {
    fn drop(&mut self) {
        PUBLISHED_MEMORY.replace(self.0.take());
    }
}

/// Read-only raw memory metadata permitted during synchronous map publication.
#[doc(hidden)]
pub fn published_memory<T: Core>(id: u32) -> Option<(*mut c_void, usize)> {
    PUBLISHED_MEMORY.with_borrow(|snapshot| {
        let map = snapshot
            .as_ref()
            .filter(|map| map.core == TypeId::of::<T>())?;
        let (_, region) = map.regions.iter().find(|(key, _)| *key == id)?;
        Some((region.as_ptr().cast(), region.len()))
    })
}

fn deliver_video(
    cb: Video,
    frame: VideoFrame<'_>,
    format: PixelFormat,
    hardware: bool,
    can_dupe: bool,
) {
    let (data, width, height, pitch) = match frame {
        VideoFrame::Hardware { width, height } if hardware => {
            (HW_FRAME_BUFFER_VALID, width, height, 0)
        }
        VideoFrame::Duplicate { width, height } if can_dupe => (ptr::null(), width, height, 0),
        VideoFrame::Xrgb8888 {
            pixels,
            width,
            height,
        } if !hardware && format == PixelFormat::Xrgb8888 => {
            let Some(pitch) = software_pitch(width, height, pixels.len(), 4) else {
                return;
            };
            (pixels.as_ptr().cast(), width, height, pitch)
        }
        VideoFrame::Rgb565 {
            pixels,
            width,
            height,
        } if !hardware && format == PixelFormat::Rgb565 => {
            let Some(pitch) = software_pitch(width, height, pixels.len(), 2) else {
                return;
            };
            (pixels.as_ptr().cast(), width, height, pitch)
        }
        VideoFrame::Rgb1555 {
            pixels,
            width,
            height,
        } if !hardware && format == PixelFormat::Rgb1555 => {
            let Some(pitch) = software_pitch(width, height, pixels.len(), 2) else {
                return;
            };
            (pixels.as_ptr().cast(), width, height, pitch)
        }
        _ => return,
    };
    if width > 0 && height > 0 {
        unsafe { cb(data, width, height, pitch) };
    }
}

fn software_pitch(width: u32, height: u32, samples: usize, bpp: usize) -> Option<usize> {
    let pixels = (width as usize).checked_mul(height as usize)?;
    if pixels != samples {
        return None;
    }
    (width as usize).checked_mul(bpp)
}

#[doc(hidden)]
pub fn with<T: Core, R>(
    runtime: &OnceLock<Mutex<Runtime<T>>>,
    fallback: R,
    f: impl FnOnce(&mut Runtime<T>) -> R,
) -> R {
    // Every ABI entry catches Rust panics. A poisoned or reentrant call fails closed
    // instead of unwinding into a host or deadlocking on its callback.
    catch_unwind(AssertUnwindSafe(|| {
        let guard = runtime
            .get_or_init(|| Mutex::new(Runtime::default()))
            .try_lock()
            .ok();
        guard.map(|mut state| f(&mut state))
    }))
    .ok()
    .flatten()
    .unwrap_or(fallback)
}

#[macro_export]
macro_rules! export_core {
    ($core:ty) => {
        #[allow(clippy::missing_safety_doc)]
        mod retro_exports {
            use std::{
                ffi::c_void,
                ptr,
                sync::{Mutex, OnceLock},
            };
            use $crate::{Core, Runtime, abi::*, disk, published_memory, with};
            static RUNTIME: OnceLock<Mutex<Runtime<$core>>> = OnceLock::new();
            const DISK_CALLBACKS: disk::DiskControlExtCallback = disk::DiskControlExtCallback {
                basic: disk::DiskControlCallback {
                    set_eject_state: disk_set_ejected,
                    get_eject_state: disk_ejected,
                    get_image_index: disk_index,
                    set_image_index: disk_set_index,
                    get_num_images: disk_count,
                    replace_image_index: disk_replace,
                    add_image_index: disk_add,
                },
                set_initial_image: Some(disk_initial),
                get_image_path: Some(disk_path),
                get_image_label: Some(disk_label),
            };
            unsafe extern "C" fn disk_set_ejected(ejected: bool) -> bool {
                with(&RUNTIME, false, |r| {
                    r.disk_with(false, false, |d| d.set_eject_state(ejected))
                })
            }
            unsafe extern "C" fn disk_ejected() -> bool {
                with(&RUNTIME, false, |r| {
                    r.disk_with(false, false, |d| d.eject_state())
                })
            }
            unsafe extern "C" fn disk_index() -> u32 {
                with(&RUNTIME, 0, |r| r.disk_with(false, 0, |d| d.image_index()))
            }
            unsafe extern "C" fn disk_set_index(index: u32) -> bool {
                with(&RUNTIME, false, |r| {
                    r.disk_with(false, false, |d| {
                        d.eject_state() && d.set_image_index(index)
                    })
                })
            }
            unsafe extern "C" fn disk_count() -> u32 {
                with(&RUNTIME, 0, |r| r.disk_with(false, 0, |d| d.num_images()))
            }
            unsafe extern "C" fn disk_replace(index: u32, info: *const GameInfo) -> bool {
                with(&RUNTIME, false, |r| {
                    r.disk_with(false, false, |d| {
                        if !d.eject_state() {
                            return false;
                        }
                        unsafe {
                            disk::content_from_game_info(
                                info,
                                <$core as Core>::METADATA.need_fullpath,
                            )
                        }
                        .is_ok_and(|content| d.replace_image(index, content))
                    })
                })
            }
            unsafe extern "C" fn disk_add() -> bool {
                with(&RUNTIME, false, |r| {
                    r.disk_with(false, false, |d| d.eject_state() && d.add_image())
                })
            }
            unsafe extern "C" fn disk_initial(index: u32, path: *const std::ffi::c_char) -> bool {
                with(&RUNTIME, false, |r| {
                    r.disk_with(true, false, |d| {
                        !path.is_null()
                            && d.set_initial_image(index, unsafe { std::ffi::CStr::from_ptr(path) })
                    })
                })
            }
            unsafe extern "C" fn disk_path(
                index: u32,
                out: *mut std::ffi::c_char,
                len: usize,
            ) -> bool {
                with(&RUNTIME, false, |r| {
                    r.disk_with(false, false, |d| unsafe {
                        disk::write_c_string(d.image_path(index), out, len)
                    })
                })
            }
            unsafe extern "C" fn disk_label(
                index: u32,
                out: *mut std::ffi::c_char,
                len: usize,
            ) -> bool {
                with(&RUNTIME, false, |r| {
                    r.disk_with(false, false, |d| unsafe {
                        disk::write_c_string(d.image_label(index), out, len)
                    })
                })
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn retro_api_version() -> u32 {
                API_VERSION
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn retro_set_environment(cb: Option<Environment>) {
                with(&RUNTIME, (), |r| r.set_env(cb));
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn retro_set_video_refresh(cb: Option<Video>) {
                with(&RUNTIME, (), |r| r.set_video(cb));
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn retro_set_audio_sample(cb: Option<Audio>) {
                with(&RUNTIME, (), |r| r.set_audio(cb));
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn retro_set_audio_sample_batch(cb: Option<AudioBatch>) {
                with(&RUNTIME, (), |r| r.set_audio_batch(cb));
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn retro_set_input_poll(cb: Option<InputPoll>) {
                with(&RUNTIME, (), |r| r.set_poll(cb));
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn retro_set_input_state(cb: Option<InputState>) {
                with(&RUNTIME, (), |r| r.set_input(cb));
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn retro_set_controller_port_device(port: u32, device: u32) {
                with(&RUNTIME, (), |r| r.device(port, device));
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn retro_init() {
                with(&RUNTIME, (), |r| r.init(DISK_CALLBACKS));
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn retro_deinit() {
                with(&RUNTIME, (), Runtime::deinit);
            }
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn retro_get_system_info(info: *mut SystemInfo) {
                let m = <$core as Core>::METADATA;
                if !info.is_null() {
                    unsafe {
                        info.write(SystemInfo {
                            library_name: m.name.as_ptr(),
                            library_version: m.version.as_ptr(),
                            valid_extensions: m.extensions.as_ptr(),
                            need_fullpath: m.need_fullpath,
                            block_extract: m.block_extract,
                        });
                    }
                }
            }
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn retro_get_system_av_info(info: *mut AvInfo) {
                if !info.is_null() {
                    with(&RUNTIME, (), |_| unsafe {
                        info.write(<$core as Core>::av_info());
                    });
                }
            }
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn retro_load_game(info: *const GameInfo) -> bool {
                with(&RUNTIME, false, |r| unsafe { r.load(info) })
            }
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn retro_load_game_special(
                kind: u32,
                info: *const GameInfo,
                count: usize,
            ) -> bool {
                with(&RUNTIME, false, |r| unsafe {
                    r.load_special(kind, info, count)
                })
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn retro_unload_game() {
                with(&RUNTIME, (), Runtime::unload);
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn retro_reset() {
                with(&RUNTIME, (), Runtime::reset);
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn retro_run() {
                with(&RUNTIME, (), Runtime::run);
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn retro_get_region() -> u32 {
                with(&RUNTIME, 0, |r| r.region())
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn retro_serialize_size() -> usize {
                with(&RUNTIME, 0, |r| r.state_size())
            }
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn retro_serialize(data: *mut c_void, size: usize) -> bool {
                with(&RUNTIME, false, |r| unsafe { r.serialize(data, size) })
            }
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn retro_unserialize(data: *const c_void, size: usize) -> bool {
                with(&RUNTIME, false, |r| unsafe { r.unserialize(data, size) })
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn retro_get_memory_size(id: u32) -> usize {
                if let Some((_, len)) = published_memory::<$core>(id) {
                    return len;
                }
                with(&RUNTIME, 0, |r| r.memory(id).map_or(0, |m| m.len()))
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn retro_get_memory_data(id: u32) -> *mut c_void {
                if let Some((data, _)) = published_memory::<$core>(id) {
                    return data;
                }
                with(&RUNTIME, ptr::null_mut(), |r| {
                    r.memory(id).map_or(ptr::null_mut(), |m| m.as_ptr().cast())
                })
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn retro_cheat_reset() {
                with(&RUNTIME, (), Runtime::cheat_reset);
            }
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn retro_cheat_set(
                index: u32,
                enabled: bool,
                code: *const std::ffi::c_char,
            ) {
                with(&RUNTIME, (), |r| unsafe {
                    r.cheat_set(index, enabled, code)
                });
            }
        }
    };
}

#[cfg(test)]
mod abi_compatibility {
    use super::{abi::*, raw};

    #[test]
    fn common_wrappers_match_the_complete_reference_bindings() {
        macro_rules! layout {
            ($typed:ty, $raw:ty) => {
                assert_eq!(size_of::<$typed>(), size_of::<$raw>());
                assert_eq!(align_of::<$typed>(), align_of::<$raw>());
            };
        }
        layout!(GameInfo, raw::retro_game_info);
        layout!(SystemInfo, raw::retro_system_info);
        layout!(Geometry, raw::retro_game_geometry);
        layout!(Timing, raw::retro_system_timing);
        layout!(AvInfo, raw::retro_system_av_info);
        layout!(HardwareRenderCallback, raw::retro_hw_render_callback);
        layout!(MemoryMap, raw::retro_memory_map);
        layout!(MemoryDescriptor, raw::retro_memory_descriptor);
        layout!(InputDescriptor, raw::retro_input_descriptor);
        layout!(ControllerInfo, raw::retro_controller_info);
        layout!(CoreOptionDisplay, raw::retro_core_option_display);
        assert_eq!(
            GET_INPUT_BITMASKS,
            raw::RETRO_ENVIRONMENT_GET_INPUT_BITMASKS
        );
        assert_eq!(SET_HW_RENDER, raw::RETRO_ENVIRONMENT_SET_HW_RENDER);
        assert_eq!(
            SET_CONTROLLER_INFO,
            raw::RETRO_ENVIRONMENT_SET_CONTROLLER_INFO
        );
    }
}
