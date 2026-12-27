#!/bin/sh
# Downloads Kalpa's UI fonts into tools/shell-preview/fonts, checked against
# the same SHA-256 sums as their recipes (recipes/graphics/font-*).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
dest="$here/fonts"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$dest"

fetch() { # recipe, then the zip members to keep
    name=$1
    shift
    r="$root/recipes/graphics/$name/recipe.toml"
    version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' "$r" | head -1)
    url=$(sed -n 's/^url *= *"\(.*\.zip\)"/\1/p' "$r" | head -1 | sed "s/\${version}/$version/g")
    sum=$(grep -A1 "\.zip\"" "$r" | sed -n 's/^sha256 *= *"\(.*\)"/\1/p' | head -1)
    curl -sSfL -o "$tmp/$name.zip" "$url"
    echo "$sum  $tmp/$name.zip" | shasum -a 256 -c - >/dev/null
    for m in "$@"; do
        unzip -qjo "$tmp/$name.zip" "$m" -d "$dest"
    done
}

fetch font-geist "geist-font/Geist/variable/Geist\\[wght\\].ttf" "geist-font/GeistMono/variable/GeistMono\\[wght\\].ttf"
fetch font-inter "InterVariable.ttf"
fetch font-fraunces "UnderCaseType_Fraunces_1.000/Fonts - Desktop/Fraunces\\[SOFT,WONK,opsz,wght\\].ttf"
fetch font-jetbrains-mono "fonts/ttf/JetBrainsMono-Regular.ttf" "fonts/ttf/JetBrainsMono-Medium.ttf" "fonts/ttf/JetBrainsMono-Bold.ttf"
fetch font-noto-devanagari "NotoSansDevanagari/unhinted/ttf/NotoSansDevanagari-Regular.ttf" "NotoSansDevanagari/unhinted/ttf/NotoSansDevanagari-Bold.ttf"
ls "$dest"
