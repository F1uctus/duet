Source: webrtc-util 0.17.3, published by webrtc-rs on crates.io.

The Unix interface enumerator uses nix's net feature. On iOS, nix 0.32
keeps macOS kernel-control APIs out of the build with current libc.
Other platforms retain the dependency version selected by upstream.
The Rust implementation is unchanged.
