# Changelog

All notable changes to SottoASR are documented in this file.

## [0.16.0] — 2026-12-10

SottoASR transcribes a dictation while you speak. A caption next to the recording pill shows your words, and the text comes sooner after you stop.

### Added
- **Live transcript.** While you speak, a caption next to the recording pill shows your words, in at most three lines. Words that can still change are dimmer. The caption is above the pill, or below it when the pill is near the top of the display. It stays while SottoASR transcribes, cleans up and pastes, and goes away with the overlay. SottoASR never types or pastes the text into the app before you stop.
- After you stop, the text comes sooner, because most of the audio is already transcribed. On an Apple M2 Pro with Cohere Transcribe 2.0 Nano, the text of a dictation of 4 minutes came 0.7 s after the stop. A transcription of the recorded file took 9.0 s. For a dictation of 52 s, the times were 1.0 s and 1.7 s. A dictation of 8 s has no gain (0.4 s and 0.3 s). With a Parakeet model, the caption is a preview, and SottoASR transcribes the recorded file after the stop.
- The new setting **Live transcript** is in Settings → Dictation → Recording. It is on by default. With **Show recording overlay** off, you see no caption, but the text still comes sooner. With **Live transcript** off, dictation works as in v0.15.0. With the setting on, the overlay window is 80 points taller for the caption. The window takes mouse clicks also where the caption area is empty.
- With AWS Transcribe and **Live transcript** on, the caption shows the partial results of Amazon Transcribe. In a check against the service, the text of a dictation of 30 s came 0.5 s after the stop. The request for the recorded file took 7.9 s. If you cancel, AWS already has the audio up to the moment of the cancel. SottoASR then sends nothing more, and History keeps a cancelled entry without text. If the live request fails, SottoASR sends the recorded file after the stop, as in v0.15.0. Then AWS receives that audio two times, and bills it two times. No new IAM permission is necessary.

### Changed
- A dictation that stops while the speech model loads now waits for the model, then transcribes and pastes as usual. The overlay shows "Loading speech model..." during the wait. Before, the dictation failed with "Speech model is still loading" and you had to reprocess the recording from History. The wait has a limit of 5 minutes. After that, the dictation fails as before and the recording is kept.
- The overlay waveform moves at a steady speed. Each input level passes through the bars in small steps on every frame. Before, all bars jumped one position each time a level arrived, and the levels arrived at uneven intervals.
- SottoASR measures the input level 30 times for each second of audio on every microphone. Before, the rate changed with the buffer size of the microphone.
- With AWS Transcribe and **Live transcript** on, SottoASR sends the audio to Amazon Transcribe while you speak. Before, it sent the audio after the recording ended. A cancelled recording is now sent up to the moment of the cancel. With **Live transcript** off, SottoASR sends the audio after the recording ends, and it does not send a cancelled recording, as before. Settings → Dictation → Speech recognition says what SottoASR sends.
- With Cohere Transcribe 2.0 Nano, SottoASR now resamples a recording to 16 kHz with its own resampler. Before, the speech bridge resampled the recording file. Thus the live transcript and the file give the same text. For a recording at 44.1 kHz or 48 kHz, the text can differ by a word from the text of v0.15.0.

### Fixed
- The overlay waveform bars are equally wide and equally spaced. Before, on a display that is not a Retina display, the bars had irregular gaps and blurred edges.

### Infrastructure
- `scripts/check-live-transcript.py` checks live transcription on the real speech model, without a microphone. It makes speech with `say` and sends it through the recording writer at the speed of a microphone. Then it compares the live transcript with the transcript of the recorded file. It needs the speech model that SottoASR downloaded, and downloads nothing. A full run takes about 20 minutes. `--quick` runs only the short fixtures.
- A third checksum-guarded patch to the FluidAudio SDK, `patches/cohere-live-windows.patch`, makes three functions of `CoherePipeline.swift` public. Thus live transcription merges windows, makes text and cuts chunks with the SDK's own code. The build stops if the SDK changes that file.

## [0.15.0] — 2026-12-07

**Cohere Transcribe 2.0 Nano** (CoreML / Apple Neural Engine, Apache-2.0) is now SottoASR's default local speech recognition model, replacing Parakeet Ultra with dramatically lower word error rates across English, Spanish, and 12 additional languages (14 languages total) and built-in filler removal.

### Added
- **Cohere Transcribe 2.0 Nano (CoreML q8, ~530 MB):** Pinned to HuggingFace commit `e662d2c9` with full SHA-256 verification in `model-manifest.json`, running both encoder and static KV-cache decoder on Apple Neural Engine (`.cpuAndNeuralEngine`).
- **Local language selection & built-in filler removal:** In **Settings → Dictation → Speech recognition** ("On this Mac"), choose `Auto-detect` or any of the 14 supported languages (improves accuracy on short clips), and toggle **Built-in filler removal** (`clean` transcript mode) to strip "um"/"uh" and stutters directly inside speech recognition with zero extra memory or latency.
- **Zero-downtime background upgrade & unused model cleanup:** Existing installations with Parakeet Ultra (`v0.12–v0.14`) or Parakeet TDT v3 (pre-`v0.12`) keep dictating immediately at launch while Cohere Transcribe 2.0 Nano downloads and verifies in the background, switching automatically when idle. Once active and verified, Settings offers one-click confirmed deletion of unused previous Parakeet models (`parakeet-ultra`, `parakeet-tdt-0.6b-v3`, legacy `parakeet-tdt-0.6b-v3-coreml`, and the Parakeet-only CTC vocabulary model) to reclaim disk space.

### Changed
- Upgraded vendored FluidAudio bridge to commit `5ce73147` (merging upstream PR #1234 with Cohere Transcribe 2.0 Nano CoreML support), with reusable `CoherePipeline` mel/FFT setup and cached Parakeet `VocabularyRescorer` reuse.
- Audio-assisted CTC vocabulary is disabled while Cohere Transcribe 2.0 Nano is active (exact dictionary replacements continue to apply); Parakeet fallback sessions continue supporting CTC vocabulary.

### Fixed
- Fixed overlay waveform bar width/gap calculation to prevent clipping on narrow viewports and skip zero-size canvas draws.
- Guarded `getVersion()` state updates in the About window against post-unmount updates.

### Infrastructure
- Extended `scripts/check-model-manifest.py` and `model-manifest.json` with subpath support (`q8/`) and SHA-256 verification across all four pinned models (`speech`, `previous_speech`, `legacy_speech`, `vocabulary`).
- Added Cohere Transcribe 2.0 Nano benchmark evaluation report in `docs/research/2026-12-07-cohere-transcribe-2-nano-evaluation.md`.
- Updated `Cargo.lock` transitive dependencies (`cookie` 0.18.3, `serde_json` 1.0.157, `url` 2.5.9) to address RustSec advisories (`RUSTSEC-2026-0592`, `RUSTSEC-2026-0594`, `RUSTSEC-2026-0649`, `RUSTSEC-2026-0650`).

## [0.14.0] — 2026-11-20

SottoASR can use Amazon Bedrock in place of the local AI cleanup model. This engine is optional and off by default: SottoASR stays local by default.

### Added
- An optional cloud engine for AI cleanup, AWS Bedrock. In Settings → Dictation → Transcript cleanup, select "AWS Bedrock" in place of "On this Mac". Then select an AWS profile from `~/.aws/config` or `~/.aws/credentials`, a Region and one of four models: Claude Haiku 5.5 (the default), Claude Sonnet 5.5, Claude Opus 5.5 or GPT-6.2 Sol. SottoASR stores no AWS credentials: the AWS SDK reads your AWS files, as for AWS Transcribe.
- In this mode, SottoASR sends to Amazon Bedrock only the parts of a dictation text that cleanup can change, after the dictation ends. It sends nothing when a text has nothing to clean. It never sends audio, History, your vocabulary words or your replacement rules. A kept recording that you reprocess is cleaned in the same way. AWS bills your account for the tokens. Amazon Bedrock does not give the text to the model provider. For GPT-6.2 Sol, AWS can keep text that its abuse classifier flags for up to 30 days.
- SottoASR uses the inference profile of the geography of your Region when AWS has one for the model, for example `us.` in `us-west-2` or `eu.` in `eu-central-1`. Then AWS processes the text in that geography. If AWS has no such profile, SottoASR uses the global profile, and AWS can process the text in any commercial AWS Region. Settings shows the inference profile and where AWS processes the text before you save.
- "Test connection" in Settings sends one fixed sentence to Amazon Bedrock with the values in the window, before you save. It shows the time, the model and the Region, or an error that tells you what to fix, for example a missing permission or an expired sign-in.
- SottoASR examines each change that the cloud model proposes, as it does for the local model. Thus the model can only remove words. If one request fails, its part of the text stays as you said it. If the connection or the credentials fail, SottoASR pastes the dictation without cleanup. After you sign in again or repair your AWS files, the next dictation uses the new credentials. A restart is not necessary.

### Changed
- With AWS Bedrock selected, no cleanup sidecar starts and no cleanup model is in memory. When you save AWS Bedrock, SottoASR stops the local cleanup model. When you go back to "On this Mac", SottoASR prepares the local model again.
- Settings → Advanced → Local models can remove the local cleanup model while AWS Bedrock is in use. "Remove cleanup model" is unavailable only while AI cleanup is on with the local engine.
- Settings → Advanced → Local models says what leaves your Mac with the saved engines. With AWS Bedrock in use, it says "AI cleanup uses AWS Bedrock. SottoASR sends dictation text to AWS."
- When a request to AWS Transcribe or AWS Bedrock fails, the log has the causes of the error only. It no longer has the debug text of the AWS SDK error, which can contain the body of an answer.
- With AWS Bedrock, the status area at the top of Settings shows "AWS Bedrock" for AI cleanup, and it does not show "Repair cleanup runtime".
- The text below "AI transcript cleanup" is now "Accepted cleanup is applied automatically. The original remains in History. Off by default." The speech option "On this Mac" says "Parakeet Ultra. The audio stays on this Mac." The setup window says "Audio and text stay on your Mac unless you choose a cloud engine". The About window names Amazon Bedrock with the AWS SDK for Rust.
- The documents and the website name the two optional cloud engines: AWS Transcribe for speech and AWS Bedrock for AI cleanup. In the default configuration, no audio or text leaves your Mac.

### Infrastructure
- One new crate, `aws-sdk-bedrockruntime` (Apache-2.0), the Amazon Bedrock client of the AWS SDK for Rust. It uses the HTTP stack and the `ring` TLS provider that the app already links. `THIRD_PARTY_LICENSES` lists it.
- AWS Transcribe and AWS Bedrock use the same code for the AWS profile list, the SDK configuration and the reading of an SDK error, in the new module `src-tauri/src/aws/`.

## [0.13.0] — 2026-11-20

SottoASR can use Amazon Transcribe in place of the local speech model. This engine is optional and off by default: SottoASR stays local by default.

### Added
- An optional cloud speech engine, AWS Transcribe. In Settings → Dictation → Speech recognition, select "AWS Transcribe" in place of "On this Mac". Then select an AWS profile from `~/.aws/config` or `~/.aws/credentials`, a Region and one language. If you have a custom vocabulary in your AWS account, you can type its name. SottoASR stores no AWS credentials: the AWS SDK reads your AWS files, also for IAM Identity Center and `credential_process` profiles. A `credential_process` command needs its full path, because an app that Finder starts does not have the `PATH` of your shell.
- In this mode, no speech model and no vocabulary model is in memory. SottoASR sends the audio of each completed dictation to Amazon Transcribe after the recording ends, and the audio of a kept recording when you reprocess it. AWS bills your account for each second of audio, and by default AWS can keep the audio to improve its services. The wait after a dictation is about a quarter of its length, plus about 0.6 s. Vocabulary assistance does not run. Exact replacements and AI cleanup still run on this Mac.
- "Test connection" in Settings sends one second of silence to Amazon Transcribe with the values in the window, before you save. It shows the time and the Region, or an error that tells you what to fix, for example a missing permission or an expired sign-in.

### Changed
- With AWS Transcribe selected, a cancelled recording is not sent to AWS. SottoASR deletes it, and History keeps a cancelled entry without text. With the local engine, History keeps the transcript of a cancelled recording, as before.
- The documents, the website, the setup window and the About window now say "local by default" in place of "local only". In the default configuration, no audio or text leaves your Mac.
- Settings → Vocabulary and Settings → Advanced name the speech engine that is in use. With AWS Transcribe, the Vocabulary tab says that vocabulary assistance needs the local model.
- History offers a recording for recovery only if it is 15 seconds or longer, and SottoASR does not open History at launch for a shorter one. To say a short dictation again is faster than to recover it. The shorter recording stays in the recording folder, and the retention setting applies to it.

### Infrastructure
- The AWS SDK for Rust is a new dependency. It adds 42 crates, all from the SDK and its HTTP stack. Each one has the Apache-2.0 license, the MIT license, or both. `THIRD_PARTY_LICENSES` lists them. The SDK uses the `ring` TLS provider that the app already links.
- The minimum Rust version is 1.94.1, because the AWS SDK needs it. CI uses Rust 1.96.0. Two expressions changed to the forms that Clippy asks for at this Rust version.

## [0.12.1] — 2026-11-19

Settings can delete the previous speech model, and "Restart Now" starts SottoASR again after an update.

### Fixed
- "Restart Now" after an update starts SottoASR again. Before, the app could close and not come back, or come back without its Accessibility permission. SottoASR now quits first and is then started the way Finder starts it. This fix works from the next update on: the restart after the update to this version is still done by the old version, so you may have to open SottoASR by hand one more time.

### Added
- After the switch to Parakeet Ultra, Settings offers to delete the previous speech model, Parakeet TDT v3. An upgraded installation holds it in up to two folders (about 970 MB together). SottoASR asks you to confirm, and it deletes the files only while Parakeet Ultra is in use and its files pass the check. After the deletion, SottoASR cannot go back to Parakeet TDT v3 if Parakeet Ultra fails to load.

## [0.12.0] — 2026-11-19

Parakeet Ultra is the new speech model, and the findings of the [November 2026 application review](https://github.com/juanqui/sottoasr/blob/main/docs/audit/2026-11-19-application-review.md) are fixed.

### Fixed
- A saved setting can no longer leave you without hotkeys. SottoASR validates settings when you save and drops an empty replacement row. At launch it registers each shortcut on its own, so one bad value no longer disables the others.
- SottoASR now finds a microphone that is unplugged or stops sending audio during a recording. The transcript is marked as interrupted, the audio is kept, and nothing is pasted. Before, the captured part was pasted as if it were complete.
- A tray menu click runs its action once. Before, each background update check added one more copy of the click handler.
- A long dictation with AI cleanup no longer waits without a limit. Cleanup stops after 60 seconds, or after the first runtime failure, and the rest stays as spoken.
- If macOS denies microphone access, or the input sends only silence, SottoASR shows an error that tells you what to examine. Before, nothing happened.
- You can quit during a dictation. The warning now offers Quit Anyway, and SottoASR keeps the recording for recovery. If a transcription does not finish in time, SottoASR returns to idle and keeps the recording.
- A dictation that you stop while the speech model downloads or loads no longer waits for it. It ends at once with a message, and the recording is kept. If the speech model failed to load, the message gives the load error.
- The AI cleanup model download no longer fails on slower connections. A stall check replaces the fixed 15-minute limit, and Settings shows the download progress.
- Repairing AI cleanup rebuilds the runtime from the start. Thus a repair also fixes a runtime whose Python was removed or upgraded. SottoASR builds the new runtime beside the old one and replaces the old one only after the new one passes its check. If you quit during setup or a repair, the next preparation recovers.
- Quitting immediately after a paste no longer loses your clipboard. SottoASR waits up to 800 ms for the clipboard restore before it exits.
- The shortcut recorder keeps Control when Command is also held.
- The recording pill is no longer hidden for a whole recording when Settings is busy at that moment.
- The shortcut recorder continues to work after macOS disables its key listener. When you press your current hotkey while you record a shortcut, a dictation no longer starts.
- AI cleanup no longer removes one of two repeated number words ("four four seven").
- If the app that is to receive the paste is SottoASR itself, SottoASR copies the text instead of pasting it into nothing. A click on the error pill no longer makes SottoASR the active app, and an error pill no longer takes your typing when it appears.
- Onboarding shows the actual error of the speech engine and lets you try again in the same window. It asks macOS for Accessibility access and shows the download progress.
- The update window no longer stays on one step without end, and a background check no longer changes what it shows.
- "Unsaved changes" no longer appears for an edit that changes nothing. Times in History refresh every minute.

### Changed
- Parakeet Ultra is now the speech model. It is a post-training of Parakeet TDT v3 with the same 25 languages, and it makes fewer word errors on a standard test of read English (3.80% against 4.12%). An existing installation keeps working with Parakeet TDT v3 while Parakeet Ultra (about 630 MB) downloads in the background, then switches to it automatically. SottoASR does not delete the old model folders `parakeet-tdt-0.6b-v3` and `parakeet-tdt-0.6b-v3-coreml` in `~/Library/Application Support/FluidAudio/Models/`. You can delete them by hand once Settings shows Parakeet Ultra.
- Vocabulary assistance ("Words you use") corrects fewer spellings. FluidAudio 0.18.3 computes the audio features of the vocabulary model on the CPU, because the Neural Engine gave wrong features on some Macs. With these features, a saved word replaces text less often: in our test it corrected 2 of 24 recordings (4 before) and still changed no ordinary speech. Use an exact replacement for a spelling that it leaves alone. On long recordings the vocabulary step takes longer: about 2.4 seconds more for a 16-minute dictation on an M2 Pro.
- Text appears sooner. If the target app is already in front, SottoASR no longer activates it again with a 150 ms wait. Activation no longer brings all windows of the app to the front. History is saved after the paste, not before it.
- When "Restore clipboard" is on, SottoASR restores all of your clipboard after a paste, including images and files, not only text. Items larger than 64 MB are not restored. The transcript on the clipboard is marked as transient so that clipboard managers do not record it, and it stays on this Mac.
- When you delete a history entry or clear history, SottoASR also deletes the audio kept for those entries. The confirmation says so. Entries that the 5,000-entry history limit removes also lose their audio, except interrupted entries.
- The four main shortcuts (push to talk, toggle recording, cancel recording and open Settings) can no longer be cleared. Each one has "Reset to default" instead.
- A replacement row with only one side filled stops Save and tells you what to complete.
- SottoASR installs the AI cleanup runtime from a bundled lock file that has a SHA-256 hash for each package. If an existing runtime differs from the lock file, cleanup starts on it at once and SottoASR rebuilds it from the lock in the background. SottoASR keeps the old runtime until the rebuilt one works. If cleanup cannot start on the old runtime, SottoASR rebuilds it at once.
- SottoASR downloads the speech and vocabulary models at pinned revisions and verifies them against a bundled SHA-256 manifest. If the cache of an earlier version is different, it continues to work, and Settings offers a re-download with progress. The re-download also covers the vocabulary model if you use it. Dictation continues with the loaded model while the files download. A newly downloaded file that fails verification is not loaded, and the next preparation downloads it again.
- With vocabulary words, a recording of 30 seconds or less is decoded once instead of twice.
- The key listener of the shortcut recorder is active only while you record a shortcut.
- The app opens links only for huggingface.co, github.com and sottoasr.app. Copied diagnostics show your home folder as `~`.
- The cleanup runtime runs in Python isolated mode with a cleared environment. SottoASR starts system tools such as `open`, `osascript` and `curl` from their full paths.
- AI cleanup is faster on long dictations. Protected-term patterns are compiled once, and an edit no longer causes a new count of every protected term in the transcript.

### Added
- Microphone selection in Settings. If the selected microphone is not connected, SottoASR tells you and does not record from a different microphone.
- Optional sound cues for start, stop, cancel, busy and error (off by default).
- Retention settings for history and for kept recordings (default: keep until you delete them), and a Delete audio action for recordings that wait for recovery.
- If no native arm64 Python 3.11 to 3.14 is installed, enabling AI cleanup downloads a pinned, SHA-256-verified standalone Python into Application Support. You no longer need to install Python yourself. SottoASR looks for Python only in fixed install locations, not on your `PATH`.
- A short "Still working" notice when you press a hotkey while SottoASR still processes the previous dictation.
- Light appearance, which follows the system setting.
- "Back up and reset" for a settings file that SottoASR cannot read.
- Show in Finder after a CSV export.
- Frontend warnings and errors are written to the log file.

### Removed
- The AI model update check. Each app release pins the cleanup model, so the check never found an update.
- The unused `model_path`, `language` and `max_history` settings. SottoASR still writes them to the settings file with fixed values, so that an older version can read the file.
- Three unused Tauri plugins (store, os, positioner) and the permissions that no window used.

### Infrastructure
- The stop path has one implementation. The pipeline tests now run the code that ships.
- Both workflows pin each action to a commit. The release workflow gives Apple credentials only to the two steps that import the certificate and sign the app. Both workflows fail on npm advisories for production dependencies.
- `rustls`, `rustls-webpki` and `webpki-root-certs` are updated. Six `zip` advisories are ignored in `src-tauri/.cargo/audit.toml` with a recorded reason (`zip` is built only for Windows). CI fails if `zip` is built for macOS.
- PR CI checks the `asr-parakeet` build with `cargo check` and runs its resampler tests. The optional ONNX backend now resamples recordings to 16 kHz and reports their real duration. It downloads its model from a pinned Hugging Face commit and verifies the SHA-256 of each file.
- cpal is updated from 0.15 to 0.16. With 0.15.3, a microphone opened from the device list continued to run after its stream was dropped, because the disconnect listener of the library held the stream. Version 0.16 holds it weakly.
- FluidAudio is updated from 0.15.6 to 0.18.3. Two of the four SDK patches are no longer needed, because their fixes for vocabulary alignment and CTC output reads are now part of FluidAudio. The two remaining patches pin the model downloads to fixed commits.
- A frontend test compares every command call with the registered commands and the capability files. `scripts/test_workflows.py` checks the action pins and the secret scopes of the workflows.
- The unused `src/*.html` page copies, the unused recording store, five unused JavaScript plugin packages and `@types/diff` are removed.
- `SECURITY.md` lists every network request the app makes.

## [0.11.1] — 2026-10-08

### Fixed
- AI cleanup no longer turns itself off for the rest of the session after a slow startup. The runtime check that runs before cleanup had a 5-second budget, and a single timeout was cached as a permanent failure — so one slow check at launch, while the speech models were loading, left every later dictation uncleaned until the app was quit and reopened. A check that cannot complete is now treated as inconclusive and retried on the next recording, and its budget is sized for a cold start.
- Repairing AI cleanup from Settings works when the runtime check is slow or inconclusive. The repair path re-ran the same short-budget check, and a timeout was reported as "unsupported Python interpreter" — refusing to repair a runtime that was healthy.
- A stalled runtime check at launch no longer starts a model download. Startup retries the check in the background instead.
- The cleanup failure message in History names the real problem and the action that fixes it, instead of always pointing at a model download.

### Added
- Settings can now repair the AI cleanup runtime directly.

## [0.11.0] — 2026-09-15

### Changed
- Faster acoustic vocabulary processing with typed CoreML tensor access. The speech model, chunk boundaries, vocabulary policy, and cleanup settings stay unchanged.
- Correct the documentation: ASR and batched cleanup run after Stop. Recording-start warmup does not transcribe speech.

### Fixed
- Initialize unused CTC input samples to silence. CoreML buffers do not guarantee zeroed memory, which caused variable vocabulary scores on partial windows.
- Include the long-recording stack-overflow fix and restart recovery from the local 0.10.2 build.

### Added
- Private WAV checkpoints during recording, plus History recovery with file locations, Show in Finder, and local reprocessing without automatic paste.
- Tensor conversion regressions for strided arrays, numeric types, empty inputs, and final-window silence padding.

## [0.10.2] — 2026-09-15

### Fixed
- Replace recursive vocabulary alignment with bounded-stack traversal. This fixes a native stack overflow after long recordings without disabling vocabulary assistance.

### Added
- Save private WAV checkpoints during recording. Interrupted recordings remain in Application Support instead of relying on temporary storage.
- Open History after an unclean exit or an unfinished recording. Show the audio path and offer Show in Finder and local reprocessing.
- Preserve legacy temporary WAVs during recovery. Save recovered transcripts before acknowledging completion, without automatic paste.


## [0.10.1] — 2026-09-14

### Fixed
- The first dictation after the computer has been idle no longer waits seconds for voice cleanup. The cleanup model's memory pages were being evicted to swap while nothing was recording, so the first cleanup paid the full reload cost at stop time. Cleanup is now warmed up in the background the moment recording starts, and a very short recording that ends mid-warmup waits for the warmup to finish instead of skipping the correction.
- The bundled cleanup runtime's self-test suite works again after the dual-strategy model upgrade (it had been left checking the retired single-strategy internals).

### Infrastructure
- Refreshed Rust and web dependencies, including a patched TLS library fixing a published security advisory (RUSTSEC-2026-0285).

## [0.10.0] — 2026-09-14

### Added
- A new Advanced setting, "AI cleanup strategy": choose between **Retype** (the model rewrites the passage — best quality, the default) and **Replace (experimental)**, where the model only marks words to remove or replace. Replace is several times faster on short recordings, at the cost of cleaning fewer issues; whenever its answer fails the safety check your original text is delivered unchanged.

### Changed
- Retype cleanup now completes more of its work within the time budget on filler-heavy dictations (a clearer end-of-prompt instruction); correction quality otherwise unchanged.

## [0.9.1] — 2026-09-13

### Fixed
- Cleanup no longer silently skips capitalization fixes in later sentences: a masked window could report "nothing to do" whenever a dictation had no filler words before the second sentence, so all its windows went undispatched and the intended edit was lost without any status.
- When several rolling windows contain the same stretch of speech, each window now derives its own edit authority from the shared answer, so a correction that belongs to a later overlapping window is no longer dropped.
- A model request interrupted mid-generation can no longer return a short answer: every requested item is always answered (completed, timed out, or failed) instead of the batch quietly losing entries.

### Changed
- Stop-time cleanup for long dictations is measurably faster: settled window answers are now requested from the model in native batches of up to sixteen, and per-window work is skipped whenever the source itself contains nothing that could legally be edited. Timings were qualified on paced multi-minute replays through the shipped pipeline.
- A cleanup failure or timeout in one window keeps only that window raw; later batches still run, and surviving edits are still applied.

## [0.9.0] — 2026-09-13

### Added
- Incremental voice correction: during a recording, rolling audio windows are transcribed and cleaned with small bounded LLM requests, and settled answers are replayed against the final transcript at stop. Long dictations are corrected instead of refused for length, and no single cleanup request can exceed its bounded size.

### Changed
- Cleanup validation now adjudicates one composed deletion vector over the final transcript and reconstructs the result only from the original bytes; independently invalid edits are dropped per window instead of losing the whole transcript, and the previous whole-text size limits no longer apply to composed output.
- A clean model timeout (the sidecar answered with a timeout status) retains the healthy resident sidecar for later requests; transport- and process-level faults still retire and restart it.
- Cancel and stop share one lifecycle: the microphone is released before any cleanup wait, and the correction tasks are joined before the final pass.

### Infrastructure
- Permanent regression coverage in the correction module: window planning, cached-authority replay and supersession, exact-key reuse at known offsets, gate-term drift invalidation, per-window failure fallback; capture-side retention/ordering tests in the audio module.

## [0.8.4] — 2026-09-08

### Added
- Live ASR and AI cleanup readiness indicators in Settings, with preparation and recovery actions.
- History filters for cleaned transcripts and cleanup issues, date groups, visible failure details and explicit original-text copying.

### Fixed
- Recover the cleanup sidecar after fatal runtime errors so later recordings can start a fresh process.
- Retain independently validated filler removals from otherwise rejected model proposals while preserving source wording and protected content.
- Distinguish rejected cleanup proposals from runtime failures and prevent stale readiness indicators.
- Retain more diagnostic logs and report cleanup outcomes without logging transcript text.

### Changed
- Give Settings and History more room and compute transcript differences only when opened.

### Infrastructure
- Add resident-process failure recovery, conservative cleanup, readiness and history regression coverage.

## [0.8.3] — 2026-09-08

### Changed
- Preload and prewarm enabled MiniCPM cleanup at startup and during Settings preparation.
- Keep the resident model ready after a one-time synthetic warmup; disabled cleanup runs no warmup.

### Infrastructure
- Run default-backend tests and full macOS packaging on pull requests.
- Update compatible Rust dependencies to resolve release-audit vulnerabilities.
- Build signed draft releases on main updates and version tags; allow signed verification builds without publishing.

## [0.8.2] — 2026-09-08

### Changed
- Use pinned MiniCPM5 2B with MLX 4-bit for optional local transcript cleanup.
- Apply validated filler/repeat removals automatically and keep the original in History.
- Explain automatic cleanup and model preparation in Dictation settings.

### Fixed
- Cleanup no longer leaves the original in the ordinary paste path after accepting an edit.
- Short transcripts reach cleanup; rejected or incomplete proposals retain the full source.
- Protect vocabulary, dictionary terms, quoted text, identifiers and required words during cleanup.
- Stale cleanup jobs cannot overwrite the current cleanup status.

### Infrastructure
- Add direct-text protocol, bounded source validation and pinned model integrity checks.
- Local test release: model comparison and known semantic limitations remain documented.

## [0.8.1] — 2026-09-08

### Fixed

- **Settings close button** — Permit the Settings window's actual Tauri close handler to finish closing. Unsaved drafts still offer Keep editing, Discard and Save; failed saves keep the window open.
- **Bare hesitation detection** — Standalone lowercase `um`, `uh`, `uhm` and `erm` reach cleanup inference even when ASR omits commas. Suggestions remain separate from ordinary dictation.
- **Cleanup feedback** — Distinguish a skipped model from unchanged output in History, and clear the setup reminder after saving activation or turning cleanup off.

### Infrastructure

- **Close and cleanup regressions** — Exercise the installed Tauri SDK's implicit destruction call, the reported dictation, quoted/identifier boundaries and harmful multilingual suggestions.

### Changed

- **Cleanup prompt** — Clarify independent candidate occurrences and bare hesitations. Safe useful suggestions improved from 31/40 to 37/40 on known regression edit cases; independent validation still found harmful deletions. The reported multi-filler sentence remains only partially cleaned, so suggestions remain experimental.

## [0.8.0] — 2026-09-08

Acoustic vocabulary, organized Settings, responsive history and recording recovery, with reviewed local cleanup suggestions.

### Added

- **Words you use** — Save correctly spelled names in Settings → Vocabulary. A separate local CoreML model checks them against audio; the conservative guard preserves uncertain cases. Saving the first words prepares its ~103 MB resource automatically. Versioned identifiers currently need exact replacements.
- **Exact replacements** — Whole-word spelling aliases work independently of AI, protect URLs/email/code, and preserve original ASR text for Raw/Diff.
- **Reviewable cleanup suggestions** — Optional stock LFM2.5-350M MLX 4-bit inference (~227 MB) proposes constrained deletions in History. Compare the suggestion and explicitly copy it; ordinary paste/Copy use the transcript. Expanded tests rejected automatic cleanup, so no tested model is advertised as a validated automatic editor.
- **Recording recovery** — Device errors preserve captured audio, mark partial transcripts Interrupted, and avoid automatically pasting incomplete text. Inference/history failures retain a private temporary WAV with recovery actions.

### Changed

- **Settings redesign** — General, Dictation, Vocabulary and Advanced sections, sticky Save/Cancel, keyboard navigation, truthful load/save errors and unsaved-change handling.
- **One-action cleanup setup** — The switch remains usable before download and prepares runtime/model with progress, retry and cancellation. Cleanup defaults off and enables only after preparation and Save.
- **Responsive UI** — Render 50 history rows at a time while searching all entries. Fixed-size waveform state, no hidden idle animation, and Reduce Motion support. Synthetic 5,000-entry clear-search time fell from385–456ms to32–34ms; these are browser measurements, not native WebKit timings.
- **Measured Mac inference** — Retain Parakeet TDT v3 and CPU+ANE after same-weight compute tests and comparisons with Qwen3-ASR, Unified EN and Granite Speech5.0. Keep optional cleanup on the tested MLX runtime. No measured wattage claim.

### Fixed

- **Recording endings and concurrency** — Pin FluidAudio0.15.6 with the final-window fix, stop callbacks before draining, check WAV writes/finalization, move large audio finalization off async workers, and guard stale stop/cancel generations.
- **Cache safety** — Check the SDK's actual v3 cache/artifacts and load existing CoreML models without the SDK's destructive retry recovery. Repair missing vocabulary tokenizer metadata without removing weights.
- **Reliable state and storage** — Atomic private settings/history writes, recoverable failed saves, durable history eviction acknowledgements, rollback-aware shortcuts and revisioned overlay snapshots. Automatic hides cannot erase a newer recovery error.
- **Native lifecycle** — Stay menu-bar-only while opening windows, defer quit/restart during dictation, preserve owned subprocesses until bounded cleanup, keep clipboard operations off the async executor, and report activation/permission/update failures accurately.
- **CSV export** — Preserve multiline text and append suggestion metadata; quote cells and mark formula-looking text for spreadsheet import. Stored history remains unchanged.

### Infrastructure

- **Reproducible measurements** — Preserve synthetic ASR fixtures, 14 generative cleanup checkpoint identities plus an encoder diagnostic, multiple independent validation sets, UI benchmarks, and failed experiments. The earlier24/25 cleanup result is explicitly superseded by broader preservation failures.
- **Five sequential application reviews** — Audio/ASR, cleanup/vocabulary, UI, persistence/clipboard, lifecycle/packaging, privacy and accessibility reviewed with improvements between every pass; evidence and physical-test limits are recorded in the audit.
- **Local0.8.0 build** — Consistent version/badge metadata and bundled sidecar; signed local installation for testing, with no public release or git commit implied.

## [0.7.6] — 2026-06-14

Auto-check for AI model updates and show the tray icon indicator when a new model version is available. Users who enable LLM cleanup now get passive notification of model improvements instead of having to check manually from Settings.

### Added

- **Auto model update checks** — The periodic update checker (every 4 hours) now also checks for newer AI cleanup models on HuggingFace when LLM cleanup is enabled. Uses the same `auto_check_updates` setting.
- **Tray icon indicator for model updates** — The tray icon shows the update badge (dot) when a model update is available, even if the app itself is up to date. The menu label reads "AI Model Update Available..." to disambiguate.
- **Combined update indicator** — When both app and model updates are available, the menu shows "Update Available — vX.Y.Z (+ model)" so the user knows both exist.
- **Model update in update window** — The update window now shows a model update screen with an "Update Model" button, download progress, and completion state when only a model update (not an app update) is available.

### Changed

- **Consolidated tray refresh** — Replaced `refresh_tray_for_update()` and `refresh_tray_for_restart()` with a single `refresh_tray_from_state()` that reads `UpdateState` directly. Eliminates race conditions between periodic and manual update checks.
- **Model update check extracted to `llm::engine`** — The core update-check logic moved from `commands/llm.rs` to `llm/engine.rs` so both the Tauri command and the background loop share the same implementation.
- **"Auto-check for updates" hint** — Updated to mention "model updates" when the LLM feature is available.

## [0.7.5] — 2026-06-14

Remove the tray icon occlusion detection feature that notified users when the menu bar icon might be hidden behind the notch or other icons. The heuristic produced too many false alarms.

### Removed

- **Tray icon occlusion notification** — The background monitor that polled `NSWindowOcclusionState` every 30 seconds and showed a macOS notification when it believed the tray icon was hidden has been removed entirely. Users can still open Settings via the global hotkey or the tray menu.

## [0.7.4] — 2026-04-24

Fix LLM transcript cleanup failing on machines with Python 3.9, fix a loop where the app repeatedly showed "new model available" after downloading, and fix missing spaces after punctuation in cleaned output.

### Fixed

- **LLM cleanup crash on Python 3.9 (`TokenizersBackend` error)** — The model's `tokenizer_config.json` contains `tokenizer_class: "TokenizersBackend"`, a class that only exists in `transformers>=5.0`. On machines where the venv was built against Python 3.9 (macOS default), pip installs `transformers<5` which doesn't know that class, causing `AutoTokenizer.from_pretrained()` to fail with `ValueError: Tokenizer class TokenizersBackend does not exist or is not currently imported.` The sidecar now patches `tokenizer_config.json` in the HuggingFace cache to use `PreTrainedTokenizerFast`, which works with both transformers v4 and v5.
- **Python 3.9 no longer accepted for LLM venv** — The venv setup now requires Python 3.11+ and returns a clear error with install instructions (`brew install python`) instead of silently falling back to the system Python 3.9. The venv readiness check also verifies Python version, so existing broken venvs are detected and trigger a rebuild.
- **"New model available" loop after download** — The update check compared the locally cached model's commit hash against the remote, but the local hash was determined by scanning snapshot directories sorted by `last_modified`. The tokenizer patch and partial `config.json` downloads were updating timestamps on stale snapshot directories, causing the wrong commit hash to be returned. `get_local_revision()` now reads from `refs/main` (the authoritative branch pointer), and `_patch_tokenizer_config()` only patches the current revision instead of all snapshots.
- **Missing space after period in cleaned output** — The 350M cleanup model occasionally produces text without proper spacing after punctuation (e.g., `word.Next` instead of `word. Next`). A post-processing step now fixes sentence-boundary spacing (lowercase `. Uppercase`), and spacing after commas, semicolons, and colons.

### Infrastructure

- **Tokenizer patch targets only current revision** — `_patch_tokenizer_config()` reads `refs/main` to find the active snapshot directory and patches only that one, avoiding timestamp changes on stale revisions.
- **Local revision read from `refs/main`** — `get_local_revision()` reads the commit hash from the HuggingFace cache's `refs/main` file instead of scanning `scan_cache_dir()` by `last_modified`, making revision comparison reliable.

Fix a v0.7.2 regression where the venv readiness check always failed with `IndentationError` and caused every LLM interaction to wipe and rebuild the Python venv from scratch.

### Fixed

- **`IndentationError` in `is_venv_ready()`** — The v0.7.2 venv check script was built with a Rust `format!("...\n\ ...\n\ ...")` multi-line string using `\` line continuations. Rust's `\` continuation eats all leading whitespace on the next line, which collapsed the Python indentation inside an `if:` block and produced `IndentationError: expected an indented block after 'if' statement on line 6` on every invocation. Consequences: (1) `is_venv_ready()` always returned false, (2) every call to `spawn()` triggered `setup_venv()` which wiped and recreated the venv (~30-60s), (3) the user observed the model "being re-downloaded" after updating (actually just the venv being rebuilt — the HF cache was preserved), (4) LLM cleanup was stuck in a loop. The check script is now a single-line Python statement (semicolon-separated, no indented blocks) with both compile-time and runtime regression tests.

### Infrastructure

- **Regression tests for the venv check script** — Added `venv_check_script_is_single_line` (asserts no newlines in the generated script) and `venv_check_script_parses_in_python` (runs `python3 -c "…"` against the real script and fails on any `SyntaxError` or `IndentationError`). 80/80 Rust unit tests pass.

## [0.7.2] — 2026-04-12

Fix LLM transcript cleanup crashing at model load with `TypeError: __init__() missing 1 required positional argument: 'rope_theta'` on machines whose Python venv was built against Python 3.9.

### Fixed

- **LFM2 `rope_theta` load crash on Python 3.9 venvs** — The model's `config.json` was produced by `transformers>=5.0`, which stores RoPE parameters as `rope_parameters: {rope_theta, rope_type}` instead of a top-level `rope_theta`. Older mlx-lm releases — the ones pip installs when the venv is built against Python 3.9 because `transformers>=5.0` requires Python 3.10+ — have an `lfm2.ModelArgs` dataclass where `rope_theta` is a *required* top-level field with no default, so `cls(**config)` crashes. The sidecar now reads `config.json` before calling `mlx_lm.load()` and, when the top-level `rope_theta` is missing, mirrors `rope_parameters.rope_theta` to the top level via `load(model_config=...)`. Validated end-to-end against mlx-lm 0.28.1, 0.28.4, 0.29.1, 0.30.0, 0.31.1, and 0.31.2 (35/35 cleanup cases passing).
- **Broken-venv detection** — `is_venv_ready()` now also checks that `mlx_lm.__version__ >= 0.28.1`. Releases 0.27.x and 0.28.0 silently drop the `model_config=` kwarg in `load()` (fixed upstream in 0.28.1), so the rope_theta shim would be ignored. Venvs that fail this check are rebuilt on next spawn with the newest available Python. The sidecar also fail-fasts with an actionable error if it detects an unsupported mlx-lm.

### Changed

- **Prefer Python 3.11+ when creating the LLM venv** — `setup_venv()` now scans `/opt/homebrew/bin`, `/usr/local/bin`, `/opt/local/bin`, `/usr/bin`, and PATH for `python3.14`/`3.13`/`3.12`/`3.11`, preferring the newest available interpreter over the `python3` default (which is 3.9 on stock macOS). Falls back to `python3` with a warning if no newer interpreter is found.
- **Pin `mlx-lm>=0.28.1`** in venv setup, preventing pip from picking 0.27.x / 0.28.0 where the `model_config=` shim is silently dropped.
- **Clean rebuild on `setup_venv()`** — Existing venv directories are now fully removed before recreation so the interpreter and installed packages are deterministically what `setup_venv()` produces, rather than silently reusing a stale Python interpreter.

## [0.7.1] — 2026-04-12

Fix LLM transcript cleanup silently failing on machines where the Python venv or model cache is broken.

### Fixed

- **"Failed to load model" with no detail** — The Python sidecar's real exception (ImportError, missing weights, MLX crash, etc.) was being swallowed and replaced with a generic error string, and its stderr was routed to `/dev/null` for windowed app launches. The exception, type, and traceback now flow through the JSON protocol, and sidecar stderr is streamed line-by-line into `SottoASR.log` under the `[llm-sidecar]` tag.
- **Stale or broken venv not detected** — `is_venv_ready()` used to only check that `bin/python3` existed as a file. It now actually exec's the venv Python with `import mlx_lm; import huggingface_hub` and caches the result, so a venv whose underlying system Python was upgraded or removed is correctly reported as broken.
- **Incomplete model downloads treated as ready** — `is_model_downloaded()` used to accept the mere existence of the `snapshots/` directory, which is true even after an interrupted download with zero weight files. It now requires at least one `.safetensors` file under `snapshots/*/`.
- **Model deletion pointed at the wrong cache path** — `delete_model()` was looking under `~/Library/Caches/huggingface/hub/` (what `dirs::cache_dir()` returns on macOS) while HuggingFace actually writes to `~/.cache/huggingface/hub/`, so uninstalling the model did nothing. Fixed to match.

## [0.7.0] — 2026-04-12

Recording duration extended to 20 minutes, LLM cleanup reliability overhaul with status badges, multi-monitor overlay positioning fix, and a comprehensive automated test suite.

### Added

- **20-minute recordings** — Maximum recording duration raised from 12 to 20 minutes for longer dictations. The countdown warning now appears at 19 min instead of 11 min, and the audio buffer cap was raised accordingly.
- **LLM cleanup status badges** — The overlay shows a brief outcome badge after cleanup completes (e.g. "Cleaned", "Cleanup timed out", "Cleanup unavailable"). History entries that fell back to the raw transcript now show a warning badge with a tooltip explaining why.
- **Native overlay drag on NSPanel** — The recording pill is now draggable on macOS via a native NSPanel drag. The previous CSS-based `-webkit-app-region: drag` heuristic did not fire on the overlay's panel configuration; a mousedown on the pill background now invokes a native `overlay_start_drag` command.

### Changed

- **LLM cleanup outer timeout 120s → 300s** — The outer timeout for the cleanup sidecar was raised to handle 15+ min recordings comfortably. The sidecar respawns automatically on hangs and orphaned subprocesses are SIGKILL'd to prevent accumulation.
- **Cleanup output token budget rewritten** — Max output tokens changed from `max(256, 1.5×input_words)` to `min(16384, max(4096, 2.5×input_words))`, fixing truncated output on long transcripts and allowing proper paragraph formatting.
- **Detailed LLM cleanup outcome tracking** — Each transcription now carries an `LlmCleanupStatus` (Applied / SkippedTooShort / Disabled / Unavailable / Failed / TimedOut / Idle) instead of just a boolean flag, surfacing exactly why cleanup didn't apply when the user sees the raw transcript in history.

### Fixed

- **Overlay straddling display boundaries on multi-monitor setups** — Saved overlay positions are now discarded when the display arrangement changes, and a valid position is recomputed on each show. Spec: `docs/specs/2026-04-11-overlay-positioning-multi-monitor-fix.md`.
- **LLM sidecar zombie processes** — The cleanup engine now detects zombie/orphan sidecar states and SIGKILLs them rather than leaving them running, preventing unified-memory pressure from old processes.

### Infrastructure

- **Full automated test suite** — 78 Rust unit tests, 90 frontend tests via Vitest, plus a pipeline integration harness with mock audio / ASR / LLM / paste backends so the recording flow can be exercised end-to-end without real hardware, models, or accessibility permissions.
- **Trait-based backend architecture** — Audio capture, ASR, LLM cleanup, and paste operations were refactored to trait objects (`src-tauri/src/test_support.rs`, new `pipeline.rs`, `paste/backend.rs`, `commands/overlay.rs`, `llm/cleanup.rs`), enabling integration tests and a clean split between production and test code paths.
- **CI assertions script** — `scripts/ci-checks.sh` runs in the release workflow before the build to verify version consistency across all five files, capability completeness, CHANGELOG coverage, hardcoded version strings, and command registration.
- **Pre-release smoke test script** — `scripts/pre-release-check.sh` runs 10 automated checks plus 5 guided manual checks for developer QA before tagging a release.
- **Updated build workflow** — `.github/workflows/build-release.yml` now runs Rust tests and frontend type checks before the build step.
- **Training data augmentation for paragraph formatting** — 4,012 new multi-paragraph samples generated to address a 0.14% gap in the original training set; the benchmark dataset was expanded with 12 hand-crafted multi-paragraph examples plus 25 recovered rows (147 total / 13 categories).
- **Specs:** `docs/specs/2026-04-04-{ci-assertions,frontend-tests,integration-tests,rust-unit-tests,smoke-tests}.md`, `docs/specs/2026-04-11-{llm-cleanup-reliability,overlay-positioning-multi-monitor-fix}.md`.
- **Journals:** `docs/journals/2026-04-12-{llm-reliability-fix,retrain-with-paragraphs}.md`.

## [0.6.3] — 2026-04-04

Fix auto-update modal getting permanently stuck on "Checking for Updates."

### Fixed

- **Update check hangs indefinitely** — The Tauri updater HTTP request had no timeout, causing the modal to freeze if the network was slow or unreachable. Added a 30-second server-side timeout and a 35-second frontend safety net.
- **"Update available" relies solely on event** — If the backend event was delayed, the modal stayed on "checking" even though the check succeeded. The modal now transitions directly from the command response.
- **Stale update state after upgrading** — After updating to the latest version, the modal could still show "Update Available" because the previous check's cached state was never cleared.
- **Double auto-close timer** — Opening the "up to date" screen could create two overlapping countdown timers, closing the window faster than expected.
- **No download stall detection** — If a download stalled mid-progress, the modal had no way to recover. Added a 60-second stall timeout.

## [0.6.2] — 2026-04-03

Fix app crash on launch caused by missing Swift runtime library path.

### Fixed

- **App fails to launch after update** — The v0.6.1 CI build was missing LC_RPATH entries for the Swift runtime, causing `Library not loaded: @rpath/libswift_Concurrency.dylib` on launch. Root cause: `RUSTFLAGS` environment variable in CI overrode the rpath flags in `.cargo/config.toml`. Fix: moved the Swift compatibility library search path into `.cargo/config.toml` and removed the `RUSTFLAGS` override.

### Infrastructure

- **Swift compat library path in `.cargo/config.toml`** — Added `-L` linker search path for Swift compatibility stubs (Xcode 26+), co-located with the existing `-rpath` flags so they can't be accidentally overridden.

## [0.6.1] — 2026-04-02

Fix critical memory issue where the LLM cleanup sidecar could exhaust system RAM and hang the machine.

### Fixed

- **LLM sidecar memory limits** — Set MLX Metal memory limit to 1 GB and cache limit to 128 MB, preventing the default behavior of wiring up to 75% of system RAM as non-swappable memory (see [ml-explore/mlx-lm#883](https://github.com/ml-explore/mlx-lm/issues/883)).
- **Metal buffer cache cleanup** — Call `mx.clear_cache()` after warmup inference and before/after each cleanup inference to prevent stale Metal buffer accumulation (see [ml-explore/mlx-lm#1015](https://github.com/ml-explore/mlx-lm/issues/1015)).
- **Duplicate sidecar processes** — Update check now reuses the existing LLM sidecar instead of spawning a separate Python process that competes for unified memory.
- **Sidecar replacement race** — Post-download preload now explicitly shuts down the old sidecar before replacing it.
- **Cleanup timeout log message** — Corrected misleading "30s" to the actual 120s timeout value.

### Added

- **Launch at login** — The app can now start automatically when you log in. Toggle in Settings; synced with macOS login items via `tauri-plugin-autostart`.

## [0.6.0] — 2026-04-02

Tray icon reliability improvements, dedicated update window, and upgraded cleanup model.

### Added

- **Global hotkey to open Settings** — Press `⌘⇧,` (Cmd+Shift+Comma) to open the Settings window from anywhere, even if the tray icon is hidden. Configurable in settings via `open_settings_shortcut`.
- **Tray icon occlusion detection** — The app monitors whether its menu bar icon is hidden behind the MacBook notch or pushed out by other icons. When detected, a macOS notification warns the user and mentions the Settings hotkey as a fallback.
- **Dedicated update window** — "Check for Updates" in the tray menu now opens a dedicated update window with download progress, replacing the inline update UI in the About window.

### Changed

- **Tray icon created in RunEvent::Ready** — The system tray icon is now created after the event loop is fully initialized, fixing the ghost/duplicate icon timing bug on macOS ([tauri#9480](https://github.com/tauri-apps/tauri/issues/9480)). Removed the `trayIcon` config from `tauri.conf.json` to ensure a single creation path.
- **Tray icon uses proper template image** — The programmatic tray builder now uses the dedicated template PNG instead of the default window icon, ensuring correct appearance in light/dark mode.
- **Simplified tray menu** — Consolidated update-related menu items into a single "Check for Updates" / "Update Available" / "Restart to Update" item that adapts its label to the current state. Menu event handler is now wired before setting the menu, fixing a first-click race condition.
- **LLM sidecar pre-loads at startup** — When transcript cleanup is enabled and the model is downloaded, the LLM sidecar spawns and loads the model in the background at launch.
- **LLM sidecar warmup inference** — The Python sidecar runs a short warmup inference after loading the model to trigger MLX lazy graph compilation, eliminating first-request latency.
- **Upgraded cleanup model attribution** — Licenses, About window, and website updated from Qwen 3.5 to SottoASR's fine-tuned LFM2.5-350M model.
- **Refactored shortcut registration** — `register_shortcuts` now accepts a `&Settings` struct instead of 7+ individual parameters.

### Fixed

- **First tray menu click ignored on macOS** — The menu event handler is now registered before the menu is attached to the tray icon, preventing a race where the first click was lost.

## [0.5.3] — 2026-04-02

Eliminate cold-start latency for LLM transcript cleanup.

### Changed

- **LLM sidecar pre-loads at startup** — When transcript cleanup is enabled and the model is downloaded, the LLM sidecar now spawns and loads the model in the background at app launch. The first cleanup no longer pays the cold-start penalty.

## [0.5.2] — 2026-04-02

Auto-update support so users are notified of new versions without checking GitHub.

### Added

- **Auto-update mechanism** — The app now checks for updates on launch and every 4 hours. When a new version is available, a badge dot appears on the tray icon and an "Update Available" item appears at the top of the tray menu. One click to download, install, and restart.
- **"Check for Updates" menu item** — Always available in the tray menu for manual checks.
- **Update status in About window** — Shows current version status with a "Download & Install" button when an update is available.
- **"Auto-check for updates" setting** — Toggle in Settings > Behavior to disable automatic checks.
- **Ed25519 signature verification** — All update artifacts are cryptographically signed. The app verifies signatures before installing, preventing tampered updates.
- **App Translocation detection** — Warns users running from a quarantined path to move the app to /Applications.

### Infrastructure

- **Updater signing keys** — CI pipeline now signs update artifacts with a Tauri Ed25519 keypair.
- **`latest.json` manifest** — Automatically generated and uploaded to GitHub Releases by the CI workflow.

## [0.5.1] — 2026-04-01

Fix model update detection and add HuggingFace model link in settings.

### Fixed

- **Model update button stuck in loop** — After clicking "Update Available — Install", the button would reappear immediately because the local revision check picked an arbitrary cached revision from a non-deterministic set instead of the most recent one.

### Added

- **HuggingFace model link** — The AI Transcript Cleanup section in Settings now shows a "View on HuggingFace" link to the cleanup model page.

## [0.5.0] — 2026-04-01

Reliable multi-monitor overlay, draggable positioning, and a switch to SottoASR's own fine-tuned cleanup model.

### Added

- **Multi-monitor overlay reliability** — The overlay now reliably appears on the correct monitor by bypassing Tauri's buggy monitor APIs (tauri#10980, #7890, #14825) in favor of native macOS APIs (`NSScreen`, `CGWindowListCopyWindowInfo`, `setFrameOrigin:`).
- **Overlay follows focused app** — The overlay appears on the monitor containing the focused application's window (like Spotlight/Raycast), not the mouse cursor. Falls back to mouse → primary screen.
- **Draggable overlay** — The recording pill can be dragged to any position on screen.
- **Per-monitor position memory** — Dragged positions are saved per monitor (keyed by `CGDirectDisplayID`) and restored on subsequent recordings. Positions are clamped to the current visible frame on restore.
- **LLM model update support** — Settings panel can check for and apply updates to the cleanup model.
- **Multi-monitor diagnostic logging** — Screen configuration, target selection reasoning, and final position are logged for debugging.

### Changed

- **Overlay position lowered** — Default position is now just above the Dock (8pt padding) instead of 100pt above the bottom, making better use of screen space.
- **Switched to fine-tuned SottoASR cleanup model** — Replaced generic Qwen3.5 models (0.8B/2B/4B) with a purpose-built `sotto-cleanup-lfm25-350m` model (233 MB, 5-bit quantized). Faster inference, better transcript cleanup quality (ROUGE-L 0.926, 99% filler-free).
- **Removed model size selector** — Single optimized model replaces the previous three-size choice. Settings fields `llm_model_size` and `llm_markdown_mode` removed.
- **LLM cleanup timeout extended** — Increased from 30s to 120s to handle long transcriptions.
- **Feature flag renamed** — `llm-qwen` → `llm-cleanup` to reflect the model change.

### Fixed

- **Overlay appearing off-screen on multi-monitor setups** — Coordinate system mismatch between `NSEvent.mouseLocation` (Cocoa logical points) and Tauri's physical pixel monitor bounds caused wrong monitor detection on mixed-DPI setups.
- **Overlay left-aligned instead of centered** — Tauri's `set_position()` applied broken coordinate transforms on secondary monitors. Replaced with native `setFrameOrigin:` in Cocoa coordinates.

### Infrastructure

- **Spec:** `docs/specs/2026-04-01-multi-monitor-overlay-reliability.md` — full investigation, root cause analysis, and implementation record.
- **Research:** Fine-tuned model training documentation and synthetic data generation research.

## [0.4.0] — 2026-03-30

LLM transcript cleanup quality improvements and comprehensive audit remediation.

### Added

- **Dictation command support** — Spoken punctuation ("period", "comma", "slash", "question mark", "exclamation point") is now converted to actual punctuation marks during LLM cleanup.
- **Contributors section** in the About page (Ian Scofield, Young Park).
- **Dependency vulnerability scanning** in CI — `cargo audit` and `npm audit` now run before every release build.
- **Settings validation** — Shortcut fields cannot be empty, `max_history` is bounded (10–10,000), and duplicate shortcuts are rejected.
- **Clipboard change detection** — Clipboard restore after paste now checks `NSPasteboard.changeCount` to avoid overwriting content the user copied during the 500ms restore delay.
- **Full application audit** — 4-pass, 59-finding audit covering security, reliability, correctness, and code quality (`docs/audit/2026-03-30-full-audit.md`).

### Fixed

- **LLM cleanup rewriting user's words** — Rewrote the system prompt with structured rules, examples, and explicit "do not paraphrase" instructions. Emphasis words ("really", "very", "definitely") and phrases ("go ahead and", "a lot of") are now preserved.
- **Thinking tags leaking into output** — Qwen3/3.5 models sometimes emit `<think>...</think>` blocks even when thinking is disabled. These are now stripped from output in both the sidecar and benchmarks.
- **Recording commands broken** — `start_recording` IPC command set state to Recording without starting audio capture, overlay, or auto-stop timer, permanently corrupting the state machine. Now delegates to the hotkey manager's full recording lifecycle. `stop_recording` and `cancel_recording` were similarly fixed in 0.3.4.
- **State machine stuck after rapid re-record** — If a user started a new recording before the previous transcription completed, the stale job was discarded but state remained in Transcribing/CleaningUp. Both stale-job checks now reset state to Idle.
- **CSV export corrupted** — Two bugs on the same format string: an extra dot between `created_at` and `duration_ms`, and unescaped newlines in text fields breaking row boundaries. Both fixed.
- **Push-to-talk polling thread could run forever** — Added a 12m30s timeout to the CGEventSourceKeyState polling loop for key release detection.
- **Mutex poisoning crashes** — All 8 instances of `.lock().unwrap()` in the hotkey manager replaced with `.unwrap_or_else(|e| e.into_inner())` to recover from poisoned mutexes instead of cascading panics.
- **Audio callback heap allocations** — Pre-allocated mono buffer in the cpal audio callback to avoid `Vec::collect` and `.to_vec()` on the real-time audio thread, reducing risk of glitches.
- **Null pointer risk in CGEventTap** — Added null check for `user_info` before unsafe dereference in the key capture callback.
- **Settings persistence error silent** — `update_settings` now persists to disk before updating in-memory state and propagates write errors to the frontend.
- **Onboarding event listener leak** — Four Tauri event listeners were never cleaned up on component destroy. Now stored and unlistened in `onDestroy`.
- **LLM status check spawning Python** — `get_llm_status` no longer spawns and kills a full Python sidecar just to check if the model is downloaded. Now checks the HuggingFace cache directory directly.

### Changed

- **LLM generation parameters tuned** — Temperature 0.3, top_p 0.9, repetition_penalty 1.10 for more consistent cleanup output.
- **Output ratio bounds relaxed** — Changed from 0.4–2.0 to 0.3–2.5 with fallback reason reporting when bounds are exceeded.
- **CSP tightened** — Removed `'unsafe-inline'` from `style-src` Content Security Policy directive.
- **Removed dead code** — Unused LLM prompt constants removed from `prompts.rs` (prompts live in the Python sidecar).
- **LLM sidecar timeout handling** — Clear logging when 30s cleanup timeout fires; sidecar is respawned on next use.

### Infrastructure

- LLM benchmark dataset expanded to 135 samples (+25 preserve_wording, dictation_commands categories).
- Parameter sweep script (`sweep_params.py`) for systematic LLM tuning.
- Prompt experiment variants (few-shot, must-preserve) for A/B testing.
- Added `journals/` and `audit/` doc categories to project rules.
- Documented App Sandbox rationale in `Entitlements.plist`.

## [0.3.4] — 2026-03-29

Fix overlay reliability on subsequent recordings.

### Fixed

- **Overlay not showing on second recording** — Fixed known Tauri issue #13530 where `always_on_top` is lost after calling `hide()` then `show()` on a window. The overlay now reliably appears on all recordings by re-applying the floating window level after each show.
- **Handle panel conversion fallback** — Added fallback to check for regular webview window if panel doesn't exist, handling the rare case where panel conversion failed and a plain window was used instead.

## [0.3.3] — 2025-07-07

Bug fixes from comprehensive code audit.

### Critical

- **Memory leak** — Clean up `window.__resetOverlay` global on component destroy
- **Date handling** — Handle invalid dates gracefully in `formatRelativeTime` (was showing "NaN seconds ago")
- **Audio buffer** — Add max audio buffer limit (15 min) to prevent memory exhaustion
- **Security** — Tighten CSP for better XSS protection

### Fixed

- Clean up setTimeout calls in settings-panel.svelte, history-item.svelte, onboarding-view.svelte, shortcut-recorder.svelte
- Deep merge settings with defaults on load
- Add timeout to LLM engine quit (3s)
- Add HTTP timeout for model downloads (5min)

## [0.3.2] — 2026-03-23

Critical CPU usage fix.

### Fixed

- **34% idle CPU usage** — the CGEventTap run loop was calling `CFRunLoopRunInMode` with a 2-second timeout in a tight loop, generating continuous mach messages to the window server. Replaced with `CFRunLoopRun()` which blocks until the tap is invalidated. CPU at idle is now 0.0%.

## [0.3.1] — 2026-03-23

Multi-monitor, multi-space, and paste target improvements.

### Added

- **Stop-and-transcribe button** in recording overlay — green checkmark alongside the cancel button so users can stop recording without remembering the keyboard shortcut.

### Fixed

- **Overlay now visible on all macOS Spaces** — the recording pill follows the user across virtual desktops, matching the behavior of macOS's screenshot toolbar (Cmd+Shift+5).
- **Overlay positions on the active monitor** — on multi-monitor setups, the pill now appears on the screen where the mouse cursor is, not always the primary monitor.
- **Smart paste target when switching apps** — if the user switches to a different app during recording, the transcription now pastes into the current app instead of jumping back to the original one.

## [0.3.0] — 2026-03-23

AI transcript cleanup model selection and shortcut improvements.

### Added

- **LLM model size selection** — Choose between Qwen3.5 0.8B (fast, ~570 MB), 2B (balanced, ~1.4 GB), or 4B (best quality, ~3 GB) in Settings. Default changed to 2B based on benchmarking showing best quality-to-speed tradeoff (ROUGE-L 0.880).
- **Alt shortcut support** — Push-to-talk, toggle, and cancel shortcuts each support an optional alternate binding.
- **Improved shortcut recorder** — Better modifier key tracking and key capture via CGEventTap.
- **Multi-model benchmark tooling** — `compare_models.py` for running the LLM benchmark suite across model sizes.

### Fixed

- **Recording timer starting at ~0:30 on first recording** — Timer now correctly initializes at 0:00 by setting `isRecording` to false at overlay creation and resetting overlay state on hide.
- **LLM summarizing long/complex inputs** — The 0.8B model was too small to follow "preserve all content" instructions. Upgrading default to 2B resolves this (user-reported long_06 example: ROUGE-L improved from 0.454 to 0.976).

### Changed

- Default LLM model changed from 0.8B to 2B for better instruction following.
- LLM sidecar accepts `--model` CLI argument and auto-respawns when model selection changes.

## [0.2.4] — 2026-03-22

Paste reliability improvements.

### Fixed

- **Paste failing in non-terminal apps (Claude Desktop, browsers, Electron apps)** — The per-paste accessibility functional check (`AXFocusedApplication` query) produced false negatives when called from background threads or during focus transitions, blocking paste even though accessibility was granted. Replaced with a one-time startup check; paste now relies solely on `AXIsProcessTrusted()`.
- **Recording timer starting at ~0:30 on first recording** — The overlay's `startTime` was initialized to `Date.now()` at component mount (app startup) instead of at recording start. Now initializes to 0 and only sets when recording begins.

## [0.2.3] — 2026-03-22

Paste reliability, diagnostics, and polish.

### Fixed

- **Paste-at-cursor focus race condition** — When transcription completed quickly (short recordings, no LLM), the simulated Cmd+V could land in the wrong app or be silently dropped. Now captures the frontmost app PID when recording starts, re-activates it before pasting, and falls back to AppleScript activation if needed.
- **First-recording focus theft** — The overlay window creation on the first recording after launch stole focus from the user's app (Tauri bug #9065). The overlay is now pre-created at startup so the first recording behaves identically to subsequent ones.
- **About page version blank** — The About window was missing from the Tauri capabilities config, so `getVersion()` had no permission to call the API. Added `"about"` to the capabilities window list.
- **Duplicate log lines** — Every log line was written twice because `tauri_plugin_log` defaults already include Stdout + LogDir targets, and we were appending two more. Switched from `.target()` (appends) to `.targets()` (replaces).

### Added

- **"Paste in original app" setting** — New toggle in Settings (default: ON). When enabled, restores focus to the app that was active when recording started before pasting. When disabled, pastes into whatever app is currently focused (legacy behavior).
- **"Copy Diagnostics" tray menu item** — Copies app version, macOS version, and the last 100 log lines to the clipboard for easy bug reporting.

## [0.2.2] — 2026-03-22

Code signing and notarization for macOS.

### Added

- **Apple code signing** — App is now signed with a Developer ID Application certificate. Accessibility permissions persist across updates.
- **Apple notarization** — App is notarized and stapled by Apple. No more Gatekeeper warnings on first launch.
- **CI/CD signing pipeline** — GitHub Actions workflow now imports the signing certificate, signs the build, and submits for notarization automatically.

### Changed

- **Website** — Replaced the "Unsigned build" Gatekeeper warning with a "Signed & Notarized" badge.

## [0.2.1] — 2026-03-22

A polish release: rebrand to SottoASR, new app icon, macOS-native tray icon, and a recording timer bug fix.

### Changed

- **Rebrand from "Sotto" to "SottoASR"** — Updated product name, bundle identifier (`com.sottoasr.app`), Rust crate name, package name, all UI strings (tray menu, onboarding, settings, about, window titles), and log file name.
- **New app icon** — Redesigned icon across all platform sizes with an SVG source.
- **macOS template tray icon** — Proper `tray-iconTemplate.png` with `iconAsTemplate: true` so the menu bar icon adapts to light/dark mode automatically.
- **About page** — More complete dependency attribution (added cpal, hound, rubato, huggingface_hub, Tokio, serde). Updated license notice referencing 660+ dependencies and the new THIRD_PARTY_LICENSES file.

### Fixed

- **Stale auto-stop timer across recordings** — Added a recording generation counter so auto-stop timers from a previous session are discarded instead of interfering with a new recording.

### Added

- **THIRD_PARTY_LICENSES** file listing all 660+ transitive dependencies and their licenses.
- **Static landing page** (`website/`) deployed via Cloudflare Pages.

### Infrastructure

- Updated GitHub Actions release workflow with improved release body template.
- Updated LICENSE, README, DEVELOPMENT.md, and architecture docs to reflect the SottoASR rebrand.

## [0.2.0] — 2026-03-21

A major update adding AI-powered transcript cleanup, customizable shortcuts, recording cancellation, persistent storage, and a fully reworked permissions and onboarding flow.

### Added

- **AI Transcript Cleanup** — On-device LLM post-processing using Qwen3.5-0.8B (4-bit quantized, ~570 MB) running via Apple MLX on Metal GPU. Removes filler words, fixes grammar, and optionally formats output as Markdown. Enabled per-user in Settings; requires Python 3.10+.
- **Interactive Shortcut Recorder** — Click-to-record keyboard shortcut input in Settings. Displays macOS-native symbols (⌘, ⇧, ⌥, ⌃, ␣). Supports media keys and function keys via CGEventTap system-wide key capture.
- **CGEventTap Key Capture** — Background system-wide key event listener that captures all keys including media/function keys that browsers cannot detect. Used by the shortcut recorder and for push-to-talk key release detection.
- **Recording Cancellation** — Cancel an in-progress recording via shortcut or the overlay's cancel button. Cancelled recordings are saved to history with a "Cancelled" badge but are not pasted.
- **About Window** — Accessible from the tray menu. Shows app version and credits all major dependencies with license information.
- **CSV Export** — Export transcription history as CSV from the history view. Falls back to clipboard copy if file save is unavailable.
- **Recording Duration Limit** — Recordings auto-stop at 12 minutes. A red pulsing countdown warning appears at 11 minutes.
- **History Diff View** — For LLM-cleaned transcriptions, view a word-level inline diff showing exactly what changed (red strikethrough for removed text, green for additions).
- **"AI Cleaned" and "Cancelled" badges** on history items for quick visual identification.

### Changed

- **Overlay is now an NSPanel** — Uses `tauri-nspanel` for a proper macOS floating panel that never steals keyboard focus from the active app. Fully transparent background with no visual artifacts.
- **Permissions system overhauled** — New `check_all_permissions` command returns structured status for microphone, accessibility (API + functional test), and input monitoring. Detects the macOS Sequoia issue where accessibility is granted but not yet functional, and guides the user to restart.
- **Push-to-talk uses CGEventSource polling** — Key release is now detected via `CGEventSourceKeyState` at ~30 Hz instead of relying on `tauri-plugin-global-shortcut`'s release event, which was unreliable.
- **Shortcuts are customizable and persistent** — All three shortcuts (push-to-talk, toggle, cancel) are saved to disk and loaded on startup. The settings panel uses the new shortcut recorder for configuration.
- **Settings and transcriptions are persisted** — Settings saved to `~/Library/Application Support/com.sottoasr.app/settings.json`, transcriptions to `transcriptions.json`. Both loaded on startup.
- **Clipboard handling uses `arboard`** — Replaced `pbcopy` shell command with direct NSPasteboard access via the `arboard` crate. Clipboard is saved before paste and restored after 500 ms.
- **CGEvent pipeline warmup** — A no-op CGEvent is posted at startup to prevent the first real Cmd+V paste from being silently dropped on macOS 15 Sequoia.
- **Settings panel UI** — Save/Cancel buttons moved to a sticky header. Dirty detection disables Save when no changes exist. Richer permission status display with "Fix Permission" action for stale accessibility grants.
- **History search** now covers both cleaned and raw text.
- **Overlay pill** shows a "Cleaning up..." state with spinner during LLM processing, with a slow-processing message after 5 seconds.
- **Max transcription history** raised from 500 to 5,000 items.
- **Vite dev server** port changed to 14517 to avoid conflicts.

### Fixed

- **Waveform and timer not resetting** between consecutive recordings — ring buffer, write index, sample count, and rolling max are now properly cleared.
- **`app.exit()` silently prevented** — Exit handler now distinguishes window-close events from explicit exit calls.
- **Aggressive accessibility prompt at startup** removed — The app now checks permission status and logs a warning instead of triggering a raw FFI prompt. Onboarding handles the user-facing flow.
- **First Cmd+V paste dropped on macOS Sequoia** — Mitigated by CGEvent pipeline warmup and retry-on-first-failure with 50 ms delay.

### Infrastructure

- MIT License added with third-party notices (NVIDIA Parakeet, Qwen, FluidAudio, MLX, Tauri, Svelte).
- GitHub Actions release workflow now uses `__VERSION__` placeholder for DMG filename.
- Added `diff` (v8.0.3) npm dependency for word-level history diffs.
- Added `arboard` (v3) and `tauri-nspanel` Rust dependencies.

## [0.1.0] — 2026-03-21

Initial release.

- Global push-to-talk and toggle hotkeys for hands-free recording
- On-device speech recognition via FluidAudio (CoreML/Apple Neural Engine)
- Automatic paste-at-cursor via simulated Cmd+V
- Floating overlay with real-time waveform visualization
- Transcription history with search and copy
- Menu bar app (no Dock icon)
- Onboarding flow for permissions setup
- macOS 14+ / Apple Silicon only
