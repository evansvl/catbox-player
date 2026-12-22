# Command line tool

The `catbox-player` command works with the same library as the player. It is in the archives on the [releases](https://github.com/evansvl/catbox-player/releases) page.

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

