# Saker Rust Coding Guidelines (MISRA-Equivalent Safety & Performance Standard)

> In C/C++ safety-critical engineering, teams rely on **MISRA C / AUTOSAR C++14** plus static analyzers (Polyspace, Coverity, clang-tidy).
> In **Rust**, **Saker** enforces an equivalent compile-time standard built on the **Rust API Guidelines**, **Effective Rust**, **Ferrocene (ISO 26262 ASIL-D Rust subset)** principles, and strict **`rustc` + `clippy` static gates** configured directly in `Cargo.toml`.

---

## 1. Zero-Panic Production Rule (Abort-Safe)
Because `Cargo.toml` sets `panic = "abort"` in Release builds for minimum binary size and peak speed, any panic in production code terminates the process immediately:
- **Enforced by**: `clippy::unwrap_used = "deny"`, `clippy::expect_used = "deny"`, `clippy::panic = "deny"`.
- **Rule**: Never call `.unwrap()`, `.expect()`, or `panic!()` in `src/`. Propagate errors with `Result<T, E>` / `Option<T>` and handle fallbacks explicitly.
- **Rule**: Avoid unchecked slice indexing (`slice[i]`); prefer `.get(i)` or bounded `.min(...)` ranges.

## 2. Strict `unsafe` Containment & Safety Proofs (FFI / Win32)
All `libmpv` FFI and Win32 P/Invoke calls are isolated to `src/mpv_ffi.rs`, `src/video_host.rs`, and `src/single_instance.rs`.
- **Enforced by**: `unsafe_op_in_unsafe_fn = "deny"`, `clippy::undocumented_unsafe_blocks = "deny"`, `missing_safety_doc = "warn"`.
- **Rule**: Every `unsafe { ... }` block MUST have an adjacent `// SAFETY: ...` comment proving pointer validity, lifetime, alignment, and thread-safety invariants.
- **Rule**: Raw pointers must never escape FFI modules into `src/ui.rs`; wrap OS resources in RAII structs with deterministic `Drop` implementations (`NativeVideoHost`, `MpvEngine`, `MmcssGuard`).

## 3. Zero-Allocation Hot Path & Lock-Free Concurrency
- **Enforced by**: `clippy::perf = "deny"`.
- **Rule**: Hot playback state (`position`, `duration`, `volume`, `speed`, `is_paused`, `video_width/height`) uses lock-free `AtomicU64`/`AtomicU32`/`AtomicBool` — never take a `Mutex` or allocate `String`/`Vec` in per-frame or immersive-mode paths.
- **Rule**: During immersive playback (all overlays hidden), the UI loop MUST park on `async_channel::Receiver::recv().await` with **0 timers and 0 wakeups/sec**.

## 4. Mandatory Static Analysis Gate (Before Every Release)
Run the full static violation check with zero warnings allowed:
```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo build --release
```
