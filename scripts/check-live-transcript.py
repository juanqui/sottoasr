#!/usr/bin/env python3
"""Live transcription check on the real speech model; no microphone.

Run from any directory: python3 scripts/check-live-transcript.py [--quick] [--previous-model] [--release]
Requires macOS voices (Samantha; a Japanese voice for the chunk plan), Xcode,
Rust, and the speech model that SottoASR downloaded. It downloads nothing.

Each fixture is synthetic speech that goes through the recording writer and
its audio tap, as a dictation does. The check compares the live transcript
with the transcript of the recorded file, and prints the times.

Pass conditions:
- The live transcript equals the file transcript, at each sample rate: both
  paths give the model the same 16 kHz samples.
- With --previous-model (a Parakeet model): the live text is a preview only,
  and the check only reports it.
"""

import argparse
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

SENTENCES = [
    "The morning train left the station seven minutes late because of fog on the bridge.",
    "Please send the revised budget to the finance team before Thursday afternoon.",
    "Our neighbor grows tomatoes, basil, and three kinds of pepper on a small balcony.",
    "The second paragraph needs a clearer example and a shorter first sentence.",
    "She booked a table for six people at the restaurant near the old harbor.",
    "Remember to charge the camera batteries and pack the wide angle lens.",
    "The server restarted twice last night, and nobody noticed until the morning report.",
    "A quiet library is still the best place to finish a difficult chapter.",
    "We should compare the two contracts line by line before anybody signs them.",
    "The children built a kite from newspaper, string, and two thin wooden sticks.",
    "Move the meeting to the larger room, since eleven people accepted the invitation.",
    "The recipe asks for two cups of flour, one egg, and a pinch of salt.",
    "His flight lands in Lisbon at noon, and the connection leaves ninety minutes later.",
    "Write the summary first, then decide which details the reader really needs.",
    "The museum closes early on Mondays, so we planned the visit for Wednesday.",
    "Every backup must be tested, because an untested backup is only a hope.",
    "The dog waited by the door until the rain stopped and the street was dry.",
    "Add a short note that explains why the old function was removed.",
    "They painted the kitchen yellow and replaced the lamp above the table.",
    "The final instruction is to keep the blue notebook beside the window.",
]

JAPANESE = [
    "今日は朝から雨が降っていたので、駅まで傘を持って歩きました。",
    "会議の資料は木曜日の午後までに経理の担当者へ送ってください。",
    "隣の家の人は、小さな庭でトマトとバジルを育てています。",
    "新しい図書館はとても静かで、難しい本を読むのにちょうどいい場所です。",
    "飛行機は正午に到着して、乗り継ぎの便は九十分後に出発します。",
    "子どもたちは新聞紙と糸と細い木の棒で凧を作りました。",
    "その美術館は月曜日に早く閉まるので、水曜日に行くことにしました。",
    "バックアップは必ず確認してください。確認していないバックアップは役に立ちません。",
]


def words(text):
    return re.findall(r"[a-z0-9']+", text.lower().replace("-", " "))


def word_errors(reference, hypothesis):
    """Word-level edit distance."""
    previous = list(range(len(hypothesis) + 1))
    for row, expected in enumerate(reference, 1):
        current = [row]
        for column, actual in enumerate(hypothesis, 1):
            current.append(min(
                previous[column] + 1,
                current[column - 1] + 1,
                previous[column - 1] + (expected != actual),
            ))
        previous = current
    return previous[-1]


def speak(directory, name, voice, text, rate):
    source = directory / f"{name}.txt"
    source.write_text(text)
    destination = directory / f"{name}.wav"
    subprocess.run([
        "say", "-v", voice, "-f", str(source), "-o", str(destination),
        f"--data-format=LEI16@{rate}",
    ], check=True)
    return str(destination)


def japanese_voice():
    listed = subprocess.run(["say", "-v", "?"], text=True, capture_output=True, check=True).stdout
    names = [match.group(1).strip() for match in re.finditer(r"^(.+?)\s+ja_JP\b", listed, re.MULTILINE)]
    return "Kyoko" if "Kyoko" in names else next(iter(names), None)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--quick", action="store_true", help="only the short fixtures")
    parser.add_argument("--previous-model", action="store_true", help="load a Parakeet model of an earlier release")
    parser.add_argument("--only", help="comma-separated fixture names")
    parser.add_argument("--passes", action="store_true", help="also print the time of every pass")
    parser.add_argument("--release", action="store_true", help="an optimized build: the times of the released app")
    arguments = parser.parse_args()

    root = Path(__file__).resolve().parents[1]
    # Only this newly created synthetic directory is removed at exit.
    with tempfile.TemporaryDirectory(prefix="sotto-live-") as temporary:
        directory = Path(temporary)
        short = " ".join(SENTENCES[:2])
        medium = " ".join(SENTENCES[:12])
        long = " ".join(SENTENCES * 3)
        # name, voice, text, sample rate, language, speed. A fixture must not
        # arrive faster than the model can transcribe: the tap then closes.
        cases = [
            ("short_16k", "Samantha", short, 16000, "auto", 1),
            ("medium_16k", "Samantha", medium, 16000, "auto", 1),
            ("medium_48k", "Samantha", medium, 48000, "en", 2),
        ]
        if not arguments.quick:
            cases += [
                ("long_16k", "Samantha", long, 16000, "en", 1),
                ("long_48k", "Samantha", long, 48000, "auto", 1),
                ("long_44k", "Samantha", long, 44100, "en", 1),
            ]
        voice = japanese_voice()
        if voice and not arguments.previous_model:
            cases.append(("japanese_16k", voice, "".join(JAPANESE * (2 if arguments.quick else 4)), 16000, "ja", 2))
        if arguments.only:
            cases = [case for case in cases if case[0] in arguments.only.split(",")]
        references, fixtures = {}, []
        for name, voice, text, rate, language, speed in cases:
            path = speak(directory, name, voice, text, rate)
            references[path] = text
            fixtures.append({
                "path": path, "language": language, "speed": speed,
                "previous_model": arguments.previous_model,
            })

        run = subprocess.run([
            "cargo", "test", "--lib", "--quiet", *(["--release"] if arguments.release else []), "--",
            "asr::fluidaudio_backend::real_model", "--ignored", "--nocapture", "--test-threads=1",
        ], cwd=root / "src-tauri", text=True, capture_output=True,
            env={**__import__("os").environ, "SOTTO_LIVE_FIXTURES": json.dumps(fixtures)})
        results = [json.loads(line) for line in run.stdout.splitlines() if line.startswith('{"audio_secs"')]
        if run.returncode or len(results) != len(fixtures):
            print(run.stdout, end="")
            print(run.stderr, file=sys.stderr, end="")
            return run.returncode or 1

        failures = []
        for result in results:
            name = Path(result["live_fixture"]).stem
            reference = words(references[result["live_fixture"]])
            report = {
                "fixture": name,
                "audio_secs": round(result["audio_secs"], 1),
                "equal": result["equal"],
                "complete": result["complete"],
                "authoritative": result["authoritative"],
                "stop_to_text_ms": round(result["stop_to_text_secs"] * 1000),
                "file_transcription_ms": round(result["batch_secs"] * 1000),
                "commits": result["commits"],
                "previews": result["previews"],
                "slowest_preview_ms": round(result["slowest_preview_secs"] * 1000),
                "engine_busy_with_previews": round(result["preview_work_share"], 2),
                "first_caption_secs": result["first_caption_secs"],
                "longest_caption_gap_secs": round(result["longest_caption_gap_secs"], 2),
            }
            if name.startswith("japanese"):
                passed = result["complete"] and result["equal"]
            elif arguments.previous_model:
                # A preview only: report how close it was to the file transcript.
                report["preview_word_errors"] = word_errors(words(result["batch_text"]), words(result["last_caption"]))
                passed = not result["authoritative"]
            else:
                live_errors = word_errors(reference, words(result["live_text"]))
                file_errors = word_errors(reference, words(result["batch_text"]))
                report["words"] = len(reference)
                report["live_word_errors"] = live_errors
                report["file_word_errors"] = file_errors
                passed = result["complete"] and result["equal"]
            report["passed"] = passed
            print(json.dumps(report, ensure_ascii=False))
            if arguments.passes:
                # Seconds of audio, milliseconds of work, and whether the window was committed.
                print(json.dumps({"fixture": name, "passes": [
                    [round(audio, 1), round(work * 1000), commit] for audio, work, commit in result["passes"]
                ]}))
                # The end of the caption at each update: seconds, then the text with its volatile part in brackets.
                for at, text in result["captions"]:
                    print(f"  {at:6.1f}  {text}")
            if not passed:
                failures.append(name)
                print(json.dumps({
                    "fixture": name, "live_text": result["live_text"], "file_text": result["batch_text"],
                }, ensure_ascii=False))
        print(f"{len(results) - len(failures)}/{len(results)} fixtures passed")
        return int(bool(failures))


if __name__ == "__main__":
    raise SystemExit(main())
