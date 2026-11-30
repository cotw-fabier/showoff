# ShowOff

A fast, keyboard-first screenshot and screen recording app with a built-in
editor. Open source, macOS first.

Status: **M0** (foundations and spikes). Nothing here is usable yet.

- Spec: [`docs/spec/SPEC.md`](docs/spec/SPEC.md)
- How work is organised: [`docs/notes/README.md`](docs/notes/README.md)
- Conventions: [`docs/CONVENTIONS.md`](docs/CONVENTIONS.md)

## Layout

```
rust/                 the core (Cargo workspace, crates under rust/crates/)
packages/             Dart: showoff_core_api, showoff_core_fake, showoff_core
showoff_flutter/      the app; its macos/ runner holds the Swift code
spikes/               M0 experiments, kept as evidence, not as a base
tool/                 tool/flutter and tool/dart run the pinned Flutter SDK
docs/                 spec, conventions, wave plans and notes
```

## Building

Requirements: macOS 26 on Apple Silicon, Xcode 26, rustup.

```sh
make check          # formatters, clippy, tests, licence check, analyzer
make build-macos    # showoff_flutter/build/macos/Build/Products/Release/ShowOff.app
```

`tool/flutter` clones the pinned Flutter master commit into `.toolchain/`
(about 2 GB) on first use. Do not use a `flutter` from your PATH: first-party
multi-window is master-only.

## Licence

MIT OR Apache-2.0, at your option. See `LICENSE-MIT` and `LICENSE-APACHE`.
