#!/usr/bin/env bash
# Builds the Rust C-ABI static library for iOS device + simulator and packages
# it as ios/Frameworks/EhPandaCore.xcframework.  Run on macOS with Xcode.
set -euo pipefail

cd "$(dirname "$0")/.."

export IPHONEOS_DEPLOYMENT_TARGET=16.0

rustup target add aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios

cargo build --release --target aarch64-apple-ios -p ehpanda-ffi
cargo build --release --target aarch64-apple-ios-sim -p ehpanda-ffi
cargo build --release --target x86_64-apple-ios -p ehpanda-ffi

mkdir -p ios/Frameworks
SIM_LIB="ios/Frameworks/libehpanda_ffi_sim.a"
lipo -create \
  target/aarch64-apple-ios-sim/release/libehpanda_ffi.a \
  target/x86_64-apple-ios/release/libehpanda_ffi.a \
  -output "$SIM_LIB"

rm -rf ios/Frameworks/EhPandaCore.xcframework
xcodebuild -create-xcframework \
  -library target/aarch64-apple-ios/release/libehpanda_ffi.a \
  -library "$SIM_LIB" \
  -output ios/Frameworks/EhPandaCore.xcframework

rm -f "$SIM_LIB"
echo "Built ios/Frameworks/EhPandaCore.xcframework"
