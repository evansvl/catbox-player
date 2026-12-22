# catbox-player

A music library on [catbox.moe](https://catbox.moe), shared between your PC and phone.

The player for Windows and Linux and the command line tool are ready. An Android app will be built on the same core.

| Crate | What's inside |
|---|---|
| `crates/core` | catbox API, database, sync, encryption, downloading tracks to disk |
| `crates/audio` | audio engine: gapless playback, high-quality resampling |
| `crates/desktop` | the `catbox-player-desktop` player, built with Slint |
| `crates/cli` | the `catbox-player` command line tool |
| `crates/fake-catbox` | an in-memory fake catbox, for tests only |

## Desktop player

Ready-made builds are in the artifacts of the latest [CI](https://github.com/evansvl/catbox-player/actions) run. To build it yourself, you need Rust, CMake and a C++ compiler (Visual Studio Build Tools on Windows); on Linux, also install `libasound2-dev` and `libfontconfig-dev`:

```bash
cargo run --release -p catbox-desktop
```

On first launch, enter your `userhash` to create a library, or a code from another device to join an existing one.

- A track starts playing before it has fully downloaded, and the next two are fetched ahead of time. Downloads are kept on disk, up to 5 GB.
- Formats: MP3, FLAC, Ogg Vorbis, Opus, AAC/M4A, WAV, AIFF.
- Your changes are sent automatically after a few seconds; changes from other devices are checked every 10 minutes.
- Lyrics are shown beside the track list, and the line being sung is lit if the times are known. They come from the music file, from a `.lrc` file next to it at upload, or from a search on [lrclib.net](https://lrclib.net). Lyrics you pick are synced with the library.
- Searching for lyrics sends lrclib.net the words you search for. The player does so by itself, for tracks without lyrics, only if you turn on "Find missing lyrics automatically".
- Tracks can play equally loud, one by one or album by album ("Sound…" in the menu). ReplayGain tags are used if there are any; other tracks are measured once they are on disk, and the result is synced with the library. The files themselves are not changed.
- A ten-band equalizer with presets is in the same window. It lowers the overall volume as much as needed for boosted bands not to clip.
- The queue and the position in the track are still there after a restart.
- Keys: Space to pause, ←/→ to seek, Ctrl+←/→ for previous and next, Ctrl+↑/↓ for volume, Ctrl+F to search, Ctrl+L for lyrics, Ctrl+E for sound, Ctrl+, to customize, arrows and Enter to select and play. Media keys work too.

### Looks

The whole look is a text file, in the manner of Hyprland's config. Open the editor with Ctrl+, or from the menu: changes show as you type, and a line with a mistake is reported and skipped.

```ini
$pink = #ff4fa3

colors {
    accent = $pink
    border = #38e1ff $pink 45deg
    panel = rgba(100f1ccc)
}

wallpaper {
    image = cover
}

shape {
    gap = 12
    rounding = 12
    border-width = 2
}

bind = CTRL SHIFT, S, shuffle
```

- Colors, gradients, transparency, blur, wallpaper, fonts, gaps, corners, borders, the places of the player and lyrics, animations and keys can be changed. The [usual look](crates/desktop/looks/Gold.conf) lists every setting.
- `accent = cover` and `image = cover` take the color and the background from the cover of the current track.
- To share a look, copy its text or save it to a file. A look cannot run programs or open addresses.
- The look in use is `look.conf` in the data folder (`%APPDATA%\catbox-player` on Windows, `~/.local/share/catbox-player` on Linux), and can be edited there as well. Your own looks and wallpapers go to the `looks` folder next to it.
- Blur behind the window needs Windows 11.

## Command line tool

```bash
cargo install --path crates/cli
```

On the first device (your `userhash` is on the Manage Account page; the tool asks for it, so don't pass it as an argument):

```bash
catbox-player init
catbox-player upload ~/Music
catbox-player sync
catbox-player pair
```

On the second, pasting the code printed by `pair`:

```bash
catbox-player join
catbox-player list
```

For the other commands, see `catbox-player --help`.

## How sync works

The catbox API cannot list an account's files, so the library is kept in a separate album.

- Each device keeps one file of its own in the album: an encrypted snapshot of the whole library.
- After a change, it adds a new snapshot and only then removes its old one. It never touches other devices' snapshots, so syncing at the same time is safe.
- After reading the other snapshots, a device merges them into its own database. For each track, like and playlist, the later change wins. A playlist counts as a single record: if it was edited on two devices before they synced, the later version is kept.

Snapshots are compressed and encrypted with XChaCha20-Poly1305, using a key derived from the `userhash` with HKDF-SHA256.

## Good to know

- **The `pair` code is as good as a password.** It contains the `userhash`, which can be used to delete every file in the account. The player keeps it in the system keyring or, if there is none, in the `account` file, as the command line tool does. On Linux, only your user can read that file.
- **The tracks themselves are not encrypted.** Anyone with a link can download them.
- **Keep your originals.** Catbox does not guarantee storage and removes files after copyright complaints.
- **The album's contents are read from its web page**, because the API has no request for that. Catbox's rules forbid scraping, so it is worth asking the owner for permission. Snapshot storage sits behind the `SnapshotStorage` trait and can be replaced.
- Catbox limits: 200 MB per file, 500 files per album.

## Development

```bash
cargo test --workspace
```

The tests never contact the real catbox. To try the apps without it, start the fake server and pass the address it prints in the `CATBOX_PLAYER_SERVER` variable:

```bash
cargo run -p fake-catbox --example serve
```

## License

[GNU General Public License, version 3](LICENSE).
