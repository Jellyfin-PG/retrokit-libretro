use crate::abi::*;
use std::{
    ffi::{CStr, c_char, c_void},
    marker::PhantomData,
    ptr,
};

/// Frontend services available during a core call. It cannot be stored or moved
/// to a worker thread. Unsupported optional calls return false or None.
pub struct Frontend<'a> {
    pub(crate) environment: Environment,
    pub(crate) rumble: RumbleInterface,
    pub(crate) logger: LogInterface,
    pub(crate) input: Option<InputState>,
    pub(crate) hardware_accepted: &'a mut bool,
    pub(crate) variable_states: &'a mut bool,
    pub(crate) phase: Phase,
    pub(crate) _scope: PhantomData<&'a mut std::rc::Rc<()>>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    Configure,
    Init,
    Load,
    Run,
}

impl Frontend<'_> {
    /// Sends an upstream environment command not yet covered by a typed wrapper.
    ///
    /// # Safety
    /// The command's ABI, feature negotiation, pointer validity, callback lifetimes
    /// and call timing must match the frontend's published libretro.h contract.
    pub unsafe fn raw(&mut self, command: u32, data: *mut c_void) -> bool {
        unsafe { (self.environment)(command, data) }
    }

    fn value<T>(&mut self, command: u32, value: &mut T) -> bool {
        unsafe { self.raw(command, ptr::from_mut(value).cast()) }
    }

    fn directory(&mut self, command: u32) -> Option<std::ffi::CString> {
        let mut value: *const c_char = ptr::null();
        if self.value(command, &mut value) && !value.is_null() {
            Some(unsafe { CStr::from_ptr(value) }.to_owned())
        } else {
            None
        }
    }

    /// Borrow the frontend's v1 filesystem for this callback. A file opened
    /// from it cannot outlive that borrow or silently fall back to native I/O.
    pub fn vfs(&self) -> Option<crate::vfs::Vfs<'_>> {
        unsafe { crate::vfs::Vfs::query(self.environment) }
    }

    pub fn system_directory(&mut self) -> Option<std::ffi::CString> {
        self.directory(GET_SYSTEM_DIRECTORY)
    }

    pub fn save_directory(&mut self) -> Option<std::ffi::CString> {
        self.directory(GET_SAVE_DIRECTORY)
    }

    /// Read a libretro device/port directly after the adapter's input poll.
    /// Unlike the two convenience Pads, this also supports frontend ports
    /// above two, and devices such as mice, keyboards, pointers and lightguns.
    pub fn input_state(&self, port: u32, device: u32, index: u32, id: u32) -> i16 {
        if self.phase != Phase::Run {
            return 0;
        }
        self.input
            .map_or(0, |get| unsafe { get(port, device, index, id) })
    }

    /// A bit per supported libretro device ID, when the frontend publishes it.
    pub fn input_device_capabilities(&mut self) -> Option<u64> {
        let mut bits = 0;
        self.value(GET_INPUT_DEVICE_CAPABILITIES, &mut bits)
            .then_some(bits)
    }

    /// Upstream RETRO_LANGUAGE_* ID.
    pub fn language(&mut self) -> Option<u32> {
        let mut id = 0;
        self.value(GET_LANGUAGE, &mut id).then_some(id)
    }

    /// Frontend preference, not a guarantee that a context request will succeed.
    pub fn preferred_hardware_context(&mut self) -> Option<u32> {
        let mut id = 0;
        self.value(GET_PREFERRED_HW_RENDER, &mut id).then_some(id)
    }

    pub fn target_refresh_rate(&mut self) -> Option<f32> {
        let mut hz: f32 = 0.0;
        (self.value(GET_TARGET_REFRESH_RATE, &mut hz) && hz.is_finite() && hz > 0.0).then_some(hz)
    }

    pub fn is_fast_forwarding(&mut self) -> Option<bool> {
        let mut active = false;
        self.value(GET_FASTFORWARDING, &mut active)
            .then_some(active)
    }

    /// Effective A/V delivery flags as negotiated by libretro, if supported.
    pub fn audio_video_enable(&mut self) -> Option<AudioVideoEnable> {
        let mut out: i32 = 0;
        self.value(GET_AUDIO_VIDEO_ENABLE, &mut out)
            .then_some(AudioVideoEnable(out as u32))
    }

    /// Suggest a visibility change for an already registered core option.
    pub fn show_option(&mut self, key: &CStr, visible: bool) -> bool {
        self.value(
            SET_CORE_OPTIONS_DISPLAY,
            &mut CoreOptionDisplay {
                key: key.as_ptr(),
                visible,
            },
        )
    }

    /// Negotiate the state flags once during init or load, not both. Returns the
    /// resulting flags from the host, which may include frontend capabilities.
    pub fn serialization_quirks(&mut self, mut quirks: u64) -> Option<u64> {
        if !matches!(self.phase, Phase::Init | Phase::Load)
            || !self.value(SET_SERIALIZATION_QUIRKS, &mut quirks)
        {
            return None;
        }
        *self.variable_states =
            quirks & u64::from(crate::raw::RETRO_SERIALIZATION_QUIRK_CORE_VARIABLE_SIZE) != 0;
        Some(quirks)
    }

    pub fn can_duplicate_video(&mut self) -> bool {
        let mut can_dupe = false;
        self.value(GET_CAN_DUPE, &mut can_dupe) && can_dupe
    }

    pub fn geometry(&mut self, mut geometry: Geometry) -> bool {
        self.phase == Phase::Run && self.value(SET_GEOMETRY, &mut geometry)
    }

    pub fn system_av(&mut self, mut info: AvInfo) -> bool {
        self.phase == Phase::Run && self.value(SET_SYSTEM_AV_INFO, &mut info)
    }

    pub fn message(&mut self, message: &CStr, frames: u32) -> bool {
        self.value(
            SET_MESSAGE,
            &mut Message {
                msg: message.as_ptr(),
                frames,
            },
        )
    }

    pub fn log(&self, level: LogLevel, message: &CStr) {
        if let Some(log) = self.logger.log {
            unsafe { log(level as i32, c"%s".as_ptr(), message.as_ptr()) };
        }
    }

    pub fn rumble(&self, port: u32, effect: RumbleEffect, strength: u16) -> bool {
        self.rumble
            .set_rumble_state
            .is_some_and(|set| unsafe { set(port, effect as i32, strength) })
    }

    /// Request a native hardware-rendering context during load. Only advertise
    /// hardware frames after the frontend accepts the context.
    ///
    /// # Safety
    /// All callbacks must follow the frontend's context lifecycle and thread
    /// contract, must never unwind, and must remain usable through context destroy.
    /// No callback may reenter the adapter while it is servicing the frontend.
    /// This function is not a graphics renderer and does not create a browser hook.
    pub unsafe fn hardware_context(
        &mut self,
        mut context: HardwareRenderCallback,
    ) -> Option<HardwareRenderCallback> {
        if self.phase != Phase::Load || !self.value(SET_HW_RENDER, &mut context) {
            return None;
        }
        *self.hardware_accepted = true;
        Some(context)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioVideoEnable(pub u32);

impl AudioVideoEnable {
    pub const fn video(self) -> bool {
        self.0 & 1 != 0
    }
    pub const fn audio(self) -> bool {
        self.0 & 2 != 0
    }
    pub const fn fast_states(self) -> bool {
        self.0 & 4 != 0
    }
    pub const fn hard_disable_audio(self) -> bool {
        self.0 & 8 != 0
    }
}

#[repr(i32)]
#[derive(Clone, Copy)]
pub enum LogLevel {
    Debug = 0,
    Info = 1,
    Warn = 2,
    Error = 3,
}

#[repr(i32)]
#[derive(Clone, Copy)]
pub enum RumbleEffect {
    Strong = 0,
    Weak = 1,
}

#[derive(Clone, Copy)]
pub struct InputBinding {
    pub port: u32,
    pub device: u32,
    pub index: u32,
    pub id: u32,
    pub label: &'static CStr,
}

#[derive(Clone, Copy)]
pub struct ControllerType {
    pub id: u32,
    pub label: &'static CStr,
}

#[derive(Clone, Copy)]
pub struct ControllerPort {
    pub types: &'static [ControllerType],
}

/// Backs input metadata that a frontend can retain after negotiation. The
/// nested controller descriptions must outlive the call: RetroArch shallow
/// copies each port and continues to use its pointer to this allocation.
pub(crate) struct InputRegistration {
    descriptors: Box<[InputDescriptor]>,
    ports: Box<[ControllerInfo]>,
    _types: Vec<Box<[ControllerDescription]>>,
}

// SAFETY: all string pointers target immutable 'static C strings and the
// port pointers target immutable boxed allocations owned by this registration.
// Moving the owner does not move those allocations. The host is required to
// release its pointers before the Runtime drops the registration.
unsafe impl Send for InputRegistration {}

impl InputRegistration {
    pub(crate) fn publish(&mut self, env: Environment) {
        if !self.descriptors.is_empty() {
            unsafe { env(SET_INPUT_DESCRIPTORS, self.descriptors.as_mut_ptr().cast()) };
        }
        if !self.ports.is_empty() {
            unsafe { env(SET_CONTROLLER_INFO, self.ports.as_mut_ptr().cast()) };
        }
    }
}

pub(crate) fn register_input(
    env: Environment,
    bindings: &[InputBinding],
    ports: &[ControllerPort],
) -> InputRegistration {
    let descriptors = if bindings.is_empty() {
        Vec::new().into_boxed_slice()
    } else {
        let mut descriptors: Vec<_> = bindings
            .iter()
            .map(|b| InputDescriptor {
                port: b.port,
                device: b.device,
                index: b.index,
                id: b.id,
                description: b.label.as_ptr(),
            })
            .collect();
        descriptors.push(InputDescriptor {
            port: 0,
            device: 0,
            index: 0,
            id: 0,
            description: ptr::null(),
        });
        descriptors.into_boxed_slice()
    };

    let types: Vec<Box<[ControllerDescription]>> = if ports.is_empty()
        || ports
            .iter()
            .any(|p| p.types.is_empty() || u32::try_from(p.types.len()).is_err())
    {
        Vec::new()
    } else {
        ports
            .iter()
            .map(|p| {
                p.types
                    .iter()
                    .map(|t| ControllerDescription {
                        description: t.label.as_ptr(),
                        id: t.id,
                    })
                    .collect()
            })
            .collect()
    };
    let ports = if types.is_empty() {
        Vec::new().into_boxed_slice()
    } else {
        let mut ports: Vec<_> = types
            .iter()
            .map(|t| ControllerInfo {
                types: t.as_ptr(),
                num_types: t.len() as u32,
            })
            .collect();
        ports.push(ControllerInfo {
            types: ptr::null(),
            num_types: 0,
        });
        ports.into_boxed_slice()
    };

    let mut registration = InputRegistration {
        descriptors,
        ports,
        _types: types,
    };
    registration.publish(env);
    registration
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        static RETAINED_TYPES: Cell<*const ControllerDescription> =
            const { Cell::new(ptr::null()) };
        static RETAINED_DESCRIPTORS: Cell<*const InputDescriptor> =
            const { Cell::new(ptr::null()) };
    }

    unsafe extern "C" fn retain_input(command: u32, data: *mut c_void) -> bool {
        match command {
            SET_INPUT_DESCRIPTORS => RETAINED_DESCRIPTORS.set(data.cast()),
            SET_CONTROLLER_INFO => {
                // Model a host retaining a shallow copy of the C port.
                RETAINED_TYPES.set(unsafe { (*data.cast::<ControllerInfo>()).types });
            }
            _ => return false,
        }
        true
    }

    #[test]
    fn input_storage_outlives_environment_call() {
        let registration = register_input(
            retain_input,
            &[InputBinding {
                port: 0,
                device: DEVICE_JOYPAD,
                index: 0,
                id: 0,
                label: c"Jump",
            }],
            &[ControllerPort {
                types: &[
                    ControllerType {
                        id: DEVICE_JOYPAD,
                        label: c"Digital pad",
                    },
                    ControllerType {
                        id: DEVICE_ANALOG,
                        label: c"Analog pad",
                    },
                ],
            }],
        );

        // Move the registration, as the Runtime does, before using the pointers.
        let registration = Box::new(registration);
        let types = RETAINED_TYPES.get();
        let descriptors = RETAINED_DESCRIPTORS.get();
        assert_eq!(types, registration._types[0].as_ptr());
        assert_eq!(descriptors, registration.descriptors.as_ptr());
        assert_eq!(registration.ports[0].num_types, 2);
        assert!(registration.ports[1].types.is_null());
        assert_eq!(unsafe { (*types.add(1)).id }, DEVICE_ANALOG);
        assert_eq!(
            unsafe { CStr::from_ptr((*types.add(1)).description) },
            c"Analog pad"
        );
        assert_eq!(
            unsafe { CStr::from_ptr((*descriptors).description) },
            c"Jump"
        );
        assert!(unsafe { (*descriptors.add(1)).description.is_null() });
    }
}
