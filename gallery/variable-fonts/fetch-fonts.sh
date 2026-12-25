#!/bin/sh
# Downloads Roboto Flex, Recursive and Fraunces (SIL Open Font License) to `fonts` next to this
# script, where the `@font-face` rules of the document find them. They are the Latin subsets with
# all axes that Fontsource publishes, in fixed versions: the cover is computed for these files.
set -eu
dest="${1:-$(cd "$(dirname "$0")" && pwd)/fonts}"
base=https://cdn.jsdelivr.net/npm/@fontsource-variable
mkdir -p "$dest"
curl -fsSL -o "$dest/RobotoFlex.woff2" "$base/roboto-flex@5.3.2/files/roboto-flex-latin-full-normal.woff2"
curl -fsSL -o "$dest/Recursive.woff2" "$base/recursive@5.3.1/files/recursive-latin-full-normal.woff2"
curl -fsSL -o "$dest/Fraunces.woff2" "$base/fraunces@5.3.2/files/fraunces-latin-full-normal.woff2"
curl -fsSL -o "$dest/Fraunces-Italic.woff2" "$base/fraunces@5.3.2/files/fraunces-latin-full-italic.woff2"
curl -fsSL -o "$dest/OFL-RobotoFlex.txt" "$base/roboto-flex@5.3.2/LICENSE"
curl -fsSL -o "$dest/OFL-Recursive.txt" "$base/recursive@5.3.1/LICENSE"
curl -fsSL -o "$dest/OFL-Fraunces.txt" "$base/fraunces@5.3.2/LICENSE"
echo "downloaded $(ls "$dest" | wc -l) files to $dest"
