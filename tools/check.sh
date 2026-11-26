#!/bin/sh
# The checks every commit passes (the pre-commit hook runs them): formatting, clippy with warnings as
# errors, package recovery fixtures, packages' checksums, the tests, the snapshots among them, and real clients in the nested compositor. About two
# minutes. The nested test needs sway, Xwayland, foot, grim, dbus-daemon and gdbus.
#
#   tools/check.sh
set -eu
cd "$(dirname "$0")/../clamshell"
python3 ../tools/tests/package-recovery.py
../tools/tests/package-sums.sh
python3 tests/nested_env_test.py
cargo fmt --check
cargo clippy --workspace --all-targets --quiet -- -D warnings
# (The development build too: --snapshot and the demo library.)
cargo clippy --package clamshell --features dev --quiet -- -D warnings
# The device's build, without the nested session (the tests and examples too).
cargo clippy --workspace --all-targets --no-default-features --quiet -- -D warnings
# (And the release build, where code under cfg(debug_assertions) is gone.)
cargo clippy --workspace --release --quiet -- -D warnings
cargo test --workspace --quiet
# The docs, private items too (a broken link is a warning, so an error here).
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --document-private-items --quiet
# Real clients (Wayland and X11) in ClamShell nested in headless sway, on the build just made.
cargo build --quiet
cargo build --package clamshell-compositor --examples --quiet
python3 tests/nested-compositor.py
# An app at a UI scale, drawn for it and shown pixel for pixel.
python3 tests/ui-scale.py
