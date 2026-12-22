#!/usr/bin/env bash
# Makes the packages for Linux from the programs in target/release:
#   installer/linux/package.sh 0.2.0
# They go to target/installer. Needs curl and squashfs-tools.
set -euo pipefail
export VERSION=${1:?Pass the version}
cd "$(dirname "$0")/../.."
out=$PWD/target/installer
tools=$(mktemp -d)
trap 'rm -rf "$tools"' EXIT
mkdir -p "$out"

get() { # address, SHA-256, file
    curl -sfL --retry 3 -o "$tools/$3" "$1"
    echo "$2  $tools/$3" | sha256sum --check --quiet
}
get https://github.com/goreleaser/nfpm/releases/download/v2.49.2/nfpm_2.49.2_Linux_x86_64.tar.gz \
    494554fc9105c0bcea5c5e8e6cb9b4ac155ff5b22f27501c9e9e8d8803ca1c15 nfpm.tar.gz
get https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64 \
    2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d runtime

tar -C target/release -czf "$out/catbox-player-linux-x64.tar.gz" catbox-player catbox-player-desktop

tar -C "$tools" -xzf "$tools/nfpm.tar.gz" nfpm
for kind in deb:deb rpm:rpm archlinux:pkg.tar.zst; do
    "$tools/nfpm" package --config installer/linux/nfpm.yaml \
        --packager "${kind%%:*}" --target "$out/catbox-player-linux-x64.${kind#*:}"
done

# An AppImage is a small program that opens the compressed folder after it.
app=$tools/app
install -D target/release/catbox-player-desktop "$app/usr/bin/catbox-player-desktop"
install -Dm644 installer/linux/catbox-player.desktop "$app/catbox-player.desktop"
install -Dm644 crates/desktop/ui/icon.png "$app/catbox-player.png"
install -Dm644 LICENSE "$app/LICENSE"
ln -s catbox-player.png "$app/.DirIcon"
ln -s usr/bin/catbox-player-desktop "$app/AppRun"
mksquashfs "$app" "$tools/folder" -root-owned -noappend -comp zstd -quiet -no-progress
cat "$tools/runtime" "$tools/folder" > "$out/catbox-player-linux-x64.AppImage"
chmod +x "$out/catbox-player-linux-x64.AppImage"
ls -l "$out"
