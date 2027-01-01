# Contributing

Ideas, bug reports and changes are welcome. For something big, open an issue first, so that no work is wasted. Be kind to each other.

## Building

You need Rust, CMake and a C++ compiler (Visual Studio Build Tools on Windows). On Linux, also install `libasound2-dev` and `libfontconfig-dev`.

```bash
cargo run --release -p catbox-desktop
```

| Crate | What's inside |
|---|---|
| `crates/core` | catbox API, database, sync, encryption, downloading tracks to disk |
| `crates/audio` | audio engine: gapless playback, crossfade, high-quality resampling |
| `crates/sound` | equalizer and measuring loudness, for both players |
| `crates/look` | the format of looks, and those that come with the players |
| `crates/desktop` | the `catbox-player-desktop` player, built with Slint |
| `crates/mobile` | the core as the Android player sees it, through [UniFFI](https://mozilla.github.io/uniffi-rs/) |
| `android` | the player for Android, in Kotlin with Jetpack Compose |
| `crates/cli` | the `catbox-player` command line tool |
| `crates/fake-catbox` | an in-memory fake catbox, for tests only |

### Android

You need JDK 21, the Android SDK with NDK 29.0.14206865, and these:

```bash
rustup target add aarch64-linux-android x86_64-linux-android
cargo install cargo-ndk --locked
```

Then, in `android`:

```bash
./gradlew installDebug
```

This also builds the core and the Kotlin code that calls it. With `-Pabis=x86_64` it does so for the emulator only, which is faster.

## Trying things out

Please don't test on the real catbox. Start the fake server and pass the address it prints in the `CATBOX_PLAYER_SERVER` variable, along with a `--data-dir` of its own:

```bash
cargo run -p fake-catbox --example serve
```

Debug builds for Android read that address from the file `files/server` in the folder of the app. Let the phone reach your computer with `adb reverse`.

## Before a pull request

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

The tests never contact the real catbox. Never put a real `userhash` or pairing code into code, tests, logs or issues.

## Adding a look

Put a `.conf` file into `crates/look/looks` and add it to the list in `crates/look/src/lib.rs`. [Gold](crates/look/looks/Gold.conf) lists every setting. A picture in the pull request helps.

## Good to know

- An album's contents are read from its web page, because the API has no request for that. Catbox's rules forbid scraping, so it is worth asking the owner for permission. Snapshot storage sits behind the `SnapshotStorage` trait and can be replaced.
- Slint is used under its royalty-free license, so its mention in the "About" window has to stay.

## Releasing

Set the version in `Cargo.toml` and push a tag such as `v0.2.0`. GitHub builds the archives and the [installer](installer/windows.iss) and publishes them as a release, which players then offer as an update.

The Android app is signed with a key that has to stay the same, or phones refuse the update. The workflow takes it from two secrets of the repository: `ANDROID_KEYSTORE`, the keystore in Base64 with a key named `catbox-player`, and `ANDROID_KEYSTORE_PASSWORD`.
