#!/bin/sh
# Builds Kalpa Code for the Mac: Kalpa Code.app and a .dmg to install
# it from, in code/target/mac/. Needs Rust and the Xcode command line
# tools. The app is signed ad hoc: fine on the Mac that built it; another
# Mac needs right-click > Open the first time (or a Developer ID).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
crate=$(dirname "$here")
out="$crate/target/mac"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$crate/Cargo.toml" | head -1)
build=$(git -C "$crate" rev-list --count HEAD 2>/dev/null || echo 1)

echo "==> building $version (release)"
(cd "$crate" && cargo build --release)

app="$out/Kalpa Code.app"
rm -rf "$out" && mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$crate/target/release/kalpa-code" "$app/Contents/MacOS/"
sed -e "s/@VERSION@/$version/" -e "s/@BUILD@/$build/" "$here/Info.plist" > "$app/Contents/Info.plist"
cp -R "$crate/assets" "$app/Contents/Resources/assets"
printf 'APPL????' > "$app/Contents/PkgInfo"

echo "==> icon"
work=$(mktemp -d)
swift "$here/icon.swift" "$work/icon.png"
set_dir="$work/AppIcon.iconset"
mkdir "$set_dir"
for s in 16 32 128 256 512; do
  sips -z $s $s "$work/icon.png" --out "$set_dir/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2))
  sips -z $d $d "$work/icon.png" --out "$set_dir/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$set_dir" -o "$app/Contents/Resources/AppIcon.icns"

echo "==> signing (ad hoc)"
codesign --force --deep --sign - --timestamp=none "$app"
codesign --verify --strict "$app"

echo "==> disk image"
stage="$work/dmg"
mkdir "$stage"
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
dmg="$out/Kalpa-Code-$version.dmg"
hdiutil create -volname "Kalpa Code" -srcfolder "$stage" -ov -format UDZO "$dmg" >/dev/null
# What the app updates itself from: `kalpa publish-code --app`.
ditto -c -k --keepParent "$app" "$out/Kalpa-Code-$version-$(lipo -archs "$app/Contents/MacOS/kalpa-code").zip"
rm -rf "$work"
echo "$dmg"
