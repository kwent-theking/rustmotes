# Rustmotes on the native ABI (experiment)

Builds the unchanged `src/` against the prototype in
[horizon-native-abi](https://github.com/kwent1/horizon-native-abi), so one compiled library can run in
several Horizon builds. The released mod is still the wasm one, built from the folder above.

    cd abi
    RUSTC_BOOTSTRAP=1 cargo build --release -p horizon-native-entry

`RUSTC_BOOTSTRAP` is what the API crate itself is built with. The library is
`target/release/horizon_native_entry.dll` on Windows and `libhorizon_native_entry.so` on Linux.
`horizon-mod.toml` is compiled into it, so a change there needs a new build.

Pack it from the folder above with the `cargo-horizon-mod` of a checkout that has `pack-abi`:

    cargo horizon-mod pack-abi x86_64-pc-windows-msvc=<library> --manifest abi/horizon-mod.toml

Start a game built with `--features generated-native` with `HORIZON_EXPERIMENTAL_NATIVE_C` set to the
absolute path of that `.hmod`.
