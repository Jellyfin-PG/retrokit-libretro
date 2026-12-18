use retrokit_libretro::{
    Content, ControllerPort, ControllerType, Core, Frame, Frontend, InputBinding, Memory,
    MemoryMapping, Metadata, OptionCategory, OptionDefinition, OptionValue, Output, Pad,
    RumbleEffect,
    abi::{AvInfo, Geometry, Timing},
    disk::{DiskControl, DiskExtensions},
};
use retrokit_libretro::{MemoryRegion, StableRam};
use retrokit_libretro::{Subsystem, SubsystemMemory, SubsystemRom};
use std::ffi::CStr;
#[derive(Default)]
pub struct TestCore {
    counter: u32,
    vram: [u32; 4],
    ram: StableRam<16>,
    save: StableRam<8>,
    audio: [[i16; 2]; 2],
    fast: bool,
    cheat: bool,
    ejected: bool,
    disc: u32,
    initial_disc: bool,
    hardware: bool,
}
impl Core for TestCore {
    const METADATA: Metadata = Metadata {
        name: c"RetroKit Rust ABI Test",
        version: c"0.1",
        extensions: c"rkabi",
        need_fullpath: false,
        block_extract: false,
        no_game: true,
    };
    const OPTION_CATEGORIES: &'static [OptionCategory] = &[OptionCategory {
        key: c"system",
        label: c"System",
        description: None,
    }];
    const OPTIONS: &'static [OptionDefinition] = &[OptionDefinition {
        key: c"rkabi_speed",
        label: c"Test speed",
        description: None,
        category: Some(c"system"),
        values: &[
            OptionValue {
                value: c"normal",
                label: None,
            },
            OptionValue {
                value: c"fast",
                label: None,
            },
        ],
        default: c"normal",
    }];
    const INPUT_BINDINGS: &'static [InputBinding] = &[InputBinding {
        port: 0,
        device: 1,
        index: 0,
        id: 0,
        label: c"Fixture button",
    }];
    const CONTROLLER_PORTS: &'static [ControllerPort] = &[ControllerPort {
        types: &[ControllerType {
            id: 1,
            label: c"Fixture pad",
        }],
    }];
    const SUBSYSTEMS: &'static [Subsystem] = &[Subsystem {
        label: c"Fixture subsystem",
        identifier: c"fixture",
        id: 23,
        roms: &[
            SubsystemRom {
                label: c"Main",
                extensions: c"rkabi",
                need_fullpath: false,
                block_extract: false,
                required: true,
                memory: &[SubsystemMemory {
                    extension: c"srm",
                    id: 0x100,
                }],
            },
            SubsystemRom {
                label: c"Expansion",
                extensions: c"rkabi",
                need_fullpath: true,
                block_extract: true,
                required: false,
                memory: &[],
            },
        ],
    }];
    fn option_changed(&mut self, key: &CStr, value: &CStr) {
        if key == c"rkabi_speed" {
            self.fast = value == c"fast";
        }
    }
    fn cheat_set(&mut self, index: u32, enabled: bool, code: &CStr) {
        self.cheat = index == 2 && enabled && code == c"fixture";
    }
    fn cheat_reset(&mut self) {
        self.cheat = false;
    }
    fn disk(&mut self) -> Option<&mut dyn DiskControl> {
        Some(self)
    }
    fn load_special(
        &mut self,
        kind: u32,
        content: &[Option<Content<'_>>],
        _frontend: &mut Frontend<'_>,
    ) -> bool {
        if kind != 23 || content.len() != 2 || content[1].is_some() {
            return false;
        }
        self.load(content[0].as_ref().map(|c| Content {
            path: c.path,
            bytes: c.bytes,
        }))
    }
    fn av_info() -> AvInfo {
        AvInfo {
            geometry: Geometry {
                base_width: 2,
                base_height: 2,
                max_width: 2,
                max_height: 2,
                aspect_ratio: 1.0,
            },
            timing: Timing {
                fps: 60.0,
                sample_rate: 48000.0,
            },
        }
    }
    fn load(&mut self, content: Option<Content<'_>>) -> bool {
        if let Some(c) = content
            && c.bytes != b"RKABI"
        {
            return false;
        }
        self.disc = u32::from(self.initial_disc);
        self.initial_disc = false;
        self.ejected = false;
        self.reset();
        true
    }
    fn load_with_frontend(
        &mut self,
        content: Option<Content<'_>>,
        frontend: &mut Frontend<'_>,
    ) -> bool {
        self.hardware = false;
        if content
            .as_ref()
            .is_some_and(|content| content.bytes == b"RKHWC")
        {
            let variable =
                u64::from(retrokit_libretro::raw::RETRO_SERIALIZATION_QUIRK_CORE_VARIABLE_SIZE);
            if !frontend
                .serialization_quirks(variable)
                .is_some_and(|quirks| quirks & variable != 0)
            {
                return false;
            }
            let hardware = retrokit_libretro::abi::HardwareRenderCallback {
                context_type: 3,
                context_reset: Some(fixture_context_reset),
                get_current_framebuffer: None,
                get_proc_address: None,
                depth: true,
                stencil: false,
                bottom_left_origin: true,
                version_major: 3,
                version_minor: 3,
                cache_context: false,
                context_destroy: None,
                debug_context: true,
            };
            let Some(hardware) = (unsafe { frontend.hardware_context(hardware) }) else {
                return false;
            };
            if !hardware
                .get_current_framebuffer
                .is_some_and(|f| unsafe { f() } == 123)
            {
                return false;
            }
            self.hardware = true;
            self.reset();
            return true;
        }
        self.load(content)
    }
    fn reset(&mut self) {
        self.counter = 0;
        self.ram.clear();
    }
    fn run(&mut self, pads: [Pad; 2]) -> Frame<'_> {
        self.counter = self.counter.wrapping_add(1);
        self.save.write(4, &self.counter.to_le_bytes());
        self.save.write(1, &[self.fast.into()]);
        self.ram.write(0, &self.counter.to_le_bytes());
        self.ram.write(4, &pads[0].buttons.to_le_bytes());
        self.ram.write(6, &pads[0].axes[0][0].to_le_bytes());
        self.ram.write(8, &[self.fast.into(), self.cheat.into()]);
        self.vram = [
            0x0020_0000 | u32::from(self.ram.read(4)),
            0x0000_ff00,
            0x0000_00ff,
            0x00ff_ffff,
        ];
        self.audio = [[-123, 456], [789, -987]];
        Frame {
            width: 2,
            height: 2,
            video: &self.vram,
            stereo: &self.audio,
        }
    }
    fn run_with_frontend(&mut self, pads: [Pad; 2], frontend: &mut Frontend<'_>) -> Output<'_> {
        if self.hardware {
            self.counter += 1;
            let video = if self.counter == 1 {
                retrokit_libretro::VideoFrame::Hardware {
                    width: 2,
                    height: 2,
                }
            } else {
                retrokit_libretro::VideoFrame::Duplicate {
                    width: 2,
                    height: 2,
                }
            };
            return Output { video, stereo: &[] };
        }
        if pads[0].buttons & 1 != 0 {
            frontend.rumble(0, RumbleEffect::Strong, 1234);
        }
        let f = self.run(pads);
        Output {
            video: retrokit_libretro::VideoFrame::Xrgb8888 {
                pixels: f.video,
                width: f.width,
                height: f.height,
            },
            stereo: f.stereo,
        }
    }
    fn state_size(&self) -> usize {
        8
    }
    fn save_state(&self, output: &mut [u8]) -> bool {
        output[..4].copy_from_slice(b"RKST");
        output[4..].copy_from_slice(&self.counter.to_le_bytes());
        true
    }
    fn load_state(&mut self, input: &[u8]) -> bool {
        if !(input.len() == 8 || (self.hardware && input.len() == 12)) || &input[..4] != b"RKST" {
            return false;
        }
        self.counter = u32::from_le_bytes(input[4..8].try_into().unwrap());
        self.ram.write(0, &self.counter.to_le_bytes());
        true
    }
    fn memory(&mut self, kind: Memory) -> Option<MemoryRegion> {
        Some(match kind {
            Memory::Save => self.save.region(),
            Memory::System => self.ram.region(),
            Memory::Rtc | Memory::Video => return None,
        })
    }
    fn memory_id(&mut self, id: u32) -> Option<MemoryRegion> {
        match id {
            0x100 | 0 => self.memory(Memory::Save),
            2 => self.memory(Memory::System),
            _ => None,
        }
    }
    fn memory_map(&mut self) -> Vec<MemoryMapping> {
        vec![
            MemoryMapping::linear(self.ram.region(), 0x1000).unwrap(),
            MemoryMapping::linear(self.save.region(), 0x2000).unwrap(),
        ]
    }
}
unsafe extern "C" fn fixture_context_reset() {}

impl DiskControl for TestCore {
    fn set_eject_state(&mut self, ejected: bool) -> bool {
        self.ejected = ejected;
        true
    }
    fn eject_state(&self) -> bool {
        self.ejected
    }
    fn image_index(&self) -> u32 {
        self.disc
    }
    fn set_image_index(&mut self, index: u32) -> bool {
        self.disc = index;
        true
    }
    fn num_images(&self) -> u32 {
        2
    }
    fn set_initial_image(&mut self, index: u32, path: &CStr) -> bool {
        self.initial_disc = index == 1 && path == c"second.rkabi";
        self.initial_disc
    }
    fn image_path(&self, index: u32) -> Option<&CStr> {
        [c"first.rkabi", c"second.rkabi"]
            .get(index as usize)
            .copied()
    }
    fn image_label(&self, index: u32) -> Option<&CStr> {
        [c"First", c"Second"].get(index as usize).copied()
    }
    fn extensions(&self) -> DiskExtensions {
        DiskExtensions {
            initial_image: true,
            image_path: true,
            image_label: true,
        }
    }
}
retrokit_libretro::export_core!(super::TestCore);

#[cfg(test)]
mod native_tests {
    use super::*;

    #[test]
    fn core_runs_as_rust_without_the_libretro_frontend() {
        let mut core = TestCore::default();
        let rom = Content {
            path: None,
            bytes: b"RKABI",
        };
        assert!(core.load(Some(rom)));
        core.option_changed(c"rkabi_speed", c"fast");
        let output = core.run([Pad::default(); 2]);
        assert_eq!(output.video.len(), 4);
        assert_eq!(output.stereo, &[[-123, 456], [789, -987]]);
        let mut state = [0; 8];
        assert!(core.save_state(&mut state));
        core.run([Pad::default(); 2]);
        assert!(core.load_state(&state));
        assert_eq!(core.counter, 1);
        assert_eq!(core.save.read(1), 1);
    }
}
