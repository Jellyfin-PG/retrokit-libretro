#!/usr/bin/env python3
"""Compare complete C type layouts and public macro values against Rust."""
from os import environ
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
VENDOR = ROOT / "vendor" / "libretro"
CHECKS = (
    ("retro_hw_render_callback", "context_destroy"),
    ("retro_memory_descriptor", "addrspace"),
    ("retro_vfs_interface", "open"),
    ("retro_core_option_v2_definition", "default_value"),
)
HELPERS = (
    ("RETRO_DEVICE_SUBCLASS(1, 3)", "retro_device_subclass(1, 3)"),
    ("RETRO_SENSOR_INDEX(773)", "retro_sensor_index(773)"),
    ("RETRO_SENSOR_BASE(773)", "retro_sensor_base(773)"),
    ("RETRO_SENSOR_SUBDEVICE(3, 5)", "retro_sensor_subdevice(3, 5)"),
)


def main() -> None:
    header = (VENDOR / "libretro.h").read_text(encoding="utf-8")
    types = sorted(set(re.findall(r"^(struct|union|enum)\s+(retro_\w+)\s*\{", header, re.M)))
    macro_declarations = re.findall(
        r"^[ \t]*#[ \t]*define[ \t]+((?:RETRO|LIBRETRO)\w+)([^\n]*)", header, re.M
    )
    macros = sorted(
        {
            name
            for name, tail in macro_declarations
            if not tail.startswith("(") and name not in {"RETRO_API", "RETRO_CALLCONV", "LIBRETRO_H__"}
        }
    )
    c = [
        '#include "libretro.h"',
        "#include <inttypes.h>",
        "#include <stdio.h>",
        "int main(void) {",
    ]
    rust = [
        "#![allow(dead_code)]",
        '#[path = "raw.rs"] mod raw;',
        "use raw::*;",
        "use std::mem::{align_of, offset_of, size_of};",
        "fn main() {",
    ]
    for kind, name in types:
        c.append(f'printf("layout {name} %zu %zu\\n", sizeof({kind} {name}), _Alignof({kind} {name}));')
        rust.append(f'println!("layout {name} {{}} {{}}", size_of::<{name}>(), align_of::<{name}>());')
    for name, field in CHECKS:
        c.append(f'printf("offset {name}.{field} %zu\\n", offsetof(struct {name}, {field}));')
        rust.append(f'println!("offset {name}.{field} {{}}", offset_of!({name}, {field}));')
    string_macros = {name for name, tail in macro_declarations if tail.lstrip().startswith('"')}
    for name in macros:
        if name in string_macros:
            c.append(f'printf("value {name} %s\\n", {name});')
            rust.append(
                f'println!("value {name} {{}}", '
                f'std::ffi::CStr::from_bytes_with_nul({name}).unwrap().to_str().unwrap());'
            )
            continue
        c_expr = f"(uintptr_t){name}" if name == "RETRO_HW_FRAME_BUFFER_VALID" else name
        rust_expr = f"{name} as usize" if name == "RETRO_HW_FRAME_BUFFER_VALID" else name
        c.append(f'printf("value {name} %" PRIu64 "\\n", (uint64_t)({c_expr}));')
        rust.append(f'println!("value {name} {{}}", {rust_expr} as u64);')
    for number, (c_expr, rust_expr) in enumerate(HELPERS):
        c.append(f'printf("helper {number} %" PRIu64 "\\n", (uint64_t)({c_expr}));')
        rust.append(f'println!("helper {number} {{}}", {rust_expr} as u64);')
    c.extend(["return 0;", "}"])
    rust.append("}")

    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        (tmp / "layout.c").write_text("\n".join(c), encoding="utf-8")
        (tmp / "layout.rs").write_text("\n".join(rust), encoding="utf-8")
        (tmp / "raw.rs").write_bytes((ROOT / "src" / "raw.rs").read_bytes())
        subprocess.run(
            (environ.get("CC", "cc"), "-std=c11", "-Wall", "-Wextra", "-Werror", "-I", str(VENDOR),
             str(tmp / "layout.c"), "-o", str(tmp / "c-layout")),
            check=True,
        )
        subprocess.run(
            (environ.get("RUSTC", "rustc"), "--edition", "2024",
             str(tmp / "layout.rs"), "-o", str(tmp / "rust-layout")),
            check=True,
        )
        c_output = subprocess.check_output((str(tmp / "c-layout"),), text=True).splitlines()
        rust_output = subprocess.check_output((str(tmp / "rust-layout"),), text=True).splitlines()
    if c_output != rust_output:
        for c_line, rust_line in zip(c_output, rust_output):
            if c_line != rust_line:
                print(f"C: {c_line} / Rust: {rust_line}")
        raise SystemExit("The generated Rust ABI differs from the pinned C header")
    print(f"Matched {len(types)} C layouts, {len(CHECKS)} field offsets, "
          f"and {len(macros) + len(HELPERS)} macro values against Rust")


if __name__ == "__main__":
    main()
