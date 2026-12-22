# Guide

Everything the desktop player can do. For a quick start, see the [README](../README.md).

- A track starts playing before it has fully downloaded, and the next two are fetched ahead of time. Downloads are kept on disk, up to 2.5 GB unless you choose another limit in "Settings"; the tracks not played for the longest time go first.
- Formats: MP3, FLAC, Ogg Vorbis, Opus, AAC/M4A, WAV, AIFF.
- Your changes are sent automatically after a few seconds; changes from other devices are checked every 10 minutes.
- Lyrics are shown beside the track list, and the line being sung is lit if the times are known. They come from the music file, from a `.lrc` file next to it at upload, or from a search on [lrclib.net](https://lrclib.net). Lyrics you pick are synced with the library.
- Searching for lyrics sends lrclib.net the words you search for. The player does so by itself, for tracks without lyrics, only if you turn on "Find missing lyrics automatically" in "Settings".
- Tracks can play equally loud, one by one or album by album ("Sound" in the menu). ReplayGain tags are used if there are any; other tracks are measured once they are on disk, and the result is synced with the library. The files themselves are not changed.
- A ten-band equalizer with presets is in the same window. It lowers the overall volume as much as needed for boosted bands not to clip.
- The queue and the position in the track are still there after a restart.
- Closing the window leaves the player near the clock, and the music goes on. Quit from the menu there, or turn off "Keep playing when closed" in "Settings". There you can also have the player start with the computer.
- The mini player stays above other windows: drag it anywhere, and it shows the line being sung.
- "Albums" and "Artists" show covers in a grid. "For you" has lists that make themselves: recently added, not played lately, and most played.
- Drag the tabs at the top to change their order, and right-click one to hide it. The "+" beside them makes a playlist and brings hidden tabs back.
- Choose several tracks with Ctrl, Shift or Ctrl+A to queue, like, sort into playlists or remove them at once. Drag them to change the order of the queue or a playlist, and press Delete to take them out.
- Drop files or folders on the window to upload them.
- "Statistics" shows how long you listened, and to what most, this month, this year and ever. All your devices count together. A track counts as played after half of it, or four minutes.
- Tracks can fade into each other ("Crossfade" in "Sound"). Those that follow each other on an album still play without a gap.
- The full screen shows a big cover and the lyrics. The sleep timer in the menu fades the music out after a while, or stops it after the current track.
- Right-click a playlist to share it: it gets a public page on catbox.moe, and one link is enough for friends to listen. Update the page after changes, or stop sharing, in the same place.
- The current track can be shown in Discord. This is off until you turn it on in "Settings".
- The player asks GitHub once a day whether there is a new version, and installs it when you say so in the menu. That can be turned off in "Settings".
- A right click on a track opens its menu. "Copy link" copies the address of the file on catbox, to send to friends: anyone who has it can listen, without the player.
- Keys: Space to pause, ←/→ to seek, Ctrl+←/→ for previous and next, Ctrl+↑/↓ for volume, Ctrl+F to search, Ctrl+L for lyrics, Ctrl+E for sound, Ctrl+, to customize, Ctrl+M for the mini player, F11 for the full screen, Ctrl+Q to quit, arrows and Enter to select and play. Media keys work too.

## Looks

The whole look is a text file, in the manner of Hyprland's config. Open the editor with Ctrl+, or from the menu. It has a window of its own, beside the player: changes show as you type, and a line with a mistake is reported and skipped.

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

- Colors, gradients, transparency, blur, wallpaper, fonts, gaps, corners, borders, the places of the player and lyrics, animations and keys can be changed. The [usual look](../crates/desktop/looks/Gold.conf) lists every setting.
- `accent = cover` and `image = cover` take the color and the background from the cover of the current track.
- To share a look, copy its text or save it to a file. A look cannot run programs or open addresses.
- The look in use is `look.conf` in the data folder (`%APPDATA%\catbox-player` on Windows, `~/.local/share/catbox-player` on Linux), and can be edited there as well. Your own looks and wallpapers go to the `looks` folder next to it.
- Windows can be see-through, or made of acrylic or mica, whatever the look: choose it above the text of the look. Acrylic and mica need Windows 11.

