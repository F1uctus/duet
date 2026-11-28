Source: webrtc-util 0.17.3, published by webrtc-rs on crates.io.

The Unix interface enumerator uses nix's net feature. nix 0.32 confines
macOS kernel-control APIs to macOS, which keeps this build compatible with
current libc on iOS. The Rust implementation is unchanged.
