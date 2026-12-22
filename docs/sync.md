# How sync works

The catbox API cannot list an account's files, so the library is kept in a separate album.

- Each device keeps one file of its own in the album: an encrypted snapshot of the whole library.
- After a change, it adds a new snapshot and only then removes its old one. It never touches other devices' snapshots, so syncing at the same time is safe.
- After reading the other snapshots, a device merges them into its own database. For each track, like and playlist, the later change wins. A playlist counts as a single record: if it was edited on two devices before they synced, the later version is kept.
- Listening is counted in a record per device and month, and the totals are sums, so nothing is lost when two devices play at once.

Snapshots are compressed and encrypted with XChaCha20-Poly1305, using a key derived from the `userhash` with HKDF-SHA256.

