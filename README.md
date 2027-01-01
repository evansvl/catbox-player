<div align="center">

<img src="crates/desktop/ui/icon.png" width="128" alt="">

# Catbox Player

**Your music on [catbox.moe](https://catbox.moe), in a player that is nice to use.**

Upload your songs once and listen on every computer and Android phone,<br>with playlists, lyrics and looks of your own.

[![Latest version](https://img.shields.io/github/v/release/evansvl/catbox-player?label=version&color=f5a83d&labelColor=1f1a38)](https://github.com/evansvl/catbox-player/releases/latest) [![Windows, Linux and Android](https://img.shields.io/badge/for-Windows%20%7C%20Linux%20%7C%20Android-f5a83d?labelColor=1f1a38)](#download) [![License: GPL 3.0](https://img.shields.io/badge/license-GPL--3.0-f5a83d?labelColor=1f1a38)](LICENSE)

[**Download**](#download) · [Guide](https://github.com/evansvl/catbox-player/wiki/Guide) · [Looks](#looks) · [Report a problem](https://github.com/evansvl/catbox-player/issues/new/choose)

<img src="docs/images/hero.webp" alt="Albums as a grid of covers on a computer, and a song playing on a phone">

</div>

## What it does

- **Plays right away.** A track starts before it has fully downloaded, and what you played stays on disk for when you are offline.
- **Brings music in** from YouTube, SoundCloud, Bandcamp and [many other sites](https://github.com/evansvl/catbox-player/wiki/Importing-music), by a link or a search, and through a proxy where YouTube is blocked.
- **Keeps devices in step.** Likes, playlists, lyrics and statistics are the same everywhere, and encrypted on the way.
- **Shows lyrics**, line by line, from the file or found online.
- **Looks how you want.** Pick one of the ready looks or write your own.
- **Sounds how you want.** Equalizer, equal loudness, crossfade, and albums without gaps.
- **Shares.** Send friends one link to a track or a whole playlist. They don't need the player.
- **Remembers** what you listened to this month, this year and ever.
- **And the small things:** mini player, full screen, sleep timer, media keys, playing on from the tray, Discord status if you want it.

MP3, FLAC, Ogg Vorbis, Opus, AAC/M4A, WAV and AIFF all play. On Android, all but AIFF do.

## Download

| | Get this | Needs |
|---|---|---|
| **Windows** | [**Installer**](https://github.com/evansvl/catbox-player/releases/latest/download/catbox-player-setup.exe) or [zip](https://github.com/evansvl/catbox-player/releases/latest/download/catbox-player-windows-x64.zip) | Windows 10 or 11, 64-bit |
| **Linux** | [**Package or AppImage**](#linux) | A 64-bit Intel or AMD processor |
| **Android** | [**APK**](https://github.com/evansvl/catbox-player/releases/latest/download/catbox-player-android.apk) | Android 8 or newer, a 64-bit phone |

Everything is also on the [releases](https://github.com/evansvl/catbox-player/releases/latest) page. The player tells you when there is a new version.

## Get started

1. **Make an account** on [catbox.moe](https://catbox.moe), if you have none, and copy the `userhash` from its Manage Account page.
2. **Paste it** into the player on your computer and drop your music on the window. That's it.
3. **Add your [phone](#on-your-phone)** or another computer: choose "Connect a device" in the menu, then scan or enter the code there.

> [!NOTE]
> The installer is not signed, so Windows may warn that it does not know it. Choose "More info", then "Run anyway".

> [!IMPORTANT]
> Your `userhash` and the code for another device are as good as a password. Don't show them to anyone.

### Linux

| System | File | How to install |
|---|---|---|
| Debian 12, Ubuntu 22.04, Mint 21 or newer | [`.deb`](https://github.com/evansvl/catbox-player/releases/latest/download/catbox-player-linux-x64.deb) | `sudo apt install ./catbox-player-linux-x64.deb` |
| Fedora | [`.rpm`](https://github.com/evansvl/catbox-player/releases/latest/download/catbox-player-linux-x64.rpm) | `sudo dnf install ./catbox-player-linux-x64.rpm` |
| openSUSE Tumbleweed | [`.rpm`](https://github.com/evansvl/catbox-player/releases/latest/download/catbox-player-linux-x64.rpm) | `sudo zypper install --allow-unsigned-rpm ./catbox-player-linux-x64.rpm` |
| Arch, Manjaro | [`.pkg.tar.zst`](https://github.com/evansvl/catbox-player/releases/latest/download/catbox-player-linux-x64.pkg.tar.zst) | `sudo pacman -U catbox-player-linux-x64.pkg.tar.zst` |
| Others | [`.AppImage`](https://github.com/evansvl/catbox-player/releases/latest/download/catbox-player-linux-x64.AppImage) | `chmod +x catbox-player-linux-x64.AppImage`, then open it |

The packages also bring the [command line tool](https://github.com/evansvl/catbox-player/wiki/Command-line-tool).

## On your phone

<div align="center"><img src="docs/images/phones.webp" alt="The Android app: home with mixes, a song playing, albums and listening statistics"></div>

The Android app has the same library as your computer, with your likes, playlists, lyrics and statistics.

- **A home of your own.** What you added, what you keep coming back to, what you forgot, and mixes that are new every day.
- **Plays in the background**, with controls on the lock screen and on your headphones.
- **Adds music** that is on the phone: choose files with the plus, or share them to the player from another app.
- **Brings music in** by a link or a search on YouTube and SoundCloud. Links to tracks and playlists can also be shared to the player from other apps.
- **Shares** tracks and playlists with friends, as a link.
- **Keeps your library tidy.** Edit details, find lyrics, remove songs, and choose several at once.
- **Looks and sounds how you want.** The looks of the computer, an editor for your own, an equalizer, equal loudness and crossfade.
- **Works offline.** What you played stays on the phone, and you can download single playlists or keep all your music there.
- **Fits in.** With themed icons turned on, Android 13 and newer give the icon the colors of your wallpaper.

The mini player, the see-through window and the Discord status are only on the computer.

### Install on Android

1. Open the [APK](https://github.com/evansvl/catbox-player/releases/latest/download/catbox-player-android.apk) on the phone, and allow your browser to install apps when it asks.
2. On your computer, choose "Connect a device" in the menu of the player.
3. Scan the code with the phone.

## Looks

| Liquid Glass | Tokyo Night |
|:---:|:---:|
| ![Liquid Glass](docs/images/look-liquid-glass.jpg) | ![Tokyo Night](docs/images/look-tokyo-night.jpg) |
| **Latte** | **Rosé Pine** |
| ![Latte](docs/images/look-latte.jpg) | ![Rosé Pine](docs/images/look-rose-pine.jpg) |

There are also Gold, Catppuccin, Dracula, Gruvbox, Nord and more. Every look is a small text file that you can [change and share](https://github.com/evansvl/catbox-player/wiki/Looks).

## More pictures

![The full screen with a big cover and lyrics](docs/images/full-screen.jpg)

| Lyrics beside the list | Search |
|:---:|:---:|
| ![The track list with lyrics beside it](docs/images/lyrics.jpg) | ![Searching the library](docs/images/search.jpg) |

<div align="center"><img src="docs/images/mini.jpg" alt="The mini player"><br>The mini player stays above other windows.</div>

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

There is an app for [Android](#on-your-phone). There is none for iPhones.
</details>

## Learn more

The [wiki](https://github.com/evansvl/catbox-player/wiki) covers everything the player can do, keys, looks, the command line tool and how sync works. To build the player or help with it, see [Contributing](CONTRIBUTING.md).

The player is made with Rust and [Slint](https://slint.dev). It is not affiliated with catbox.moe.

## License

[GNU General Public License, version 3](LICENSE)
