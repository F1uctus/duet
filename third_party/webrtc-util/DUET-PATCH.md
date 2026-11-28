Source: webrtc-util 0.17.3, published by webrtc-rs on crates.io.

The Unix interface enumerator uses only nix's net feature. Disabling the
unused default features prevents nix 0.26 from compiling macOS kernel-control
ioctls on iOS. The Rust implementation is unchanged.
