<div align="center">

<img src="crates/desktop/ui/icon.png" width="128" alt="">

# Catbox Player

**Your music on [catbox.moe](https://catbox.moe), in a player that is nice to use.**

Upload your songs once and listen on every computer and Android phone, with playlists, lyrics and looks of your own.

[**Download**](https://github.com/evansvl/catbox-player/releases/latest) · [Guide](https://github.com/evansvl/catbox-player/wiki/Guide) · [Report a problem](https://github.com/evansvl/catbox-player/issues/new/choose)

![Albums as a grid of covers](docs/images/main.jpg)

</div>

## What it does

- **Plays right away.** A track starts before it has fully downloaded, and what you played stays on disk for when you are offline.
- **Brings music in** from YouTube, SoundCloud, Bandcamp and [many other sites](https://github.com/evansvl/catbox-player/wiki/Importing-music), by a link or a search.
- **Keeps devices in step.** Likes, playlists, lyrics and statistics are the same everywhere, and encrypted on the way.
- **Shows lyrics**, line by line, from the file or found online.
- **Looks how you want.** Pick one of the ready looks or write your own.
- **Sounds how you want.** Equalizer, equal loudness, crossfade, and albums without gaps.
- **Shares.** Send friends one link to a track or a whole playlist. They don't need the player.
- **Remembers** what you listened to this month, this year and ever.
- **And the small things:** mini player, full screen, sleep timer, media keys, playing on from the tray, Discord status if you want it.

MP3, FLAC, Ogg Vorbis, Opus, AAC/M4A, WAV and AIFF all play. On Android, all but AIFF do.

## Get started

1. **Download** the player from the [releases](https://github.com/evansvl/catbox-player/releases/latest) page. On Windows, take `catbox-player-setup.exe`; for Linux, see [below](#linux).
2. **Make an account** on [catbox.moe](https://catbox.moe), if you have none, and copy the `userhash` from its Manage Account page.
3. **Paste it** into the player and drop your music on the window. That's it.

For another computer or your [phone](#android), choose "Connect a device" in the menu and enter the code there.

> [!NOTE]
> The installer is not signed, so Windows may warn that it does not know it. Choose "More info", then "Run anyway".

> [!IMPORTANT]
> Your `userhash` and the code for another device are as good as a password. Don't show them to anyone.

### Linux

| System | File | How to install |
|---|---|---|
| Debian 12, Ubuntu 22.04, Mint 21 or newer | `.deb` | `sudo apt install ./catbox-player-linux-x64.deb` |
| Fedora | `.rpm` | `sudo dnf install ./catbox-player-linux-x64.rpm` |
| openSUSE Tumbleweed | `.rpm` | `sudo zypper install --allow-unsigned-rpm ./catbox-player-linux-x64.rpm` |
| Arch, Manjaro | `.pkg.tar.zst` | `sudo pacman -U catbox-player-linux-x64.pkg.tar.zst` |
| Others | `.AppImage` | `chmod +x catbox-player-linux-x64.AppImage`, then open it |

They need a 64-bit Intel or AMD processor. The packages also bring the [command line tool](https://github.com/evansvl/catbox-player/wiki/Command-line-tool).

### Android

You need Android 8 or newer on a 64-bit phone, which nearly all are.

1. Open `catbox-player-android.apk` from the [releases](https://github.com/evansvl/catbox-player/releases/latest) page on the phone, and allow your browser to install apps when it asks.
2. On your computer, choose "Connect a device" in the menu of the player.
3. Scan the code with the phone.

The phone has your library, likes, playlists, lyrics and statistics, plays in the background and keeps what you played for when you are offline. Adding music, looks and the equalizer are only on the computer for now.

## Looks

| Liquid Glass | Tokyo Night |
|:---:|:---:|
| ![Liquid Glass](docs/images/look-liquid-glass.jpg) | ![Tokyo Night](docs/images/look-tokyo-night.jpg) |
| **Latte** | **Rosé Pine** |
| ![Latte](docs/images/look-latte.jpg) | ![Rosé Pine](docs/images/look-rose-pine.jpg) |

There are also Gold, Catppuccin, Dracula, Gruvbox, Nord and more. Every look is a small text file that you can [change and share](https://github.com/evansvl/catbox-player/wiki/Looks).

## More pictures

![The full screen with a big cover and lyrics](docs/images/full-screen.jpg)

![The track list with lyrics beside it](docs/images/lyrics.jpg)

![Searching the library](docs/images/search.jpg)

<div align="center"><img src="docs/images/mini.jpg" alt="The mini player"></div>

## Questions

<details>
<summary><b>Can others see my music?</b></summary>

Your library (what you have, like and play) is encrypted. The tracks themselves are ordinary catbox files: anyone who has the link to one can download it.
</details>

<details>
<summary><b>Is it safe to delete my own copies?</b></summary>

No, keep them. Catbox does not promise to store files forever, and removes them after copyright complaints.
</details>

<details>
<summary><b>What does the player send, and where?</b></summary>

- To catbox.moe: your tracks and the encrypted library.
- To lrclib.net: the title and artist when you search for lyrics. It does so by itself only if you turn that on.
- To GitHub: a question every hour whether there is a new version. You can turn it off.
- To Discord: the current track, only if you turn that on. Its cover is then uploaded to your catbox account, where anyone with the link can see it, as Discord only shows pictures from the internet. Discord gets it through [wsrv.nl](https://wsrv.nl), a public image cache, because it often fails to load pictures from catbox itself.
</details>

<details>
<summary><b>Are there limits?</b></summary>

Catbox takes files of up to 200 MB, and a shared playlist can have up to 500 tracks.
</details>

<details>
<summary><b>What about phones?</b></summary>

There is an app for [Android](#android), on the same core. There is none for iPhones.
</details>

## Learn more

The [wiki](https://github.com/evansvl/catbox-player/wiki) covers everything the player can do, keys, looks, the command line tool and how sync works. To build the player or help with it, see [Contributing](CONTRIBUTING.md).

The player is made with Rust and [Slint](https://slint.dev). It is not affiliated with catbox.moe.

## License

[GNU General Public License, version 3](LICENSE)
