//! Typed subsystem and multi-content metadata for libretro cores.
//!
//! Declare these only when the core implements the corresponding `load_special`
//! hooks. Use disk control for sequential discs rather than a subsystem.
use crate::abi::Environment;
use std::{
    ffi::{CStr, c_char},
    ptr,
};

const SET_SUBSYSTEM_INFO: u32 = 34;

/// Save memory persisted by the frontend for one ROM role.
#[derive(Clone, Copy, Debug)]
pub struct SubsystemMemory {
    /// Save file extension without a leading dot, such as `srm`.
    pub extension: &'static CStr,
    /// ID passed to the core's memory functions. Prefer IDs at or above 0x100
    /// unless this role deliberately uses a standard libretro memory region.
    pub id: u32,
}

/// One ordered content role in a subsystem load.
#[derive(Clone, Copy, Debug)]
pub struct SubsystemRom {
    pub label: &'static CStr,
    /// Pipe-separated list of allowed extensions, without leading dots.
    pub extensions: &'static CStr,
    pub need_fullpath: bool,
    pub block_extract: bool,
    /// A missing optional role has a zeroed game descriptor on the wire.
    pub required: bool,
    /// Leave empty if the frontend should not persist memory for this role.
    pub memory: &'static [SubsystemMemory],
}

/// A named multi-content configuration exposed to the frontend.
#[derive(Clone, Copy, Debug)]
pub struct Subsystem {
    pub label: &'static CStr,
    /// A unique short identifier of lowercase ASCII letters, such as `sgb`.
    pub identifier: &'static CStr,
    /// Order matters: the first role identifies the primary content.
    pub roms: &'static [SubsystemRom],
    /// Unique numeric ID the frontend passes to `retro_load_game_special`.
    pub id: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RawSubsystemMemory {
    extension: *const c_char,
    id: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RawSubsystemRom {
    desc: *const c_char,
    valid_extensions: *const c_char,
    need_fullpath: bool,
    block_extract: bool,
    required: bool,
    memory: *const RawSubsystemMemory,
    num_memory: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RawSubsystem {
    desc: *const c_char,
    ident: *const c_char,
    roms: *const RawSubsystemRom,
    num_roms: u32,
    id: u32,
}

/// Backs a frontend's shallow copies of subsystem descriptors. Inner arrays
/// have explicit counts, and the outer list ends with a zeroed descriptor.
#[derive(Default)]
pub(crate) struct SubsystemRegistration {
    systems: Vec<RawSubsystem>,
    _roms: Vec<Vec<RawSubsystemRom>>,
    _memory: Vec<Vec<RawSubsystemMemory>>,
}

// SAFETY: Pointer targets are immutable 'static C strings or immutable Vec
// allocations owned by this registration. Moving the owner does not move the
// allocations. The frontend may read them only until the registration drops;
// Rust never mutates them once published.
unsafe impl Send for SubsystemRegistration {}

pub(crate) fn register(env: Environment, systems: &[Subsystem]) -> SubsystemRegistration {
    if systems.is_empty() {
        return SubsystemRegistration::default();
    }
    let mut registration = SubsystemRegistration::default();
    for system in systems {
        let Ok(num_roms) = u32::try_from(system.roms.len()) else {
            return SubsystemRegistration::default();
        };
        let mut roms = Vec::with_capacity(system.roms.len());
        for rom in system.roms {
            let Ok(num_memory) = u32::try_from(rom.memory.len()) else {
                return SubsystemRegistration::default();
            };
            let memory: Vec<_> = rom
                .memory
                .iter()
                .map(|m| RawSubsystemMemory {
                    extension: m.extension.as_ptr(),
                    id: m.id,
                })
                .collect();
            roms.push(RawSubsystemRom {
                desc: rom.label.as_ptr(),
                valid_extensions: rom.extensions.as_ptr(),
                need_fullpath: rom.need_fullpath,
                block_extract: rom.block_extract,
                required: rom.required,
                memory: if memory.is_empty() {
                    ptr::null()
                } else {
                    memory.as_ptr()
                },
                num_memory,
            });
            registration._memory.push(memory);
        }
        registration.systems.push(RawSubsystem {
            desc: system.label.as_ptr(),
            ident: system.identifier.as_ptr(),
            roms: if roms.is_empty() {
                ptr::null()
            } else {
                roms.as_ptr()
            },
            num_roms,
            id: system.id,
        });
        registration._roms.push(roms);
    }
    registration.systems.push(RawSubsystem {
        desc: ptr::null(),
        ident: ptr::null(),
        roms: ptr::null(),
        num_roms: 0,
        id: 0,
    });
    // The frontend receives a const array. Match RetroArch's actual shallow
    // copy behavior by returning ownership of all arrays to the runtime.
    unsafe {
        env(
            SET_SUBSYSTEM_INFO,
            registration.systems.as_ptr().cast_mut().cast(),
        )
    };
    registration
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, ffi::c_void, slice};

    const ROMS: &[SubsystemRom] = &[
        SubsystemRom {
            label: c"Cartridge",
            extensions: c"gb|gbc",
            need_fullpath: true,
            block_extract: false,
            required: true,
            memory: &[
                SubsystemMemory {
                    extension: c"srm",
                    id: 0x123,
                },
                SubsystemMemory {
                    extension: c"rtc",
                    id: 0x124,
                },
            ],
        },
        SubsystemRom {
            label: c"Secondary cartridge",
            extensions: c"sfc",
            need_fullpath: false,
            block_extract: true,
            required: false,
            memory: &[],
        },
    ];

    thread_local! {
        static SNAPSHOT: Cell<Option<(u32, RawSubsystem, RawSubsystem)>> = const { Cell::new(None) };
    }

    unsafe extern "C" fn env(cmd: u32, data: *mut c_void) -> bool {
        let p = data.cast::<RawSubsystem>();
        // Copy only the top-level descriptors, like RetroArch.
        SNAPSHOT.set(Some((cmd, unsafe { *p }, unsafe { *p.add(1) })));
        true
    }

    #[test]
    fn subsystem_metadata_survives_shallow_copy() {
        let registration = register(
            env,
            &[Subsystem {
                label: c"Super Game Boy",
                identifier: c"sgb",
                roms: ROMS,
                id: 7,
            }],
        );
        let moved = Box::new(registration);
        let (cmd, system, end) = SNAPSHOT.take().unwrap();
        assert_eq!(cmd, 34);
        assert_eq!(system.id, 7);
        assert_eq!(system.num_roms, 2);
        assert_eq!(unsafe { CStr::from_ptr(system.ident) }, c"sgb");
        assert_eq!(unsafe { CStr::from_ptr(system.desc) }, c"Super Game Boy");
        assert!(end.desc.is_null() && end.ident.is_null() && end.roms.is_null());
        assert_eq!((end.num_roms, end.id), (0, 0));
        let roms = unsafe { slice::from_raw_parts(system.roms, system.num_roms as usize) };
        assert_eq!(unsafe { CStr::from_ptr(roms[0].desc) }, c"Cartridge");
        assert_eq!(
            unsafe { CStr::from_ptr(roms[0].valid_extensions) },
            c"gb|gbc"
        );
        assert!(roms[0].required && roms[0].need_fullpath && !roms[0].block_extract);
        assert!(!roms[1].required && !roms[1].need_fullpath && roms[1].block_extract);
        assert!(roms[1].memory.is_null() && roms[1].num_memory == 0);
        let memory = unsafe { slice::from_raw_parts(roms[0].memory, roms[0].num_memory as usize) };
        assert_eq!(
            memory
                .iter()
                .map(|m| (unsafe { CStr::from_ptr(m.extension) }, m.id))
                .collect::<Vec<_>>(),
            [(c"srm", 0x123), (c"rtc", 0x124)],
        );
        drop(moved);
    }

    #[test]
    fn empty_systems_do_not_make_an_environment_call() {
        let registration = register(env, &[]);
        assert!(registration.systems.is_empty());
        assert!(SNAPSHOT.take().is_none());
    }
}
