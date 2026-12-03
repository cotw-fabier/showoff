# Conventions

Short on purpose. The spec (`docs/spec/SPEC.md`) says what to build; this says
how the code is kept.

## Toolchains

- **Rust** is pinned in `rust/rust-toolchain.toml`. A byte-identical copy sits
  in `rust/crates/showoff-ffi/` because the native-asset build hook reads the
  file beside the crate it builds. `make check` diffs them.
- **Flutter** is pinned to a master-channel commit in `tool/flutter.version`.
  Always run `tool/flutter` and `tool/dart`, never the ones on PATH.
- Both pins are bumped deliberately, in their own wave.
- Apple Silicon only. The Xcode project sets `ARCHS = arm64`.

## Rust

1. Every dependency is declared once in `rust/Cargo.toml`
   `[workspace.dependencies]`; crates write `{ workspace = true }`.
2. No `unwrap` or `expect` outside tests (clippy denies both). No `dbg!`.
3. `unsafe` is forbidden workspace-wide and allowed only in
   `showoff-capture`, `showoff-record`, `showoff-audio`, `showoff-input` and
   `showoff-ffi`, each of which says so in its manifest; and in one module
   each of `showoff-dest` (`src/sys.rs`, pasteboard and ImageIO),
   `showoff-craft` (`src/surface.rs`, IOSurface import) and
   `showoff-ocr` (`src/mac.rs`, Vision). Every `unsafe` block
   has a `SAFETY:` comment.
4. Every FFI entry point wraps its body in `catch_unwind`, null-checks its
   pointers and copies what crosses. The release profile keeps
   `panic = "unwind"` for that reason.
5. No `block_on` in `showoff-ffi`. A call enqueues and returns.
6. One tokio runtime per process, owned by `showoff-ffi` (or by the binary in
   `showoff-cli`).
7. Only `showoff-craft` may depend on FilmCraft or craft-libs.
   `showoff-capture` and `showoff-record` must never depend on
   `showoff-craft`.
8. Public items are documented (`missing_docs` warns; clippy runs with
   warnings denied).
9. Op codes in `showoff-types` are stable and never reused. A change an older
   front-end cannot read bumps `ABI_VERSION`.

## Dart and Flutter

1. Widgets depend on `showoff_core_api` only. `showoff_core` is imported in
   `main.dart` and nowhere else.
2. Every `CoreApi` behaviour is covered by `coreApiConformance`, which runs
   against the fake and the real core.
3. All windowing calls live in `showoff_flutter/lib/app/window/`. Nothing
   else imports Flutter's internal windowing library.
4. Pixels never cross FFI as bytes. Preview frames are external textures;
   thumbnails are file paths.

## Swift

Swift lives in `showoff_flutter/macos/Runner/`. It holds view state only and
talks to the core through the same C ABI as Dart (`so_attach_callback`,
`so_call`). Sink callbacks arrive on a core worker thread: copy the bytes and
hop to the main actor.

## Licences

Link only MIT, Apache-2.0, Zlib, BSD or ISC code, plus MPL-2.0 dependencies
used unmodified (never patch an MPL file here; send the fix upstream, and
list the dependency in `NOTICE`). `cargo deny` enforces it
(`rust/deny.toml`). GPL and AGPL projects may be read, never copied.

## Disk

Builds are large. The pinned Flutter SDK is about 2 GB; a FilmCraft build is
several GB of cargo output. `make disk` shows what the repo is using. Never
run a bare `cargo clean` on a machine with a shared cargo `target-dir`: it
removes every project's build output, not just this one's.

## Git

Wave branches are `w/<wave id>`. Agents do not commit; the integrator does,
at the end of every wave, in commits split by area.
