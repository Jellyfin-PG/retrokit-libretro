# Raw libretro bindings

The public `retrokit_libretro::raw` module mirrors the C declarations from the [pinned upstream libretro.h](../vendor/libretro/libretro.h): all 25 standard exported functions, 420 public macros (including the four function-like helpers), and 247 named structs, enums and callback/type declarations. The wrapper's separate `abi` module and `Core` trait offer a smaller, emulator-facing contract. No libclang, bindgen, C compiler, or external runtime dependency is required to build the checked-in Rust bindings.

Use the original header for pointer lifetimes, commands, callback contracts, and version negotiation. C enum values retain their original constant names and use integer aliases; unknown values do not become invalid Rust enum discriminants. Incomplete C types are opaque and should only be used behind pointers. C-specific header guards, symbol visibility attributes and C89 compiler adaptations are not runtime declarations. The two cast macros are explicit typed constants, and Rust `const fn` helpers reproduce the device-subclass and sensor macros. Hardware, VFS, peripherals, and other frontend services remain optional: declaration availability does not imply frontend support or a backend implementation.

The declarations and header retain the upstream RetroArch team's MIT notice. There is no RetroArch frontend runtime or emulator implementation in the vendored files.

## Reproduce or check

Use Rust 1.99.1 with rustfmt, Python 3, Clang/libclang 19, and the version-pinned bindgen CLI. The generator verifies the SHA-256 of the unmodified header against the commit pin. Run from the crate root on a Linux system with a working Clang C include configuration:

~~~sh
rustup toolchain install 1.99.1 --profile minimal --component rustfmt
export RUSTUP_TOOLCHAIN=1.99.1
cargo install --locked bindgen-cli --version 0.73.2
python3 tools/generate-raw.py
python3 tools/generate-raw.py --check
python3 tools/check-raw-abi.py
~~~

Set `LIBCLANG_PATH` when LLVM is not discoverable. A minimal Linux image with libclang but no Clang driver may need `--clang-arg="-I$(gcc -print-file-name=include)"` when running the generator. CI checks the header pin and declaration inventory with `python3 tools/generate-raw.py --audit`, without installing bindgen. The ABI check compiles independent C and Rust probes on the same Linux host and compares sizes, alignments, selected offsets, and macro values. It does not link or load frontend symbols. Raw declarations use C ABI types and no generated host-specific layout assertions.
