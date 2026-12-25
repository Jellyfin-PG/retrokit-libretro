use mizu_core::{GameBoy, GameBoyConfig, JoypadButton};
use retrokit_libretro::{
    Content, Core, Frame, Frontend, InputBinding, Memory, MemoryMapping, MemoryRegion, Metadata,
    OptionDefinition, OptionValue, Pad,
    abi::{AvInfo, Geometry, Timing},
    raw::{
        RETRO_DEVICE_ID_JOYPAD_A, RETRO_DEVICE_ID_JOYPAD_B, RETRO_DEVICE_ID_JOYPAD_DOWN,
        RETRO_DEVICE_ID_JOYPAD_LEFT, RETRO_DEVICE_ID_JOYPAD_RIGHT, RETRO_DEVICE_ID_JOYPAD_SELECT,
        RETRO_DEVICE_ID_JOYPAD_START, RETRO_DEVICE_ID_JOYPAD_UP, RETRO_DEVICE_JOYPAD,
    },
};
use std::{ffi::CStr, io::Cursor, ptr::NonNull};

const WIDTH: u32 = 160;
const HEIGHT: u32 = 144;
const PIXEL_COUNT: usize = (WIDTH * HEIGHT) as usize;
const GB_CPU_HZ: f64 = 4_194_304.0;
const GB_CYCLES_PER_FRAME: f64 = 456.0 * 154.0;
const GB_FPS: f64 = GB_CPU_HZ / GB_CYCLES_PER_FRAME;
const SAMPLE_RATE: f64 = 44_100.0;
// Fixed upper bound for length-prefixed save states returned by Mizu.
const MAX_STATE_SIZE: usize = 256 * 1024;

const BUTTON_IDS: &[u32] = &[
    RETRO_DEVICE_ID_JOYPAD_B,
    RETRO_DEVICE_ID_JOYPAD_SELECT,
    RETRO_DEVICE_ID_JOYPAD_START,
    RETRO_DEVICE_ID_JOYPAD_UP,
    RETRO_DEVICE_ID_JOYPAD_DOWN,
    RETRO_DEVICE_ID_JOYPAD_LEFT,
    RETRO_DEVICE_ID_JOYPAD_RIGHT,
    RETRO_DEVICE_ID_JOYPAD_A,
];

fn joypad_button(id: u32) -> JoypadButton {
    match id {
        RETRO_DEVICE_ID_JOYPAD_B => JoypadButton::B,
        RETRO_DEVICE_ID_JOYPAD_SELECT => JoypadButton::Select,
        RETRO_DEVICE_ID_JOYPAD_START => JoypadButton::Start,
        RETRO_DEVICE_ID_JOYPAD_UP => JoypadButton::Up,
        RETRO_DEVICE_ID_JOYPAD_DOWN => JoypadButton::Down,
        RETRO_DEVICE_ID_JOYPAD_LEFT => JoypadButton::Left,
        RETRO_DEVICE_ID_JOYPAD_RIGHT => JoypadButton::Right,
        RETRO_DEVICE_ID_JOYPAD_A => JoypadButton::A,
        _ => unreachable!(),
    }
}

/// Wrapper allowing `mizu_core::GameBoy` inside a `retrokit_libretro::Core`.
///
/// # Safety
/// `mizu_core::memory::Bus` stores an optional `Rc<RefCell<dyn SerialDevice>>`.
/// This core never connects a serial device, and the libretro ABI guarantees
/// all core entry points are serialized by the frontend on a single owner.
struct SendGameBoy(GameBoy);
unsafe impl Send for SendGameBoy {}

pub struct RetroKitGb {
    gb: Option<SendGameBoy>,
    rom_bytes: Vec<u8>,
    is_dmg: bool,
    prev_buttons: u16,
    video: Box<[u32; PIXEL_COUNT]>,
    audio: Vec<[i16; 2]>,
}

impl Default for RetroKitGb {
    fn default() -> Self {
        Self {
            gb: None,
            rom_bytes: Vec::new(),
            is_dmg: true,
            prev_buttons: 0,
            video: vec![0u32; PIXEL_COUNT].into_boxed_slice().try_into().unwrap(),
            audio: Vec::with_capacity(1024),
        }
    }
}

impl RetroKitGb {
    fn build_gameboy(&self, bytes: Vec<u8>) -> Option<SendGameBoy> {
        let config = GameBoyConfig {
            is_dmg: self.is_dmg,
        };
        GameBoy::from_bytes(bytes, config).ok().map(SendGameBoy)
    }

    fn sync_input(&mut self, buttons: u16) {
        let Some(gb) = self.gb.as_mut() else {
            return;
        };
        let changed = buttons ^ self.prev_buttons;
        if changed == 0 {
            return;
        }
        for &id in BUTTON_IDS {
            let mask = 1u16 << id;
            if changed & mask != 0 {
                let button = joypad_button(id);
                if buttons & mask != 0 {
                    gb.0.press_joypad(button);
                } else {
                    gb.0.release_joypad(button);
                }
            }
        }
        self.prev_buttons = buttons;
    }
}

fn f32_to_i16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16
}

impl Core for RetroKitGb {
    const ACHIEVEMENT_SUPPORT: bool = true;
    const METADATA: Metadata = Metadata {
        name: c"RetroKit GB (Mizu)",
        version: c"0.1.0",
        extensions: c"gb|gbc",
        need_fullpath: false,
        block_extract: false,
        no_game: false,
    };

    const OPTIONS: &'static [OptionDefinition] = &[OptionDefinition {
        key: c"retrokit_gb_mode",
        label: c"System mode",
        description: Some(c"Run in DMG (original Game Boy) or CGB (Game Boy Color) mode."),
        category: None,
        values: &[
            OptionValue {
                value: c"dmg",
                label: Some(c"Game Boy (DMG)"),
            },
            OptionValue {
                value: c"cgb",
                label: Some(c"Game Boy Color (CGB)"),
            },
        ],
        default: c"dmg",
    }];

    const INPUT_BINDINGS: &'static [InputBinding] = &[
        InputBinding {
            port: 0,
            device: RETRO_DEVICE_JOYPAD,
            index: 0,
            id: RETRO_DEVICE_ID_JOYPAD_A,
            label: c"A",
        },
        InputBinding {
            port: 0,
            device: RETRO_DEVICE_JOYPAD,
            index: 0,
            id: RETRO_DEVICE_ID_JOYPAD_B,
            label: c"B",
        },
        InputBinding {
            port: 0,
            device: RETRO_DEVICE_JOYPAD,
            index: 0,
            id: RETRO_DEVICE_ID_JOYPAD_SELECT,
            label: c"Select",
        },
        InputBinding {
            port: 0,
            device: RETRO_DEVICE_JOYPAD,
            index: 0,
            id: RETRO_DEVICE_ID_JOYPAD_START,
            label: c"Start",
        },
        InputBinding {
            port: 0,
            device: RETRO_DEVICE_JOYPAD,
            index: 0,
            id: RETRO_DEVICE_ID_JOYPAD_UP,
            label: c"D-Pad Up",
        },
        InputBinding {
            port: 0,
            device: RETRO_DEVICE_JOYPAD,
            index: 0,
            id: RETRO_DEVICE_ID_JOYPAD_DOWN,
            label: c"D-Pad Down",
        },
        InputBinding {
            port: 0,
            device: RETRO_DEVICE_JOYPAD,
            index: 0,
            id: RETRO_DEVICE_ID_JOYPAD_LEFT,
            label: c"D-Pad Left",
        },
        InputBinding {
            port: 0,
            device: RETRO_DEVICE_JOYPAD,
            index: 0,
            id: RETRO_DEVICE_ID_JOYPAD_RIGHT,
            label: c"D-Pad Right",
        },
    ];

    fn av_info() -> AvInfo {
        AvInfo {
            geometry: Geometry {
                base_width: WIDTH,
                base_height: HEIGHT,
                max_width: WIDTH,
                max_height: HEIGHT,
                aspect_ratio: WIDTH as f32 / HEIGHT as f32,
            },
            timing: Timing {
                fps: GB_FPS,
                sample_rate: SAMPLE_RATE,
            },
        }
    }

    fn option_changed(&mut self, key: &CStr, value: &CStr) {
        if key == c"retrokit_gb_mode" {
            self.is_dmg = value != c"cgb";
        }
    }

    fn load(&mut self, content: Option<Content<'_>>) -> bool {
        self.unload();
        let Some(content) = content else {
            return false;
        };

        let bytes = content.bytes.to_vec();
        let Some(gb) = self.build_gameboy(bytes.clone()) else {
            return false;
        };

        self.gb = Some(gb);
        self.rom_bytes = bytes;
        self.prev_buttons = 0;
        true
    }

    fn load_with_frontend(
        &mut self,
        content: Option<Content<'_>>,
        frontend: &mut Frontend<'_>,
    ) -> bool {
        let variable =
            u64::from(retrokit_libretro::raw::RETRO_SERIALIZATION_QUIRK_CORE_VARIABLE_SIZE);
        let _ = frontend.serialization_quirks(variable);
        self.load(content)
    }

    fn unload(&mut self) {
        self.gb = None;
        self.rom_bytes.clear();
        self.prev_buttons = 0;
    }

    fn reset(&mut self) {
        if !self.rom_bytes.is_empty()
            && let Some(gb) = self.build_gameboy(self.rom_bytes.clone())
        {
            self.gb = Some(gb);
            self.prev_buttons = 0;
        }
    }

    fn run(&mut self, pads: [Pad; 2]) -> Frame<'_> {
        self.sync_input(pads[0].buttons);

        self.audio.clear();
        if let Some(gb) = self.gb.as_mut() {
            gb.0.clock_for_frame();

            // Convert RGB888 -> XRGB8888 (0x00RRGGBB).
            let rgb = gb.0.screen_buffer();
            for (dst, src) in self.video.iter_mut().zip(rgb.chunks_exact(3)) {
                *dst = (u32::from(src[0]) << 16) | (u32::from(src[1]) << 8) | u32::from(src[2]);
            }

            // Convert Mizu's interleaved [R, L] f32 samples -> libretro [L, R] i16.
            let buffers = gb.0.audio_buffers();
            for pair in buffers.all().chunks_exact(2) {
                let right = f32_to_i16(pair[0]);
                let left = f32_to_i16(pair[1]);
                self.audio.push([left, right]);
            }
        }

        Frame {
            width: WIDTH,
            height: HEIGHT,
            video: self.video.as_slice(),
            stereo: &self.audio,
        }
    }

    fn state_size(&self) -> usize {
        MAX_STATE_SIZE
    }

    fn save_state(&self, output: &mut [u8]) -> bool {
        let Some(gb) = self.gb.as_ref() else {
            return false;
        };
        if output.len() < 4 {
            return false;
        }
        let mut buf = Vec::new();
        if gb.0.save_state(&mut buf).is_err() {
            return false;
        }
        let total = 4 + buf.len();
        if total > output.len() {
            return false;
        }
        let len = buf.len() as u32;
        output[..4].copy_from_slice(&len.to_le_bytes());
        output[4..total].copy_from_slice(&buf);
        true
    }

    fn load_state(&mut self, input: &[u8]) -> bool {
        let Some(gb) = self.gb.as_mut() else {
            return false;
        };
        if input.len() < 4 {
            return false;
        }
        let len = u32::from_le_bytes(input[..4].try_into().unwrap()) as usize;
        if 4 + len > input.len() {
            return false;
        }
        let mut cursor = Cursor::new(&input[4..4 + len]);
        gb.0.load_state(&mut cursor).is_ok()
    }

    fn memory(&mut self, kind: Memory) -> Option<MemoryRegion> {
        let gb = self.gb.as_mut()?;
        match kind {
            Memory::System => {
                let wram = gb.0.wram_mut();
                let len = if self.is_dmg { 0x2000 } else { wram.len() };
                // SAFETY: `wram` lives inside `self.gb` at a fixed address until unload/reset.
                // Libretro guarantees serialized single-threaded access.
                let ptr = NonNull::new(wram.as_mut_ptr())?;
                Some(unsafe { MemoryRegion::from_raw_parts(ptr, len) })
            }
            Memory::Save => {
                let sram = gb.0.sram_mut();
                if sram.is_empty() {
                    return None;
                }
                let ptr = NonNull::new(sram.as_mut_ptr())?;
                Some(unsafe { MemoryRegion::from_raw_parts(ptr, sram.len()) })
            }
            Memory::Rtc | Memory::Video => None,
        }
    }

    fn memory_map(&mut self) -> Vec<MemoryMapping> {
        let mut maps = Vec::new();
        if let Some(sys) = self.memory(Memory::System)
            && let Some(m) = MemoryMapping::linear(sys, 0xC000)
        {
            maps.push(m);
        }
        if let Some(save) = self.memory(Memory::Save) {
            // Game Boy exposes cartridge SRAM through an 8 KiB window at 0xA000..=0xBFFF.
            let mapped_len = save.len().min(0x2000);
            if mapped_len > 0 {
                maps.push(MemoryMapping {
                    region: save,
                    flags: 0,
                    offset: 0,
                    start: 0xA000,
                    select: 0,
                    disconnect: 0,
                    len: mapped_len,
                    address_space: None,
                });
            }
        }
        if let Some(gb) = self.gb.as_mut() {
            let hram = gb.0.hram_mut();
            if let Some(ptr) = NonNull::new(hram.as_mut_ptr()) {
                // SAFETY: `hram` lives inside `self.gb` at a fixed address until unload/reset.
                let region = unsafe { MemoryRegion::from_raw_parts(ptr, hram.len()) };
                maps.push(MemoryMapping {
                    region,
                    flags: 0,
                    offset: 0,
                    start: 0xFF80,
                    select: 0,
                    disconnect: 0,
                    len: hram.len(),
                    address_space: None,
                });
            }
        }
        maps
    }
}

retrokit_libretro::export_core!(super::RetroKitGb);

/// Minimal libretro frontend shim compiled into the WASM demo so the browser page
/// exercises the *real* exported `retro_*` ABI from `retrokit-libretro::export_core!`
/// rather than bypassing it.
#[cfg(target_arch = "wasm32")]
mod wasm_host {
    use retrokit_libretro::{
        abi::{
            Audio, AudioBatch, AvInfo, DEVICE_ID_JOYPAD_MASK, DEVICE_JOYPAD, Environment,
            GET_CAN_DUPE, GET_INPUT_BITMASKS, GameInfo, Geometry, InputPoll, InputState,
            MEMORY_SAVE_RAM, MEMORY_SYSTEM_RAM, MemoryMap, PIXEL_XRGB8888, SET_INPUT_DESCRIPTORS,
            SET_MEMORY_MAPS, SET_PIXEL_FORMAT, SET_SUPPORT_ACHIEVEMENTS, SystemInfo, Timing, Video,
        },
        raw::{
            RETRO_ENVIRONMENT_GET_CORE_OPTIONS_VERSION, RETRO_ENVIRONMENT_GET_VARIABLE,
            RETRO_ENVIRONMENT_GET_VARIABLE_UPDATE, RETRO_ENVIRONMENT_SET_CORE_OPTIONS_V2,
            RETRO_ENVIRONMENT_SET_SERIALIZATION_QUIRKS, retro_variable,
        },
    };
    use std::{
        cell::RefCell,
        ffi::{CStr, c_void},
        ptr,
    };

    unsafe extern "C" {
        fn retro_api_version() -> u32;
        fn retro_get_system_info(info: *mut SystemInfo);
        fn retro_get_system_av_info(info: *mut AvInfo);
        fn retro_set_environment(cb: Environment);
        fn retro_set_video_refresh(cb: Video);
        fn retro_set_audio_sample(cb: Audio);
        fn retro_set_audio_sample_batch(cb: AudioBatch);
        fn retro_set_input_poll(cb: InputPoll);
        fn retro_set_input_state(cb: InputState);
        fn retro_init();
        fn retro_load_game(game: *const GameInfo) -> bool;
        fn retro_unload_game();
        fn retro_deinit();
        fn retro_reset();
        fn retro_run();
        fn retro_serialize_size() -> usize;
        fn retro_serialize(data: *mut c_void, size: usize) -> bool;
        fn retro_unserialize(data: *const c_void, size: usize) -> bool;
        fn retro_get_memory_size(id: u32) -> usize;
    }

    struct HostState {
        initialized: bool,
        loaded: bool,
        is_dmg: bool,
        option_dirty: bool,
        buttons: u16,
        width: u32,
        height: u32,
        video: Vec<u32>,
        audio: Vec<i16>,
        state_buf: Vec<u8>,
        // Recorded telemetry from retro_* / environment callbacks
        pixel_format: i32,
        memory_maps: u32,
        achievements_flag: bool,
        input_descriptors: bool,
        serialization_quirks: u64,
        options_v2: bool,
        env_calls: u32,
        polls: u32,
        frames: u32,
        info_json: String,
    }

    impl Default for HostState {
        fn default() -> Self {
            Self {
                initialized: false,
                loaded: false,
                is_dmg: true,
                option_dirty: false,
                buttons: 0,
                width: 160,
                height: 144,
                video: vec![0; 160 * 144],
                audio: Vec::with_capacity(2048),
                state_buf: Vec::new(),
                pixel_format: -1,
                memory_maps: 0,
                achievements_flag: false,
                input_descriptors: false,
                serialization_quirks: 0,
                options_v2: false,
                env_calls: 0,
                polls: 0,
                frames: 0,
                info_json: String::new(),
            }
        }
    }

    thread_local! {
        static HOST: RefCell<HostState> = RefCell::new(HostState::default());
    }

    unsafe extern "C" fn host_environment(cmd: u32, data: *mut c_void) -> bool {
        HOST.with(|h| {
            let mut st = h.borrow_mut();
            st.env_calls += 1;
            match cmd {
                GET_CAN_DUPE => {
                    if !data.is_null() {
                        unsafe { *data.cast::<bool>() = true };
                    }
                    true
                }
                GET_INPUT_BITMASKS => true,
                SET_PIXEL_FORMAT => {
                    if data.is_null() {
                        return false;
                    }
                    let fmt = unsafe { *data.cast::<i32>() };
                    if fmt == PIXEL_XRGB8888 {
                        st.pixel_format = fmt;
                        true
                    } else {
                        false
                    }
                }
                SET_INPUT_DESCRIPTORS => {
                    st.input_descriptors = !data.is_null();
                    true
                }
                SET_MEMORY_MAPS => {
                    if data.is_null() {
                        return false;
                    }
                    let map = unsafe { &*data.cast::<MemoryMap>() };
                    st.memory_maps = map.num_descriptors;
                    true
                }
                SET_SUPPORT_ACHIEVEMENTS => {
                    if !data.is_null() {
                        st.achievements_flag = unsafe { *data.cast::<bool>() };
                    }
                    true
                }
                RETRO_ENVIRONMENT_SET_SERIALIZATION_QUIRKS => {
                    if !data.is_null() {
                        st.serialization_quirks = unsafe { *data.cast::<u64>() };
                    }
                    true
                }
                RETRO_ENVIRONMENT_GET_CORE_OPTIONS_VERSION => {
                    if !data.is_null() {
                        unsafe { *data.cast::<u32>() = 2 };
                    }
                    true
                }
                RETRO_ENVIRONMENT_SET_CORE_OPTIONS_V2 => {
                    st.options_v2 = !data.is_null();
                    true
                }
                RETRO_ENVIRONMENT_GET_VARIABLE_UPDATE => {
                    if !data.is_null() {
                        unsafe { *data.cast::<bool>() = st.option_dirty };
                    }
                    st.option_dirty = false;
                    true
                }
                RETRO_ENVIRONMENT_GET_VARIABLE => {
                    if data.is_null() {
                        return false;
                    }
                    let var = unsafe { &mut *data.cast::<retro_variable>() };
                    if var.key.is_null() {
                        return false;
                    }
                    let key = unsafe { CStr::from_ptr(var.key) };
                    if key == c"retrokit_gb_mode" {
                        var.value = if st.is_dmg {
                            c"dmg".as_ptr()
                        } else {
                            c"cgb".as_ptr()
                        };
                        true
                    } else {
                        var.value = ptr::null();
                        false
                    }
                }
                _ => false,
            }
        })
    }

    unsafe extern "C" fn host_video_refresh(
        data: *const c_void,
        width: u32,
        height: u32,
        pitch: usize,
    ) {
        if data.is_null() || width == 0 || height == 0 {
            return;
        }
        HOST.with(|h| {
            let mut st = h.borrow_mut();
            st.width = width;
            st.height = height;
            let needed = (width * height) as usize;
            if st.video.len() != needed {
                st.video.resize(needed, 0);
            }
            let src_bytes = data.cast::<u8>();
            let row_bytes = (width as usize) * 4;
            for y in 0..height as usize {
                let src_row = unsafe { src_bytes.add(y * pitch) };
                let dst_row = &mut st.video[y * width as usize..(y + 1) * width as usize];
                unsafe {
                    ptr::copy_nonoverlapping(src_row, dst_row.as_mut_ptr().cast::<u8>(), row_bytes);
                }
            }
            st.frames += 1;
        });
    }

    unsafe extern "C" fn host_audio_sample(left: i16, right: i16) {
        HOST.with(|h| {
            let mut st = h.borrow_mut();
            st.audio.push(left);
            st.audio.push(right);
        });
    }

    unsafe extern "C" fn host_audio_sample_batch(data: *const i16, frames: usize) -> usize {
        if data.is_null() || frames == 0 {
            return 0;
        }
        let samples = unsafe { std::slice::from_raw_parts(data, frames * 2) };
        HOST.with(|h| {
            let mut st = h.borrow_mut();
            st.audio.clear();
            st.audio.extend_from_slice(samples);
        });
        frames
    }

    unsafe extern "C" fn host_input_poll() {
        HOST.with(|h| {
            h.borrow_mut().polls += 1;
        });
    }

    unsafe extern "C" fn host_input_state(port: u32, device: u32, _index: u32, id: u32) -> i16 {
        if port != 0 || device != DEVICE_JOYPAD {
            return 0;
        }
        HOST.with(|h| {
            let buttons = h.borrow().buttons;
            if id == DEVICE_ID_JOYPAD_MASK {
                buttons as i16
            } else if id < 16 && (buttons & (1u16 << id)) != 0 {
                1
            } else {
                0
            }
        })
    }

    fn cstr_to_str(ptr: *const std::ffi::c_char) -> &'static str {
        if ptr.is_null() {
            ""
        } else {
            unsafe { CStr::from_ptr(ptr) }.to_str().unwrap_or("")
        }
    }

    fn ensure_init() {
        let already = HOST.with(|h| h.borrow().initialized);
        if already {
            return;
        }
        unsafe {
            retro_set_environment(host_environment);
            retro_set_video_refresh(host_video_refresh);
            retro_set_audio_sample(host_audio_sample);
            retro_set_audio_sample_batch(host_audio_sample_batch);
            retro_set_input_poll(host_input_poll);
            retro_set_input_state(host_input_state);
            retro_init();
        }
        HOST.with(|h| h.borrow_mut().initialized = true);
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn host_alloc(len: usize) -> *mut u8 {
        let mut buf = Vec::<u8>::with_capacity(len);
        let ptr = buf.as_mut_ptr();
        std::mem::forget(buf);
        ptr
    }

    /// # Safety
    /// `ptr` must have been returned by `host_alloc(len)`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn host_free(ptr: *mut u8, len: usize) {
        if !ptr.is_null() {
            unsafe { drop(Vec::from_raw_parts(ptr, 0, len)) };
        }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn host_set_dmg(is_dmg: u32) {
        HOST.with(|h| {
            let mut st = h.borrow_mut();
            let next = is_dmg != 0;
            if st.is_dmg != next {
                st.is_dmg = next;
                st.option_dirty = true;
            }
        });
    }

    /// # Safety
    /// `ptr` must point to `len` readable bytes of a GB/GBC ROM.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn host_load(ptr: *const u8, len: usize) -> u32 {
        ensure_init();
        let was_loaded = HOST.with(|h| h.borrow().loaded);
        if was_loaded {
            unsafe { retro_unload_game() };
        }
        let game = GameInfo {
            path: ptr::null(),
            data: ptr.cast(),
            size: len,
            meta: ptr::null(),
        };
        let ok = unsafe { retro_load_game(&game) };
        HOST.with(|h| h.borrow_mut().loaded = ok);
        u32::from(ok)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn host_reset() {
        unsafe { retro_reset() };
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn host_run(buttons: u32) {
        HOST.with(|h| {
            let mut st = h.borrow_mut();
            st.buttons = buttons as u16;
            st.audio.clear();
        });
        unsafe { retro_run() };
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn host_unload() {
        HOST.with(|h| {
            let mut st = h.borrow_mut();
            if st.loaded {
                st.loaded = false;
                drop(st);
                unsafe { retro_unload_game() };
            }
        });
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn host_deinit() {
        host_unload();
        HOST.with(|h| {
            let mut st = h.borrow_mut();
            if st.initialized {
                st.initialized = false;
                drop(st);
                unsafe { retro_deinit() };
            }
        });
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn host_width() -> u32 {
        HOST.with(|h| h.borrow().width)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn host_height() -> u32 {
        HOST.with(|h| h.borrow().height)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn host_video_ptr() -> *const u32 {
        HOST.with(|h| h.borrow().video.as_ptr())
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn host_audio_ptr() -> *const i16 {
        HOST.with(|h| h.borrow().audio.as_ptr())
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn host_audio_frames() -> usize {
        HOST.with(|h| h.borrow().audio.len() / 2)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn host_save_state() -> usize {
        let size = unsafe { retro_serialize_size() };
        if size == 0 {
            return 0;
        }
        HOST.with(|h| {
            let mut st = h.borrow_mut();
            st.state_buf.resize(size, 0);
            if unsafe { retro_serialize(st.state_buf.as_mut_ptr().cast(), size) } {
                size
            } else {
                0
            }
        })
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn host_state_ptr() -> *const u8 {
        HOST.with(|h| h.borrow().state_buf.as_ptr())
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn host_load_state() -> u32 {
        HOST.with(|h| {
            let st = h.borrow();
            if st.state_buf.is_empty() {
                return 0;
            }
            u32::from(unsafe { retro_unserialize(st.state_buf.as_ptr().cast(), st.state_buf.len()) })
        })
    }

    /// # Safety
    /// `ptr` must point to `len` readable bytes of a serialized save state.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn host_load_state_from(ptr: *const u8, len: usize) -> u32 {
        if ptr.is_null() || len == 0 {
            return 0;
        }
        u32::from(unsafe { retro_unserialize(ptr.cast(), len) })
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn host_info_len() -> usize {
        ensure_init();
        let api = unsafe { retro_api_version() };
        let mut sys = SystemInfo {
            library_name: ptr::null(),
            library_version: ptr::null(),
            valid_extensions: ptr::null(),
            need_fullpath: false,
            block_extract: false,
        };
        unsafe { retro_get_system_info(&mut sys) };
        let mut av = AvInfo {
            geometry: Geometry {
                base_width: 0,
                base_height: 0,
                max_width: 0,
                max_height: 0,
                aspect_ratio: 0.0,
            },
            timing: Timing {
                fps: 0.0,
                sample_rate: 0.0,
            },
        };
        unsafe { retro_get_system_av_info(&mut av) };
        let wram_size = unsafe { retro_get_memory_size(MEMORY_SYSTEM_RAM) };
        let sram_size = unsafe { retro_get_memory_size(MEMORY_SAVE_RAM) };
        HOST.with(|h| {
            let mut st = h.borrow_mut();
            st.info_json = format!(
                "{{\"api_version\":{api},\"name\":\"{}\",\"version\":\"{}\",\"extensions\":\"{}\",\"width\":{},\"height\":{},\"fps\":{:.2},\"sample_rate\":{},\"pixel_format\":{},\"options_v2\":{},\"input_descriptors\":{},\"memory_maps\":{},\"wram_bytes\":{},\"sram_bytes\":{},\"achievements\":{},\"env_calls\":{},\"polls\":{},\"frames\":{}}}",
                cstr_to_str(sys.library_name),
                cstr_to_str(sys.library_version),
                cstr_to_str(sys.valid_extensions),
                av.geometry.base_width,
                av.geometry.base_height,
                av.timing.fps,
                av.timing.sample_rate as u32,
                st.pixel_format,
                st.options_v2,
                st.input_descriptors,
                st.memory_maps,
                wram_size,
                sram_size,
                st.achievements_flag,
                st.env_calls,
                st.polls,
                st.frames,
            );
            st.info_json.len()
        })
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn host_info_ptr() -> *const u8 {
        HOST.with(|h| h.borrow().info_json.as_ptr())
    }
}
