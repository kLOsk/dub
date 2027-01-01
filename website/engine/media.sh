#!/bin/zsh
# Makes everything the page plays: the tune, its version, and the samples off
# the app's own pads (apple/Dub/Resources/Samples). Needs ffmpeg.
set -e
cd ${0:A:h}
site=$PWD/..
make=$PWD/../../target/site-media
mkdir -p $make $site/samples
cargo build -q --release --examples --target-dir $make/cargo
cd $make
bin=$make/cargo/release/examples
$bin/riddim & $bin/riddim version & wait
for t in riddim version; do
  ffmpeg -v error -y -stream_loop 1 -i $t.wav -t 55.1 -c:a aac -b:a 112k -movflags +faststart $site/$t.m4a &
  cp $t.peaks $site/$t.peaks
done
raw=()
i=0
for s in Ahh Fresh "Ah Yeah" Bass "Siren Stab" "Siren Dive" "Snare Fat Thunder" "Laser Dub"; do
  from="$site/../apple/Dub/Resources/Samples/$s.flac"
  ffmpeg -v error -y -i $from -ac 1 -f f32le $i.f32
  # The four that go under the needle are kept to the sample; the rest are played once.
  if (( i < 4 )); then ffmpeg -v error -y -i $from -ac 1 -sample_fmt s16 -compression_level 12 $site/samples/$i.flac
  else ffmpeg -v error -y -i $from -c:a aac -b:a 80k -movflags +faststart $site/samples/$i.m4a; fi
  raw+=$i.f32
  i=$((i + 1))
done
$bin/samples $raw
cp samples.peaks $site/samples.peaks
wait
