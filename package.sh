#!/bin/sh
# Builds .deb, .rpm, Arch, AppImage and tar.gz packages into dist/
set -eu
cd "$(dirname "$0")"

IMAGE=docker.io/library/rust:bookworm
NFPM_URL=https://github.com/goreleaser/nfpm/releases/download/v2.41.3/nfpm_2.41.3_Linux_x86_64.tar.gz
NFPM_SHA=22aa6d3bc2ec239d62d3d190bcb036a47f2b24e0c3c6edfccebb6a55fbb2078e
APPIMAGE_URL=https://github.com/AppImage/appimagetool/releases/download/1.9.0/appimagetool-x86_64.AppImage
APPIMAGE_SHA=46fdd785094c7f6e545b61afcfb0f3d98d8eab243f644b4b17698c01d06083d1

# Runs this script again inside an older distro, so the packages work on more systems
run_in_container() {
    engine=$(command -v podman || command -v docker) || {
        echo "Please install podman or docker"
        exit 1
    }
    exec "$engine" run --rm -v "$PWD":/app:Z -w /app -e IN_CONTAINER=1 "$IMAGE" sh package.sh
}

# Downloads a file and verifies its checksum
fetch() {
    curl -fsSL -o "$2" "$1"
    echo "$3  $2" | sha256sum -c -
}

[ "${IN_CONTAINER:-}" = 1 ] || run_in_container

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
export VERSION

CARGO_TARGET_DIR=target/package cargo build --release --locked

rm -rf dist
mkdir -p dist/tools dist/root/usr/bin dist/root/usr/share/applications \
    dist/root/usr/share/icons/hicolor/scalable/apps
install -m 755 target/package/release/kernel-hero dist/root/usr/bin/
cp packaging/kernel-hero.desktop dist/root/usr/share/applications/
cp packaging/kernel-hero.svg dist/root/usr/share/icons/hicolor/scalable/apps/

# deb, rpm and Arch
fetch "$NFPM_URL" dist/tools/nfpm.tar.gz "$NFPM_SHA"
tar -xzf dist/tools/nfpm.tar.gz -C dist/tools nfpm
for format in deb rpm archlinux; do
    dist/tools/nfpm package -f packaging/nfpm.yaml -p "$format" -t dist/
done

# tar.gz
tar -czf "dist/kernel-hero-$VERSION-x86_64.tar.gz" -C dist/root usr

# AppImage
fetch "$APPIMAGE_URL" dist/tools/appimagetool "$APPIMAGE_SHA"
chmod +x dist/tools/appimagetool
cp -r dist/root dist/AppDir
cp packaging/kernel-hero.desktop packaging/kernel-hero.svg dist/AppDir/
install -m 755 packaging/AppRun dist/AppDir/AppRun
ARCH=x86_64 dist/tools/appimagetool --appimage-extract-and-run \
    dist/AppDir "dist/Kernel_Hero-$VERSION-x86_64.AppImage"

rm -rf dist/tools dist/root dist/AppDir
echo "Packages are in $(pwd)/dist"
