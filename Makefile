# ShowOff checks. `make check` is the definition of done for a package.
FLUTTER := ./tool/flutter
DART := ./tool/dart

# Tests never touch the real library or settings (wave 20261130153507,
# decision 3): everything the core writes goes under this directory. Set it
# yourself to keep the output; otherwise each run gets a fresh temp directory.
ifndef SHOWOFF_DATA_DIR
SHOWOFF_DATA_DIR := $(shell mktemp -d -t showoff-check)
endif
export SHOWOFF_DATA_DIR

.PHONY: check fmt lint-rust test-rust deny toolchain-sync analyze test-dart test-flutter build-macos disk

check: toolchain-sync fmt-check lint-rust test-rust deny analyze test-dart test-flutter

fmt:
	cd rust && cargo fmt --all
	$(DART) format packages showoff_flutter

.PHONY: fmt-check
fmt-check:
	cd rust && cargo fmt --all -- --check
	$(DART) format --output=none --set-exit-if-changed packages showoff_flutter

lint-rust:
	cd rust && cargo clippy --workspace --all-targets -- -D warnings

test-rust:
	cd rust && cargo test --workspace

deny:
	cd rust && cargo deny check licenses bans sources

# native_toolchain_rust reads the toolchain file beside the crate it builds.
toolchain-sync:
	diff rust/rust-toolchain.toml rust/crates/showoff-ffi/rust-toolchain.toml

analyze:
	$(DART) analyze --fatal-infos packages showoff_flutter

test-dart:
	cd packages/showoff_core_api && ../../$(DART) test
	cd packages/showoff_core_fake && ../../$(DART) test
	cd packages/showoff_core && ../../$(DART) test

test-flutter:
	cd showoff_flutter && ../$(FLUTTER) test

build-macos:
	cd showoff_flutter && ../$(FLUTTER) build macos --release

# What this repo is costing on disk.
disk:
	@du -sh .toolchain showoff_flutter/build spikes 2>/dev/null || true
	@df -h /System/Volumes/Data | tail -1
