#!/bin/sh
# Builds Polaris Link (rust/polaris-link) for iPhone, iPad and the simulator, and writes the Swift
# side of it. To be run once before the project is opened in Xcode, and after each change there.
# Needs a Mac with Xcode and Rust.
set -eu
cd "$(dirname "$0")/../rust"

device=aarch64-apple-ios
simulator=aarch64-apple-ios-sim
export IPHONEOS_DEPLOYMENT_TARGET=17.0
rustup target add $device $simulator

for target in $device $simulator; do
    cargo rustc -p polaris-link --lib --features phone --crate-type staticlib --release --locked --target $target
done

library() { echo "target/$1/release/libpolaris_link.a"; }
out=target/ios
rm -rf $out
mkdir -p $out
cargo run -p polaris-link --features bindings --bin link-bindings --locked -- "$(library $device)" $out \
    --swift-sources --headers --modulemap --module-name polaris_linkFFI --modulemap-filename module.modulemap

package=../ios/PolarisLink
mv $out/polaris_link.swift $package/Sources/PolarisLink/
rm -rf $package/polaris_link.xcframework
xcodebuild -create-xcframework \
    -library "$(library $device)" -headers $out \
    -library "$(library $simulator)" -headers $out \
    -output $package/polaris_link.xcframework
