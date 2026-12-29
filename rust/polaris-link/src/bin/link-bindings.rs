//! Writes the Swift side of `phone.rs` from the compiled library: see `ios/build-link.sh`.

fn main() {
    uniffi::uniffi_bindgen_swift();
}
