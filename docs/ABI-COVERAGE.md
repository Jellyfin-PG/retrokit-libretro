# Libretro ABI coverage audit

This package is the **core side** of libretro API v1: it turns a Rust emulator or game engine into a libretro core. A frontend (RetroArch, or another host) loads that core and supplies services. It is **not** a Rust reimplementation of RetroArch, a driver stack, an emulator, or a browser runtime.

## References and scope

- [Play! header at the exact harness pin](https://github.com/jpd002/Play-/blob/b72057621e55608e0b10f14ee9e54d56fd6cc99c/Source/ui_libretro/ext/libretro.h), mirrored in `PLAY-UPSTREAM.lock`.
- [RetroArch reference header at the RetroKit build pin](https://github.com/libretro/RetroArch/blob/f6f15811a9ecc2eb29e32871941aaedca7487846/libretro-common/include/libretro.h).
- [Libretro core development guide](https://docs.libretro.com/development/cores/developing-cores/), [hardware rendering guide](https://docs.libretro.com/development/cores/opengl-cores/), and [RetroAchievements setup and compatibility](https://docs.libretro.com/guides/retroachievements/).

The Play! header defines **77** environment command names. The RetroArch reference defines **102** names (**101** distinct command values; core assets directory has a deprecated alias), with **25** names added and no older command renumbered or removed. Duplicate declarations of the identical name/value are counted once. Both headers report `RETRO_API_VERSION = 1`; that integer alone does not imply support for any optional command. The Rust export macro declares all 25 entry-point names from the reference header; not every backend implements every optional behavior behind those names.

## Function exports versus frontend services

| API boundary | What the core package handles | What remains with the backend or frontend |
| --- | --- | --- |
| Setup and lifecycle | Standard `retro_api_version`, six callback setters, metadata and AV queries, init/deinit, content/no-content load, unload, reset, run, and region exports | Backend emulation and timing, content decoding, BIOS/media handling; frontend scheduling |
| Input | Frontend polled digital joypad and analog axes, plus negotiated input extensions where exposed | Mapping host keys/controllers to logical devices, physical hotplug, backend controller behavior |
| AV | Negotiated XRGB8888, RGB1555 and RGB565 frames, stereo samples/batches, frame duplication when supported, and optional hardware context negotiation | Backend video/audio production; frontend display, mixer and driver; backend renderer must own its GPU objects and context lifecycle |
| Save data and states | `retro_get_memory_*` and `retro_serialize*` entry points; memory map publication for compatible hosts | Backend layout and consistent serialization; frontend save paths, disk persistence, compression, rewind and runahead policy |
| Multi-image media | `Core::load_special` backs the standard `retro_load_game_special` export. `DiskControl` negotiates either base or extended callbacks. | The backend declares content roles and owns content interpretation, tray and disc selection. Symbol presence alone is not support. |
| Cheats | Standard `retro_cheat_set` and `retro_cheat_reset` exports dispatch to backend hooks | Code parsing and emulated memory effects belong to the backend. The frontend may also apply its own cheats using supported memory maps. |
| Achievements | Optional support flag and description of emulator memory; do not advertise support until validated for the given backend | Frontend content identification, authentication, achievement evaluation and unlocks. RAM alone is not proof of achievement support. |

RetroArch menus, controller remaps, overlays, shader chains, playlists, privacy settings, latency policy, savestate files, online services, recording/streaming, and RetroKit's browser adapters are not interchangeable with the libretro core ABI. Some have explicit environment hooks below; none is implemented wholesale by exporting the core ABI. Compare actual behavior separately on each frontend, target, and backend.

## Negotiation and lifetime rules

- Do not assume a frontend implements a command or that the return value always means the same thing. `GET_INPUT_BITMASKS` returns capability directly and ignores the payload. Option v2 registration's return indicates **category support**, not whether the definitions registered. Use the option version query to choose v2/v1/legacy. Copy frontend-owned option (and analogous string) values before a later callback can invalidate them.
- Use full command values, not just low IDs. In particular, plain `44` describes serialization quirks, whereas `44 | 0x10000` requests a hardware shared context. Plain `30` has two names for the same command.
- Observe the lifetime contract on each payload and callback. Frontends copy memory-map descriptors and their strings, but the described backing RAM and its address must remain valid during access. In practice the [pinned RetroArch environment handlers](https://github.com/libretro/RetroArch/blob/f6f15811a9ecc2eb29e32871941aaedca7487846/runloop.c) shallow-copy controller and memory map structs. Keep nested controller types and address-space names valid through their registration. A usable address map must also model mirrors, gaps, aliasing, endianness, and writeability correctly for the emulated hardware. Serialize frontend, core, and memory access.
- Advertise optional interfaces only when the backend has behavior to back them up. Register input metadata and options early; register disk callbacks during initialization and allow an initial image selection before content is loaded. Request hardware rendering while loading content and only use host GPU operations during their valid context lifetime. When a hardware path is active, use the hardware framebuffer sentinel (or a null duplicate frame), not a software pixel buffer.
- `Frontend::raw` exposes a C ABI call, not a substitute for typed negotiation or a safety warranty. An advanced core must supply the exact structure, ABI calling convention, bounds, version checks, callbacks, and teardown required by the reference header. Calls may fail normally. Do not invoke an arbitrary command from an untrusted external value.

## Environment command inventory

Names below omit the `RETRO_ENVIRONMENT_` prefix. **E** means bitwise OR with `0x10000`. `RETRO_ENVIRONMENT_PRIVATE = 0x20000` is a flag, not an interoperable command. A dash under Play! means the command is not defined in its pinned header, not that every build of Play! or every frontend rejects it.

- **Typed:** the core adapter owns this command or exposes a first-class wrapper for it. The frontend can still decline; backend implementations opt in.
- **Raw:** no built-in adapter behavior; an advanced backend may use the raw environment interface when the frontend implements the exact command.
- **Backend:** no turnkey support. Requires backend-specific protocols, resources, threads or frontend support in addition to raw access.
- **Alias:** same command value as another documented name.

### Lifecycle and environment

| Environment command | Value | Play! pin | Wrapper |
| --- | ---: | :---: | --- |
| `SHUTDOWN` | 7 | yes | Raw |
| `SET_PERFORMANCE_LEVEL` | 8 | yes | Raw |
| `SET_SUPPORT_NO_GAME` | 18 | yes | Typed |
| `GET_LIBRETRO_PATH` | 19 | yes | Raw |
| `SET_PROC_ADDRESS_CALLBACK` | 33 | yes | Backend |
| `GET_USERNAME` | 38 | yes | Raw |
| `GET_LANGUAGE` | 39 | yes | Typed: `Frontend::language` |
| `GET_JIT_CAPABLE` | 74 | yes | Raw |
| `GET_DEVICE_POWER` | 77 + E | yes | Raw |
| `GET_MEMORY_STATUS` | 86 + E | - | Raw |
| `GET_CALENDAR_TIME_INTERFACE` | 107 + E | - | Backend |

### Video and hardware

`Frontend::hardware_context` can negotiate the generic native C hardware callback; a backend still needs the actual graphics API, its lifecycle callbacks and resource handling. The browser bridge and advanced native GPU negotiation protocols are separate integrations.

| Environment command | Value | Play! pin | Wrapper |
| --- | ---: | :---: | --- |
| `SET_ROTATION` | 1 | yes | Raw |
| `GET_OVERSCAN` | 2 | yes | Raw |
| `GET_CAN_DUPE` | 3 | yes | Typed |
| `SET_PIXEL_FORMAT` | 10 | yes | Typed |
| `SET_HW_RENDER` | 14 | yes | Typed |
| `SET_SYSTEM_AV_INFO` | 32 | yes | Typed |
| `SET_GEOMETRY` | 37 | yes | Typed |
| `GET_CURRENT_SOFTWARE_FRAMEBUFFER` | 40 + E | yes | Backend |
| `GET_HW_RENDER_INTERFACE` | 41 + E | yes | Backend |
| `SET_HW_RENDER_CONTEXT_NEGOTIATION_INTERFACE` | 43 + E | yes | Backend |
| `SET_HW_SHARED_CONTEXT` | 44 + E | yes | Backend |
| `GET_TARGET_REFRESH_RATE` | 50 + E | yes | Typed: `Frontend::target_refresh_rate` |
| `GET_PREFERRED_HW_RENDER` | 56 | yes | Typed: `Frontend::preferred_hardware_context` |
| `GET_HW_RENDER_CONTEXT_NEGOTIATION_INTERFACE_SUPPORT` | 73 + E | yes | Backend |
| `SET_VIDEO_VIEWS` | 95 + E | - | Backend |
| `GET_VIDEO_VIEWS_STATUS` | 96 + E | - | Backend |
| `GET_VR_FRAME_STATE` | 97 + E | - | Backend |
| `GET_VR_HEAD_POSE` | 98 + E | - | Backend |
| `GET_VIDEO_DECODE_INTERFACE` | 99 + E | - | Backend |
| `GET_VR_CONTROLLER_POSES` | 100 + E | - | Backend |
| `GET_HDR_METADATA` | 101 + E | - | Raw |
| `GET_DISPLAY_METADATA` | 102 + E | - | Raw |
| `GET_HW_RENDER_UPSCALER_INTERFACE` | 103 + E | - | Backend |
| `GET_HW_SHARED_CONTEXT_INTERFACE` | 104 + E | - | Backend |
| `GET_VIDEO_SCREEN_BUFFER` | 108 + E | - | Backend |

### Audio and pacing

| Environment command | Value | Play! pin | Wrapper |
| --- | ---: | :---: | --- |
| `SET_FRAME_TIME_CALLBACK` | 21 | yes | Raw |
| `SET_AUDIO_CALLBACK` | 22 | yes | Backend |
| `GET_AUDIO_VIDEO_ENABLE` | 47 + E | yes | Typed: `Frontend::audio_video_enable` |
| `GET_FASTFORWARDING` | 49 + E | yes | Typed: `Frontend::is_fast_forwarding` |
| `SET_AUDIO_BUFFER_STATUS_CALLBACK` | 62 | yes | Backend |
| `SET_MINIMUM_AUDIO_LATENCY` | 63 | yes | Raw |
| `SET_FASTFORWARDING_OVERRIDE` | 64 | yes | Raw |
| `GET_THROTTLE_STATE` | 71 + E | yes | Raw |
| `GET_TARGET_SAMPLE_RATE` | 81 + E | - | Raw |
| `GET_AUDIO_SAMPLE_BATCH_FLOAT` | 85 + E | - | Backend |
| `GET_AUDIO_SAMPLE_BATCH_MULTI` | 94 + E | - | Backend |
| `GET_EXECUTION_PHASE` | 106 + E | - | Raw |

### Options

The wrapper registers v2 categories and values when available, then negotiates v1 or legacy for older hosts. It applies the initial frontend selection and polls for changes during play. Definitions are static, untranslated choices. Internationalization, dynamic menu visibility and core-initiated option changes are not part of the typed catalog.

| Environment command | Value | Play! pin | Wrapper |
| --- | ---: | :---: | --- |
| `GET_VARIABLE` | 15 | yes | Typed |
| `SET_VARIABLES` | 16 | yes | Typed |
| `GET_VARIABLE_UPDATE` | 17 | yes | Typed |
| `GET_CORE_OPTIONS_VERSION` | 52 | yes | Typed |
| `SET_CORE_OPTIONS` | 53 | yes | Typed |
| `SET_CORE_OPTIONS_INTL` | 54 | yes | Raw |
| `SET_CORE_OPTIONS_DISPLAY` | 55 | yes | Typed: `Frontend::show_option` |
| `SET_CORE_OPTIONS_V2` | 67 | yes | Typed |
| `SET_CORE_OPTIONS_V2_INTL` | 68 | yes | Raw |
| `SET_CORE_OPTIONS_UPDATE_DISPLAY_CALLBACK` | 69 | yes | Raw |
| `SET_VARIABLE` | 70 | yes | Raw |

### Input and peripherals

| Environment command | Value | Play! pin | Wrapper |
| --- | ---: | :---: | --- |
| `SET_INPUT_DESCRIPTORS` | 11 | yes | Typed |
| `SET_KEYBOARD_CALLBACK` | 12 | yes | Backend |
| `GET_RUMBLE_INTERFACE` | 23 | yes | Typed |
| `GET_INPUT_DEVICE_CAPABILITIES` | 24 | yes | Typed: `Frontend::input_device_capabilities` |
| `GET_SENSOR_INTERFACE` | 25 + E | yes | Backend |
| `GET_CAMERA_INTERFACE` | 26 + E | yes | Backend |
| `GET_LOCATION_INTERFACE` | 29 | yes | Backend |
| `SET_CONTROLLER_INFO` | 35 | yes | Typed |
| `GET_LED_INTERFACE` | 46 + E | yes | Backend |
| `GET_MIDI_INTERFACE` | 48 + E | yes | Backend |
| `GET_INPUT_BITMASKS` | 51 + E | yes | Typed |
| `GET_INPUT_MAX_USERS` | 61 | yes | Raw |
| `GET_MICROPHONE_INTERFACE` | 75 + E | yes | Backend |

### Media and storage

| Environment command | Value | Play! pin | Wrapper |
| --- | ---: | :---: | --- |
| `GET_SYSTEM_DIRECTORY` | 9 | yes | Typed |
| `SET_DISK_CONTROL_INTERFACE` | 13 | yes | Typed |
| `GET_CONTENT_DIRECTORY` | 30 | yes | Alias |
| `GET_CORE_ASSETS_DIRECTORY` | 30 | yes | Raw |
| `GET_SAVE_DIRECTORY` | 31 | yes | Typed |
| `SET_SUBSYSTEM_INFO` | 34 | yes | Typed: `Core::SUBSYSTEMS` |
| `GET_VFS_INTERFACE` | 45 + E | yes | Typed v1: `Frontend::vfs`; raw for newer calls |
| `GET_DISK_CONTROL_INTERFACE_VERSION` | 57 | yes | Typed |
| `SET_DISK_CONTROL_EXT_INTERFACE` | 58 | yes | Typed |
| `SET_CONTENT_INFO_OVERRIDE` | 65 | yes | Backend |
| `GET_GAME_INFO_EXT` | 66 | yes | Backend |
| `GET_PLAYLIST_DIRECTORY` | 79 | yes | Raw |
| `GET_FILE_BROWSER_START_DIRECTORY` | 80 | - | Raw |
| `GET_VFS_AUTHORIZED_LOCATIONS` | 93 + E | - | Backend |

### Memory, state and integration

| Environment command | Value | Play! pin | Wrapper |
| --- | ---: | :---: | --- |
| `SET_MEMORY_MAPS` | 36 + E | yes | Typed |
| `SET_SUPPORT_ACHIEVEMENTS` | 42 + E | yes | Typed |
| `SET_SERIALIZATION_QUIRKS` | 44 | yes | Typed: `Frontend::serialization_quirks` |
| `GET_SAVESTATE_CONTEXT` | 72 + E | yes | Raw |
| `SET_NETPACKET_INTERFACE` | 78 | yes | Backend |
| `GET_NETPLAY_CLIENT_INDEX` | 82 + E | - | Backend |
| `EXEC_MEM_ALLOC` | 83 | - | Backend |
| `EXEC_MEM_FREE` | 84 | - | Backend |
| `SET_SERIALIZATION_QUIRKS_2` | 87 | - | Raw |
| `SET_SAVESTATE_LIFETIME` | 105 + E | - | Raw |
| `GET_LINK_INTERFACE` | 109 + E | - | Backend |

### Logging and UI

| Environment command | Value | Play! pin | Wrapper |
| --- | ---: | :---: | --- |
| `SET_MESSAGE` | 6 | yes | Typed |
| `GET_LOG_INTERFACE` | 27 | yes | Typed |
| `GET_PERF_INTERFACE` | 28 | yes | Raw |
| `GET_MESSAGE_INTERFACE_VERSION` | 59 | yes | Raw |
| `SET_MESSAGE_EXT` | 60 | yes | Raw |

## Verification tiers

1. Rust tests validate package behavior, fallback and rejection paths, but do not define C layout.
2. The independent C harness checks actual Rust exports and callbacks against the pinned Play! header. Experimental additions not declared there require the newer reference header or separately audited layouts.
3. A real RetroArch smoke run checks loader and frontend behavior for the test core. It does not certify every optional service, GPU API, console, frontend, or commercial game. Plain `wasm32-unknown-unknown` compilation verifies the library builds, not that a browser hosts the libretro ABI.
