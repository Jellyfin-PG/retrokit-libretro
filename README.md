# RetroKit Rust libretro

[![Rust Crate Build](https://github.com/Jellyfin-PG/retrokit-libretro/actions/workflows/rust-crate.yml/badge.svg)](https://github.com/Jellyfin-PG/retrokit-libretro/actions/workflows/rust-crate.yml)
[![WASM Demo Build](https://github.com/Jellyfin-PG/retrokit-libretro/actions/workflows/gb-wasm-pages.yml/badge.svg)](https://github.com/Jellyfin-PG/retrokit-libretro/actions/workflows/gb-wasm-pages.yml)
[![Crates.io](https://img.shields.io/crates/v/retrokit-libretro.svg)](https://crates.io/crates/retrokit-libretro)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Live Demo](https://img.shields.io/badge/demo-GitHub%20Pages-5eead4.svg)](https://jellyfin-pg.github.io/retrokit-libretro/)

A dependency-free Rust library for writing libretro cores. Implement the emulator in Rust and use `export_core!` to expose the standard libretro ABI as a native dynamic library or WebAssembly module. The crate doesn't compile or link against RetroArch, and consuming it doesn't require a C compiler or a binding generator. RetroArch is one frontend that can load a finished core. You can call the same Rust backend directly in a test or application with no frontend installed.

## Live Demo (Game Boy / Mizu in WASM)

Try the browser demo powered by `retrokit-libretro` + a pinned, patched build of [`mizu-core`](https://github.com/Amjad50/mizu):

- **Demo:** https://jellyfin-pg.github.io/retrokit-libretro/
- **Source:** [demo/gb/](demo/gb/) (built and deployed by [gb-wasm-pages.yml](.github/workflows/gb-wasm-pages.yml))

Load any `.gb` or `.gbc` ROM to play and inspect the live libretro ABI negotiation (`retro_*` callbacks, options v2, input descriptors, memory maps, and `SET_SUPPORT_ACHIEVEMENTS`).

## Use it in a Rust core

Set the emulator's library crate type to `cdylib`. During development, use this crate as a path dependency:

~~~toml
[lib]
crate-type = ["cdylib"]

[dependencies]
retrokit-libretro = { path = "../retrokit-libretro" }
~~~

Implement `retrokit_libretro::Core`, then export the core once in your crate:

~~~rust,ignore
retrokit_libretro::export_core!(super::MyEmulator);
~~~

The repository's test core (`test-core/src/lib.rs`) has a complete implementation using generated video, audio, and save data. A backend with no option definitions doesn't register options. A backend that implements disk controls uses the same interface on older and newer frontends, with extended controls advertised only when supported.

## What the crate provides

| Interface | Rust implementation |
| --- | --- |
| Core ABI | All 25 standard symbols; metadata, lifecycle, reset, content/no-content and typed subsystem loads |
| Core options | Native v2 categories and values, v1/legacy fallback, defaults, polling and visibility |
| Input | Standard two-pad convenience view, port descriptors, rumble, bitmask polling, and raw input for additional ports and devices |
| Video and audio | XRGB8888, RGB565, RGB1555, frame duplication, hardware context negotiation, stereo batch/sample output, geometry and frontend timing queries |
| State, saves and memory | Save-state buffers, stable save/system/RTC/video RAM views, custom subsystem memory IDs, multiple guest address-map descriptors, cheat callbacks and achievement capability negotiation |
| Media and host services | Basic/extended disk control, subsystem type registration, VFS v1 as Rust file I/O, directories, messages and logging |

For advanced features, `retrokit_libretro::raw` contains checked-in Rust declarations generated from the pinned upstream header; call an environment command through `Frontend::raw` with the correct ABI payload. This leaves emulator and frontend behavior with their owners. See [raw binding details](docs/raw-bindings.md).

See [ABI coverage](docs/ABI-COVERAGE.md) for the full pinned environment command inventory. Optional services still need frontend support. The runtime itself does not emulate a system, render PS2 graphics or run the RetroArch UI. Memory maps enable a frontend to inspect guest memory; actual achievement hashing, evaluation and unlocks still require a compatible backend and frontend. Browser and GPU drivers are separate integrations. Building for WebAssembly is not by itself a browser launcher.

C callbacks assume a conforming frontend using the platform C ABI. The adapter manages a single core instance. Frontends serialize entry points and must not keep or concurrently mutate borrowed frame buffers. The backend keeps mapped RAM stable for as long as the frontend can access it. Synchronous memory queries during RAM-map publication are supported; other reentrant core calls fail closed. Panics are contained in unwind builds; builds configured to abort cannot recover.

## Verify

~~~powershell
cargo fmt --all --check
cargo clippy --offline --locked --workspace --all-targets -- -D warnings
cargo test --offline --locked --workspace
cargo build --offline --locked --workspace --target wasm32-unknown-unknown
./tests/Run-RetroArchSmoke.ps1 -RetroArch PATH_TO_PORTABLE_RETROARCH_EXE
~~~

A portable RetroArch smoke test verifies that the real frontend applies both values of a Rust-declared option, runs exactly 12 frames per launch and saves eight SRAM bytes.

[Build and publication instructions](docs/releasing.md) describe the GitHub Actions workflow and crates.io release.
