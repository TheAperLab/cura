# Upstream source

This crate incorporates `crates/a11y-cli` from [Memoh v1.0.3](https://github.com/memohai/memoh/tree/cf00437571918804e736046597489c1fa6841f34/crates/a11y-cli), commit `cf00437571918804e736046597489c1fa6841f34`.

Copyright (C) 2026 MemohAI (memoh.ai).

At that revision, the Memoh repository's [LICENSE](https://github.com/memohai/memoh/blob/cf00437571918804e736046597489c1fa6841f34/LICENSE) is AGPLv3, and its [Cargo workspace metadata](https://github.com/memohai/memoh/blob/cf00437571918804e736046597489c1fa6841f34/Cargo.toml) declares Apache-2.0 for this crate. Both license texts are included here, and the crate's declared metadata is preserved.

Cura adds a library entry point for in-process sharing of snapshots, refs, and AT-SPI actions. The standalone CLI uses file-backed refs and requires the snapshot ID alongside each action's ref.
