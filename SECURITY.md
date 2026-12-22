# Security

Please don't report security problems in public issues. Use [Report a vulnerability](https://github.com/evansvl/catbox-player/security/advisories/new) instead: only the maintainer sees it.

Say what goes wrong, how to repeat it, and which version you have. **Leave out your `userhash` and pairing codes**: whoever has one can delete every file in the account.

Only the latest release gets fixes.

## Where secrets are kept

The `userhash` is in the system keyring or, if there is none, in the `account` file of the data folder, as the command line tool keeps it. On Linux, only your user can read that file. The library on catbox is encrypted with a key derived from the `userhash`. The tracks are not encrypted.
