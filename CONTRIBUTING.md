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
| `crates/desktop` | the `catbox-player-desktop` player, built with Slint |
| `crates/cli` | the `catbox-player` command line tool |
| `crates/fake-catbox` | an in-memory fake catbox, for tests only |

## Trying things out

Please don't test on the real catbox. Start the fake server and pass the address it prints in the `CATBOX_PLAYER_SERVER` variable, along with a `--data-dir` of its own:

```bash
cargo run -p fake-catbox --example serve
```

## Before a pull request

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

The tests never contact the real catbox. Never put a real `userhash` or pairing code into code, tests, logs or issues.

## Adding a look

Put a `.conf` file into `crates/desktop/looks` and add it to the list in `crates/desktop/src/looks.rs`. [Gold](crates/desktop/looks/Gold.conf) lists every setting. A picture in the pull request helps.

## Good to know

- An album's contents are read from its web page, because the API has no request for that. Catbox's rules forbid scraping, so it is worth asking the owner for permission. Snapshot storage sits behind the `SnapshotStorage` trait and can be replaced.
- Slint is used under its royalty-free license, so its mention in the "About" window has to stay.

## Releasing

Set the version in `Cargo.toml` and push a tag such as `v0.2.0`. GitHub builds the archives and the [installer](installer/windows.iss) and puts them into a draft release. Once that is published, players offer the update.
