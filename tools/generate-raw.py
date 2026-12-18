#!/usr/bin/env python3
"""Generate the crate's raw C libretro ABI from its pinned header with bindgen."""
from argparse import ArgumentParser
from hashlib import sha256
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]
HEADER = ROOT / "vendor" / "libretro" / "libretro.h"
OUT = ROOT / "src" / "raw.rs"
BINDGEN = "0.73.2"
UPSTREAM = "f6f15811a9ecc2eb29e32871941aaedca7487846"
SHA256 = "9e2c1305c881e4fb287787440c761f40871d16656210865c2c5c378f7f7f0f67"
PRELUDE = """\
//! Raw libretro C ABI. See the vendored header for the upstream API contracts.
//! This module provides declarations, not frontend implementations or a loader.
//!
//! Generated from RetroArch's MIT-licensed libretro.h at
//! f6f15811a9ecc2eb29e32871941aaedca7487846. Copyright (C) 2010–2024 The RetroArch team.
//! The full upstream notice is in vendor/libretro/libretro.h.

#![allow(non_camel_case_types, non_snake_case, non_upper_case_globals)]
"""
MACROS = """\
/// The C macro with the same name expands to `((void *)-1)`.
pub const RETRO_HW_FRAME_BUFFER_VALID: *mut ::core::ffi::c_void =
    ::core::ptr::without_provenance_mut(usize::MAX);

/// The C macro with the same name expands to `((uint64_t)-1)`.
pub const RETRO_LINK_UNBOUNDED: u64 = u64::MAX;

/// Rust form of the C function-like macro `RETRO_DEVICE_SUBCLASS(base, id)`.
pub const fn retro_device_subclass(base: u32, id: u32) -> u32 {
    (id.wrapping_add(1) << RETRO_DEVICE_TYPE_SHIFT) | base
}

/// Rust form of the C function-like macro `RETRO_SENSOR_INDEX(id)`.
pub const fn retro_sensor_index(id: u32) -> u32 {
    id >> RETRO_SENSOR_INDEX_SHIFT
}

/// Rust form of the C function-like macro `RETRO_SENSOR_BASE(id)`.
pub const fn retro_sensor_base(id: u32) -> u32 {
    id & RETRO_SENSOR_INDEX_MASK
}

/// Rust form of the C function-like macro `RETRO_SENSOR_SUBDEVICE(index, id)`.
pub const fn retro_sensor_subdevice(index: u32, id: u32) -> u32 {
    (index << RETRO_SENSOR_INDEX_SHIFT) | id
}
"""
MACRO_HELPERS = {
    "RETRO_DEVICE_SUBCLASS": "retro_device_subclass",
    "RETRO_SENSOR_INDEX": "retro_sensor_index",
    "RETRO_SENSOR_BASE": "retro_sensor_base",
    "RETRO_SENSOR_SUBDEVICE": "retro_sensor_subdevice",
}
NON_VALUES = {"RETRO_API", "RETRO_CALLCONV", "LIBRETRO_H__"}


def run(*args: str) -> str:
    return subprocess.check_output(args, cwd=ROOT, text=True, encoding="utf-8")


def audit(header: str, bindings: str) -> dict[str, int]:
    function_pattern = r"^RETRO_API\s+[^;\n]*?\b(retro_\w+)\s*\("
    macro_pattern = r"^[ \t]*#[ \t]*define[ \t]+((?:RETRO|LIBRETRO)\w+)\b"
    type_pattern = r"^(?:struct|union|enum)\s+(retro_\w+)\s*[;{]"
    typedef_pattern = r"^typedef\b[^;]+?\b(retro_\w+)\s*(?:\)|;)"
    groups = {
        "exported functions": (
            set(re.findall(function_pattern, header, re.M)),
            set(re.findall(r"\bpub fn (retro_\w+)\s*\(", bindings)),
        ),
        "C macros": (
            set(re.findall(macro_pattern, header, re.M)) - NON_VALUES,
            set(re.findall(r"\bpub const ((?:RETRO|LIBRETRO)\w+)\b", bindings))
            | {
                original
                for original, helper in MACRO_HELPERS.items()
                if re.search(r"\bpub const fn " + helper + r"\s*\(", bindings)
            },
        ),
        "C type names": (
            set(re.findall(type_pattern, header, re.M))
            | set(re.findall(typedef_pattern, header, re.M)),
            set(re.findall(r"\bpub (?:struct|union|enum|type) (retro_\w+)\b", bindings)),
        ),
    }
    for group, (expected, emitted) in groups.items():
        missing = expected - emitted
        if missing:
            raise SystemExit(f"Missing {group}: {', '.join(sorted(missing))}")
    return {group: len(expected) for group, (expected, _) in groups.items()}


def main() -> None:
    parser = ArgumentParser()
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true", help="regenerate and check raw.rs")
    mode.add_argument("--audit", action="store_true", help="check the header pin and declaration inventory without bindgen")
    parser.add_argument("--bindgen", default="bindgen", help="bindgen executable")
    parser.add_argument("--rustfmt", default="rustfmt", help="rustfmt executable")
    parser.add_argument("--clang-arg", action="append", default=[], help="optional Clang argument")
    args = parser.parse_args()
    header = HEADER.read_bytes()
    if sha256(header).hexdigest() != SHA256:
        raise SystemExit(f"libretro.h does not match the pinned {UPSTREAM} revision")
    if args.audit:
        coverage = audit(header.decode(), OUT.read_text(encoding="utf-8"))
        print(", ".join(f"{count} {group}" for group, count in coverage.items()))
        return
    if run(args.bindgen, "--version").strip() != f"bindgen {BINDGEN}":
        raise SystemExit(f"Install bindgen-cli {BINDGEN} before regenerating")
    bindings = run(
        args.bindgen,
        HEADER.relative_to(ROOT).as_posix(),
        "--rust-target",
        "1.88",
        "--rust-edition",
        "2024",
        "--allowlist-file",
        r".*libretro[.]h",
        "--use-core",
        "--ctypes-prefix",
        "::core::ffi",
        "--no-layout-tests",
        "--no-doc-comments",
        "--no-prepend-enum-name",
        "--formatter",
        "none",
        "--",
        "-x",
        "c",
        "-std=c11",
        *args.clang_arg,
    )
    generated = subprocess.check_output(
        (args.rustfmt, "--edition", "2024", "--emit", "stdout"),
        cwd=ROOT,
        input=PRELUDE + "\n" + bindings + "\n" + MACROS,
        text=True,
        encoding="utf-8",
    )
    coverage = audit(header.decode(), generated)
    encoded = generated.encode()
    if args.check:
        if not OUT.exists() or OUT.read_bytes() != encoded:
            raise SystemExit("src/raw.rs differs from generated bindings")
    else:
        OUT.write_bytes(encoded)
    print(", ".join(f"{count} {group}" for group, count in coverage.items()))


if __name__ == "__main__":
    main()
