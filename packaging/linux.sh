#!/usr/bin/env bash
# Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Puts the binaries built for <target> in an AppImage and a deb, signed when IS_SIGNED is true.
# Called by package.sh. The Tauri bundler would add GTK and WebKit to both, which Atlas does not use.

set -euo pipefail

target=${1:?usage: linux.sh <target> <binary> <daemon>}
binary=${2:?}
daemon=${3:?}

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
crate="$root/crates/atlas-desktop"
built="$root/crates/target/$target/release"

# Version 1.9.1 of appimagetool and version 20251108 of the runtime it puts before the files.
case "$target" in
  x86_64-*)
    machine=x86_64
    deb_arch=amd64
    image_arch=amd64
    tool_sum=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
    runtime_sum=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
    ;;
  aarch64-*)
    machine=aarch64
    deb_arch=arm64
    image_arch=aarch64
    tool_sum=f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158
    runtime_sum=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444
    ;;
  *)
    echo "no Linux package for $target" >&2
    exit 1
    ;;
esac

# The AppImage carries these, which a desktop may lack. Every other library must be in HOST_LIBS:
# those any desktop has, and that would break if they came from elsewhere.
BUNDLED_LIBS=(libxkbcommon.so.0 libxkbcommon-x11.so.0 libxcb-xkb.so.1)
HOST_LIBS=(
  ld-linux-x86-64.so.2 ld-linux-aarch64.so.1 libc.so.6 libm.so.6 libdl.so.2 libpthread.so.0 librt.so.1
  libgcc_s.so.1 libstdc++.so.6 libfontconfig.so.1 libfreetype.so.6 libxcb.so.1
)
DEB_DEPENDS="git, libc6 (>= 2.35), libgcc-s1, libfontconfig1, libfreetype6, libxcb1, libxkbcommon0, libxkbcommon-x11-0"
# The window is drawn through Vulkan, or OpenGL without it.
DEB_RECOMMENDS="libnotify-bin, libvulkan1, mesa-vulkan-drivers, libegl1"

if [ "$binary" = atlas-beta ]; then
  product="Atlas (Beta)"
  package=atlas-beta
  icons="$crate/icons-beta"
else
  product="Atlas"
  package=atlas
  icons="$crate/icons"
fi
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/crates/Cargo.toml" | head -1)
summary=$(jq -r .bundle.shortDescription "$crate/tauri.conf.json")
description=$(jq -r .bundle.longDescription "$crate/tauri.conf.json")

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Writes the files both packages hold in the folder $1, for the kind of package $2: the updater
# reads it in the binary, at the place the Tauri bundler writes it.
stage() {
  local folder=$1 kind=$2 mark=__TAURI_BUNDLE_TYPE_VAR_
  install -Dm755 "$built/$binary" "$folder/usr/bin/$binary"
  install -Dm755 "$built/atlas-daemon" "$folder/usr/bin/$daemon"
  if [ "$(LC_ALL=C grep -aoc "${mark}UNK" "$folder/usr/bin/$binary")" != 1 ]; then
    echo "the mark of the kind of package is not once in $binary" >&2
    exit 1
  fi
  LC_ALL=C sed -i "s/${mark}UNK/${mark}${kind}/" "$folder/usr/bin/$binary"

  local hicolor="$folder/usr/share/icons/hicolor"
  install -Dm644 "$icons/32x32.png" "$hicolor/32x32/apps/$binary.png"
  install -Dm644 "$icons/128x128.png" "$hicolor/128x128/apps/$binary.png"
  install -Dm644 "$icons/128x128@2x.png" "$hicolor/256x256@2/apps/$binary.png"
  install -Dm644 "$icons/icon.png" "$hicolor/512x512/apps/$binary.png"
  mkdir -p "$folder/usr/share/applications"
  cat > "$folder/usr/share/applications/$product.desktop" << EOF
[Desktop Entry]
Categories=Development;
Comment=$summary
Exec=$binary
StartupWMClass=$binary
Icon=$binary
Name=$product
Terminal=false
Type=Application
EOF
}

sign() {
  if [ "${IS_SIGNED:-false}" = true ]; then "$TAURI" signer sign --app-version "$version" "$1" > /dev/null; fi
}

fetch() {
  curl -fsSL --retry 3 -o "$3" "$1"
  echo "$2  $3" | sha256sum --check --quiet
}

build_deb() {
  local folder="$work/deb" output="$built/bundle/deb"
  stage "$folder" DEB
  mkdir -p "$folder/DEBIAN" "$output"
  (cd "$folder" && find usr -type f -exec md5sum {} + > DEBIAN/md5sums)
  cat > "$folder/DEBIAN/control" << EOF
Package: $package
Version: $version
Architecture: $deb_arch
Installed-Size: $(du -sk "$folder/usr" | cut -f1)
Maintainer: Benjamin Bonneton
Priority: optional
Depends: $DEB_DEPENDS
Recommends: $DEB_RECOMMENDS
Description: $summary
 $description
EOF
  local file="$output/${product}_${version}_$deb_arch.deb"
  # xz: the dpkg of Debian 11 cannot read the zstd that Ubuntu writes by default.
  dpkg-deb --root-owner-group -Zxz --build "$folder" "$file"
  sign "$file"
}

build_appimage() {
  local folder="$work/image" output="$built/bundle/appimage" library path
  stage "$folder" APP
  mkdir -p "$folder/usr/lib" "$output"
  for library in "${BUNDLED_LIBS[@]}"; do
    path=$(ldconfig -p | awk -v name="$library" '$1 == name { print $NF; exit }')
    install -m644 "${path:?$library is not installed}" "$folder/usr/lib/$library"
    patchelf --set-rpath "\$ORIGIN" "$folder/usr/lib/$library"
  done
  # A path in the binary rather than LD_LIBRARY_PATH, which the daemon, git and Claude Code would
  # inherit: they would then load the libraries of the AppImage in place of their own.
  patchelf --set-rpath "\$ORIGIN/../lib" "$folder/usr/bin/$binary"
  local known=" ${BUNDLED_LIBS[*]} ${HOST_LIBS[*]} "
  for path in "$folder"/usr/bin/* "$folder"/usr/lib/*; do
    for library in $(patchelf --print-needed "$path"); do
      if [[ "$known" != *" $library "* ]]; then
        echo "$(basename "$path") needs $library: bundle it, or list it as a library of the host" >&2
        exit 1
      fi
    done
  done

  ln -s "usr/bin/$binary" "$folder/AppRun"
  ln -s "usr/share/applications/$product.desktop" "$folder/$product.desktop"
  cp "$icons/icon.png" "$folder/$binary.png"
  ln -s "$binary.png" "$folder/.DirIcon"
  # mktemp makes a folder only its owner reads, and the image would keep that.
  chmod 755 "$folder"

  fetch "https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-$machine.AppImage" \
    "$tool_sum" "$work/appimagetool"
  fetch "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-$machine" \
    "$runtime_sum" "$work/runtime"
  chmod +x "$work/appimagetool"
  local file="$output/${product}_${version}_$image_arch.AppImage"
  # A build machine may have no FUSE: the tool unpacks itself instead of being mounted.
  ARCH=$machine APPIMAGE_EXTRACT_AND_RUN=1 \
    "$work/appimagetool" --no-appstream --runtime-file "$work/runtime" "$folder" "$file"
  sign "$file"
}

build_deb
build_appimage
