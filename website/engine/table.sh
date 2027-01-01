#!/bin/zsh
# The app's own pictures of the DUB FX table, at the size the page shows them.
# Needs ImageMagick. tools/rig-art draws the originals.
set -e
cd ${0:A:h}
from=$PWD/../../apple/Dub/Resources/Rig
to=$PWD/../table
mkdir -p $to
for f in $from/*.webp; do
  n=${f:t}
  case $n in
    # Where the sound comes from is the tune here, so its knob stays put.
    selector*|hot[12]*) continue ;;
    table.webp) q=80 ;;
    *) q=74 ;;
  esac
  magick $f -resize 77% -quality $q -define webp:method=6 -define webp:alpha-quality=80 $to/$n &
  while (( $(jobs -r | wc -l) >= 6 )); do sleep 0.02; done
done
wait
cp $from/rig.json $to/table.json
