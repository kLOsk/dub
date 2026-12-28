#!/usr/bin/env python3
"""Renders the sounds and the tune Dub comes with into apple/Dub/Resources.

    python3 tools/samples/make.py [<the folder with the voice's takes>]

About ten seconds; needs cargo and ffmpeg. The takes are not in the repo (see
the README): without them the voice's files stay as they are.
"""
import os
import pathlib
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "apple/Dub/Resources/Samples"
TUNE = ROOT / "apple/Dub/Resources/Tunes/Speaker Box.flac"
TARGET = ROOT / "target/samples"

# The second behind the first is what the scores of `shout` count in.
FIRST, SECOND = "take 11-12-47.wav", "take 11-31-00.wav"

# Title, and for the voice the tool, the take and what the tool is told. The
# order is the crate's order.
SOUNDS = [
    ("Ahh", ("breath", "first", ["6.37", "7.32"], ["hold=0.47"])),
    ("Fresh", ("word", "first", [HERE / "scores/fresh.txt"], [])),
    ("Scratch", ("word", "first", [HERE / "scores/scratch.txt"], [])),
    ("Ah Yeah", ("shout", "both", [HERE / "scores/ah-yeah.txt"], [])),
    ("Bass", ("shout", "both", [HERE / "scores/bass.txt"], [])),
    ("Siren Stab", None),
    ("Siren Long", None),
    ("Siren Riser", None),
    ("Siren Two-Tone", None),
    ("Siren Dive", None),
    ("Snare Roots Splash", None),
    ("Snare Fat Thunder", None),
    ("Snare Rockers Fill", None),
    ("Laser Dub", None),
    ("Laser Battle", None),
]


def ffmpeg(*args):
    subprocess.run(["ffmpeg", "-v", "error", "-y", *map(str, args)], check=True)


def flac(wav, out, **tags):
    written = [x for name, value in tags.items() for x in ("-metadata", f"{name}={value}")]
    ffmpeg("-i", wav, "-map_metadata", "-1",
           "-af", "aresample=osf=s16:dither_method=triangular", "-sample_fmt", "s16", *written,
           "-fflags", "+bitexact", "-flags:a", "+bitexact", "-compression_level", "12", out)


def main():
    takes = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else None
    env = dict(os.environ, CARGO_TARGET_DIR=str(TARGET))
    subprocess.run(["cargo", "build", "--manifest-path", str(HERE / "Cargo.toml")], env=env, check=True)
    OUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        tmp = pathlib.Path(tmp)
        subprocess.run([str(TARGET / "debug/gear"), str(tmp)], check=True)
        if takes:
            plain = ["-c:a", "pcm_s24le", "-bitexact"]
            ffmpeg("-i", takes / FIRST, *plain, "-f", "wav", tmp / "first")
            ffmpeg("-i", takes / SECOND, "-i", takes / FIRST, "-filter_complex",
                   "[0:a][1:a]concat=n=2:v=0:a=1[o]", "-map", "[o]", *plain, "-f", "wav", tmp / "both")
        wavs = []
        for title, voice in SOUNDS:
            wav = tmp / f"{title}.wav"
            if voice and not takes:
                print(f"{title}: no takes given, left as it is")
                continue
            if voice:
                tool, take, before, after = voice
                subprocess.run([str(TARGET / "debug" / tool), str(tmp / take), *map(str, before), str(wav), *after], check=True)
            wavs.append(wav)
        tune = tmp / "Speaker Box.wav"
        subprocess.run([str(TARGET / "debug/speaker_box"), str(tune)], check=True)
        subprocess.run([str(TARGET / "debug/clicks"), *map(str, wavs), "--every", str(60 / 70 / 8), str(tune)], check=True)
        TUNE.parent.mkdir(parents=True, exist_ok=True)
        flac(tune, TUNE, title="Speaker Box", artist="Dub", genre="Dub", date="2026",
             BPM="70", INITIALKEY="8A")
        for number, (title, _) in enumerate(SOUNDS, 1):
            wav = tmp / f"{title}.wav"
            if wav not in wavs:
                continue
            flac(wav, OUT / f"{title}.flac", title=title, artist="Dub", album="Dub Samples",
                 track=number, genre="Sample")


main()
