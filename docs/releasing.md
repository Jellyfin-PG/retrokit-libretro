# Build and release the Rust crate

GitHub Actions builds and tests the workspace on Linux, Windows, and macOS, checks the declared minimum Rust version, links the independent C ABI host on Windows against the pinned Play! header, and builds the consumer for WebAssembly. Then it packages and verifies the distributable Rust library. The successful workflow contains a **retrokit-libretro-crate** artifact holding the crate archive.

The Cargo registry is **crates.io**; GitHub Actions runs the release. The test core is an unpublished workspace fixture. The Cargo package contains the Rust library, documentation, generator, and the upstream MIT-licensed libretro API header. It does not include a Play! or RetroArch runtime.

## Local preflight (does not publish)

~~~powershell
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo package --locked --list -p retrokit-libretro
cargo package --locked -p retrokit-libretro
~~~

Inspect the archive in **target/package/**. Add **--allow-dirty** to the preflight package commands when intentionally checking uncommitted changes. The workflow does not allow dirty release builds.

## First release setup

1. Host this folder as its own GitHub repository and verify that the intended crate name is available on crates.io. Confirm the MIT license attribution before publishing publicly.
2. Create a GitHub Actions environment named **crates-io**. Add an environment secret named **CARGO_REGISTRY_TOKEN**: use an expiring crates.io token with the minimum publishing permissions. Restrict that environment to release tags and set required reviewers if your GitHub plan supports them. Protect release tags so only release maintainers can create or move them.
3. Merge the intended release commit to the default branch. Set **package.version** in **Cargo.toml** and refresh **Cargo.lock** if either is out of date. Push an exact **vMAJOR.MINOR.PATCH** tag for that commit; for version 0.1.0, the tag is **v0.1.0**. A pull request, branch push, or manual run can produce an artifact but cannot publish.
4. The release job starts only after the native and packaging jobs pass. It checks the tag matches Cargo metadata and comes from the default branch's history. Approve the **crates-io** environment if you enabled reviewers, then verify the version appeared on crates.io.

The publish step runs Cargo against the same tested source commit; it does not publish the Windows test DLL or upload release assets. Never put the registry token in files, tags, or command-line arguments.
