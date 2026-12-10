# Live Transcription

- **Version:** 1.0
- **Date:** 2026-12-10
- **Status:** Implemented

## Table of Contents

1. [Summary](#1-summary)
2. [Problem Statement](#2-problem-statement)
3. [Design Overview](#3-design-overview)
4. [Detailed Design](#4-detailed-design)
5. [Edge Cases](#5-edge-cases)
6. [File Changes](#6-file-changes)
7. [Testing Strategy](#7-testing-strategy)
8. [Migration Plan](#8-migration-plan)
9. [Security Considerations](#9-security-considerations)
10. [Cost Analysis](#10-cost-analysis)
11. [Implementation Tasks](#11-implementation-tasks)
12. [Implementation Status](#12-implementation-status)
13. [Review Notes](#13-review-notes)

## 1. Summary

SottoASR transcribes a dictation while the user speaks. The overlay shows the words in a caption next to the recording pill. When the user stops, only the last part of the audio remains to transcribe, so the text is pasted sooner. The text is never typed into the target app before the stop.

The feature works with the local engine and with AWS Transcribe. One setting, **Live transcript**, turns it on or off. It is on by default.

## 2. Problem Statement

Before this change, the complete recording was transcribed after the stop. Two problems followed.

- **No feedback.** During a recording the user saw a waveform and a timer only. A wrong microphone or a misheard word showed after the stop.
- **The wait grew with the recording.** In the log of the installation that this change was developed on (66 dictations, mostly Parakeet models), the median time for speech recognition after the stop was 1.1 s for recordings of 30 s to 2 min, 1.9 s for 2 to 5 min, and 4.4 s for 5 to 20 min. The slowest took 33 s.

The research note `docs/research/2026-03-23-realtime-transcription-preview.md` recommended a second, streaming model for the preview. That note is older than Cohere Transcribe 2.0 Nano and older than the vendored bridge. A second model gives a preview only: the paste still waits for the full transcription. This specification supersedes its recommendation.

## 3. Design Overview

The speech model already transcribes long audio in windows. For Cohere Transcribe 2.0 Nano, `CoherePipeline.transcribeLong` (FluidAudio revision `5ce73147`) decodes windows of 35 s that start every 30 s and merges the token lists of adjacent windows on their 5 s overlap. Each window depends only on audio before its end. Thus the same windows can be decoded during the recording.

The live transcription runs the **same algorithm, incrementally**:

- A window that is complete is decoded once. Its tokens are merged and committed.
- Between complete windows, the newest seconds of the open window are decoded again and again. These results are the preview.
- At the stop, the open window is decoded one last time. The merged text is the transcript.

The result is the text that the file path gives for the same recording. The live path adds no new seam and no new model. This is the condition that was agreed for the paste: the live text is pasted only because it is not a different transcription.

Both paths must also get the same samples. The file path of Cohere thus resamples the WAV with the resampler of the live path (section 4.6).

```mermaid
flowchart LR
  mic[Microphone] --> writer[WAV writer thread]
  writer --> wav[(WAV on disk)]
  writer -->|tap: same chunks| live[Live task]
  live -->|decode windows through the engine lock| engine[Speech engine]
  live -->|stable + volatile text| overlay[Caption in the overlay]
  live -->|transcript at the stop| pipeline[pipeline::complete]
  wav -.->|live result missing or not usable| file[Transcription of the file]
  file --> pipeline
  pipeline --> paste[Dictionary, cleanup, paste, History]
```

The WAV file stays the source of truth. If the live task fails, falls behind, or did not receive all the audio, the pipeline transcribes the WAV as before.

With AWS Transcribe, the live task opens one `StartStreamTranscription` request at the start of the recording and sends the audio while it arrives. Partial results are the preview. The final results are the transcript.

## 4. Detailed Design

### 4.1 Setting

`Settings.live_transcript: bool`, default `true` (`#[serde(default = "default_true")]`). `AppState.live_transcript` mirrors it for the synchronous start path, like `show_overlay`.

When the setting is off, nothing in this specification runs: no tap, no live task, no caption, the overlay window keeps its old size, and AWS Transcribe receives the audio only after the stop.

When **Show recording overlay** is off and **Live transcript** is on, the live task still runs and the paste is still sooner. No caption shows.

### 4.2 Audio tap

`RecordingWriter::start` gets an optional `AudioTap`. After the writer thread writes a chunk to the WAV, it moves the chunk into the tap. The chunk is not copied.

- `AudioTap` holds a `tokio::sync::mpsc::UnboundedSender<Vec<f32>>`, a `QueueGauge` and a `truncated` flag.
- The gauge limits the audio that waits in the tap to `QUEUE_HEADROOM_SECS` (10 s) at the capture rate. When the limit is passed, `AudioTap::send` sets `truncated` and returns false. When the receiver is gone, it also returns false. The writer then drops the tap. The recording continues.
- The writer drops the tap before it writes the stop padding. Thus the tap gets exactly the captured samples, and its end is the end of the audio.
- `TapOutlet` is the receiver before the microphone reported its rate. `TapOutlet::at_rate` makes a `TappedAudio`: the receiver, the gauge, the flag and the capture sample rate.
- `TappedAudio::truncated` tells a reader that the tap closed at its limit and not at the end of the recording.

`start_recording_capture_with_errors` makes the tap when `AppState.live_transcript` is set, and stores the `TappedAudio` in `AppState.tapped_audio` after the microphone started. `pipeline::start` takes it.

### 4.3 Live task and engine interface

`src-tauri/src/asr/live.rs` defines:

```rust
/// What the caption shows: `stable + volatile` is the text so far.
pub struct LiveUpdate { pub stable: String, pub volatile: String }

/// The result of a live transcription.
pub struct LiveTranscript {
    pub text: String,
    /// Capture-rate samples that the transcription received.
    pub source_samples: usize,
    /// The text is the result that the engine gives for the complete recording.
    pub authoritative: bool,
}

pub struct LiveContext {
    pub engine: SharedAsrEngine,
    pub audio: TappedAudio,
    pub language: String,
    pub transcript_mode: AsrTranscriptMode,
    pub on_update: Box<dyn Fn(LiveUpdate) + Send + Sync>,
}

pub type LiveTask = Pin<Box<dyn Future<Output = Result<LiveTranscript, String>> + Send>>;

/// A live transcription that an engine began: its number and its window plan.
pub struct LiveSession { pub id: u64, pub plan: LivePlan }
```

`AsrEngine` gets these methods. Each has a default that means "not supported":

| Method | Purpose |
|---|---|
| `live(&mut self, context: LiveContext) -> Option<LiveTask>` | Starts the live transcription of one recording. `None`: the engine transcribes only completed recordings. |
| `live_begin(&mut self, language, mode) -> Result<LiveSession, String>` | Local engines: starts a session and returns its number and the window plan. |
| `live_decode(&mut self, session, audio: &[f32], offset, commit) -> Result<String, String>` | Local engines: decodes one window of 16 kHz audio. `offset` is where `audio` starts in the open window (previews only). The engine refuses the number of another session. |
| `live_cut(&mut self, audio: &[f32], from: usize, to: usize) -> usize` | Local engines: the quietest point in a range, for pause chunks. |

`pipeline::start_live` builds the context and calls `live::live_job(generation, context)`. That function returns a `LiveHandle` and a future, which `PipelineEvents::spawn` runs. The future locks the engine, calls `live`, releases the lock, and then runs the returned task. The task takes the lock again for each pass.

`LiveHandle` holds the recording number (`generation`), the language and transcript mode of the start (`options`), and a `oneshot` receiver for the result. When the handle is dropped, the task ends at its next await. A pass that already runs on the engine ends first, and holds the engine until then. `AppState.live` holds the handle until the stop.

`start_live` starts no task in these cases:

- The recording has no tap (the setting is off).
- `asr_stuck` is set, or the speech model is not loaded. The file path waits for a model that loads.
- `settings.try_lock()` fails. The start must not wait for a settings save.

### 4.4 Window driver (local engines)

`live::run_windows` is the task for local engines. It does these steps:

1. `live_begin` through `with_engine`. The engine returns a `LiveSession`.
2. Receive chunks from the tap, resample them to 16 kHz with `Resampler16k`, and append them to the open window.
3. While a window is complete, decode it with `commit = true`. This is a loop: more than one window can be complete.
4. Between complete windows, decode the newest audio of the open window with `commit = false`, when the pass rules permit it.
5. When the tap closes at the end of the recording, push 750 ms of silence at the capture rate into the resampler (`TRAILING_SILENCE_MS`, the padding that the WAV gets), and finish the resampler. Then do step 3 again with "no audio follows", which also decodes the open window.

If the tap closed at its limit (`truncated`), the task returns the error "it fell behind the microphone" and decodes nothing more.

Each decode moves the buffer into `with_engine` and gets it back, so Rust copies no audio. Audio that arrives during a decode waits in the tap.

`LivePlan` has two forms. Both come from the engine, so Rust holds no model constant.

| Plan | Engine and language | Rule |
|---|---|---|
| `Sliding { window, hop }` | Cohere, all languages except Japanese and Chinese, and automatic detection | Windows of `window` samples (35 s) that start every `hop` samples (30 s). The engine merges the tokens and returns the complete text. A tail that is not longer than `window - hop` after the first window is not decoded. |
| `Chunks { single, max, search, separator, authoritative }` | Cohere with Japanese or Chinese selected; Parakeet models | While no chunk is committed and the audio is not longer than `single`, the audio is one window. After that, while the open audio is longer than `max`, a chunk ends at `live_cut(buffer, max - search, max)`. Rust joins the trimmed chunk texts with `separator`. |

These rules are the rules of `transcribeLong`, `transcribePauseChunks` and `pauseAlignedChunks`. The state machine is `live::Windows`, a type without I/O.

**Parakeet models** (Parakeet Ultra and Parakeet TDT v3 serve only until Cohere is downloaded, or when Cohere does not load) use `Chunks` with `single = max = 15 s`, `search = 5 s`, a space as the separator and `authoritative = false`. They give a preview. Their transcript still comes from the file path, which keeps the SDK's own long-audio handling and the vocabulary boost. At the end of the audio the task returns at once, without a last decode.

**Preview passes.** A preview of a whole 35 s window takes more than 2 s (about 75 ms for each second of audio on an Apple M2 Pro). Thus a preview of the sliding plan decodes at most about 6 s (`PREVIEW_SAMPLES`): the newest part of the open window. When the preview grows past that length, its start moves to 3 s (`PREVIEW_OVERLAP_SAMPLES`) before the end of the last preview. The bridge merges the text of the earlier previews with the new one on that overlap. A commit always decodes the whole window from its start, so previews never change the transcript.

A preview pass starts only when all of these are true:

- At least 0.5 s of audio is not covered by a complete window.
- One of these is true. Speech arrived since the last pass, and at least 0.2 s of new audio. Or the last preview ended in speech and 1.5 s of audio followed, which shows the last word complete after the user stops speaking. Or 4 s of audio arrived without a pass, which shows speech that is not much louder than the room.
- The time since the last preview is at least `max(400 ms, 1.5 × its duration)`. Thus the engine is free for more than half of the time. After a commit, the wait is 400 ms.

`live::Activity` decides if speech arrived. It measures the level of each 30 ms. The quietest block so far is the background, and a block that is more than 4 times louder is speech. The first second always counts as speech. `Activity` only decides when previews run. It never decides what is transcribed.

**Errors.** An error in a preview pass is logged without text, and the task continues. Only the first error of a sequence is logged. An error in a commit pass ends the task with that error, and the pipeline transcribes the file.

**Stable and volatile text.** After each pass the driver compares the new text with the text of the pass before. The common prefix, moved back to the last space if the prefix has one, is `stable`. The rest is `volatile`. The model can change an earlier word, so `stable` can also change. The caption handles this (section 4.9). The update at the end of the audio has the whole text as `stable`.

### 4.5 Swift bridge

`FluidAudioBridge.swift` gets these entry points:

| C function | Behaviour |
|---|---|
| `sotto_asr_live_begin(handle, language, mode, plan, error)` | Starts a session with a new number, stores the language and the mode, and returns the number and the plan as JSON. |
| `sotto_asr_live_decode(handle, session, samples, count, offset, commit, text, error)` | Fails when `session` is not the open session. Cohere, sliding plan: `transcribe` the samples. A commit merges the tokens into the committed tokens with `mergeTokenStreams` and returns the text of all committed tokens. A preview merges the earlier previews of this window, then merges the result after the committed tokens, and keeps nothing committed. Cohere, chunk plan: returns the window text. Parakeet: `AsrManager.transcribe(samples)` with a new decoder state. |
| `sotto_asr_live_cut(samples, count, from, to)` | `CoherePipeline.quietestWindowStart` with `CohereAsrConfig.pauseEnergyWindowSamples`. |
| `sotto_asr_transcribe_samples(handle, samples, count, language, mode, text, error)` | The text of a whole recording from 16 kHz samples: `transcribeLong` for Cohere. |

`initialize` (also used for a reload) clears the session. Thus a decode of a task that started before a model reload fails, and cannot mix the tokens of two models.

`mergeTokenStreams`, `convertTokensToText` and `quietestWindowStart` are `internal` in the SDK. A third checksum-guarded patch, `patches/cohere-live-windows.patch`, makes them `public`. The bridge then calls the SDK's own code, and `build.rs` stops the build when the SDK file changes. The window sizes come from `CohereAsrConfig` (`maxAudioSeconds`, `chunkHopSeconds`, `pauseChunkSeconds`, `pauseSearchSeconds`).

`fluidaudio-rs/src/lib.rs` wraps them as `FluidAudio::live_begin`, `FluidAudio::live_decode`, `live_cut` and `FluidAudio::transcribe_samples`.

### 4.6 One resampler for both paths

A microphone usually records at 44.1 kHz or 48 kHz. The live path resamples with `Resampler16k` (rubato). Before this change, the file path of the bridge resampled with the SDK's `AudioConverter`. The two give different samples, so the two texts could differ in a word.

The file path of a model that gives the live transcript (Cohere) thus resamples in Rust: `audio::wav::read_at_16k` reads the WAV in blocks through `Resampler16k`, and `FluidAudio::transcribe_samples` gives the samples to `transcribeLong`. The output of `Resampler16k` does not depend on the size of the pieces that it gets. As a result, both paths give the model the same samples at every capture rate.

Parakeet models keep the file path of the bridge. Their live text is a preview only.

### 4.7 AWS Transcribe

`TranscribeEngine::live` returns a task that:

1. Takes the cached session (profile, Region, client), or resolves one, as `transcribe` does. The cache is an `Arc<Mutex<Option<Session>>>`, so that the task can use it without the engine lock. The session returns to the cache only after a success.
2. Sends one `StartStreamTranscription` request. `pump_live_audio` reads the tap, resamples to 16 kHz, and sends 100 ms events through a channel of 8 events while the audio arrives. At the end of the recording it sends 750 ms of silence at the capture rate, then ends the audio. The service thus receives the bytes that it receives from the file. The SDK sends the audio from a task of its own. When the request is given up (a cancel, a failure), `live_audio` ends the audio without the events that still wait.
3. Reads the results (`Transcript`). Results that are not partial are joined as before, and are stable text. The words of the newest partial result that the result before it also had are stable too. The rest of the partial result is the volatile text.

The request and the audio pump run together (`try_join!`). The first failure ends both.

Partial-result stabilization stays off, because AWS documents that it can lower the accuracy of the final text.

The task does not send the request again after a failure: the audio that was sent is gone. A failure returns an error, and the file path sends the WAV after the stop, with its one retry.

### 4.8 Stop, cancel and the paste source

`StopJob` gets `live: Option<LiveHandle>` and `sample_count` (capture-rate samples without the stop padding). `finish_capture` takes the handle from `AppState.live`, and keeps it only when its `generation` is the recording that stops.

`start_live` starts a task only while its recording is still in progress. A stop can claim the recording before `start_live` runs. That stop took no handle, so a task that started then had no owner.

`apply_runtime_preferences` drops the handle when the setting is off. Thus a Save with **Live transcript** off also ends a transcription in progress.

**Cancel with a cloud engine.** `cancel` drops the handle before it finalizes the capture. This ends the request, so no more audio goes to the service. `complete` then saves the entry without text.

`pipeline::live_result` gives the live transcript to `complete`. It returns `None`, and the file is transcribed, in each of these cases:

- There is no handle.
- `asr_stuck` is set, or the speech model is not loaded.
- The language or the transcript mode in Settings is not the one that the task started with.
- The task did not return within `LIVE_FINISH_WAIT` (15 s), or it returned an error.
- `authoritative` is false.
- `source_samples` is not `sample_count`.

Otherwise the text becomes an `AsrResult` (`unboosted_text: None`, the duration of the recording, and the wait as the processing time), and the pipeline continues as after a file transcription.

A cancelled recording with the local engine uses the same steps, so its History entry is also ready sooner.

`commands::speech::install_engine` sets `AppState.live` to `None`. A live transcription belongs to the engine that started it.

### 4.9 Overlay

**Window.** With the setting on, the overlay panel is 300 × 190 points: the 110-point region of the pill and its banners, and 80 points for the caption. The pill does not move on the screen. The caption area is above the pill region when the window then fits on the display, and below it when only that side has room. With the setting off, the panel is 300 × 110 points as before.

- `overlay_frame(pill, caption, visible_bottom, visible_top)` returns the window origin, the window height and the caption side. `pill_origin` is its inverse. Both are pure functions with unit tests.
- Saved overlay positions keep their meaning: the origin of the pill region. The check that a saved position fits on a display still uses 110 points.
- `OverlaySession.caption_below` records the side, so that a drag is saved as a pill origin.
- `OverlaySnapshot.caption_below` tells the webview the side. `publish_caption_side` sends it when the panel is positioned, before the panel shows.

The panel takes mouse clicks in its whole frame. With the setting on, this includes the caption area when no caption shows. A caption window of its own that ignores the mouse can remove this limit later.

**Event.** `live-transcript`, sent to the overlay window only: `{ generation, stable, volatile }`. The adapter sends it only when the overlay is on and the recording is the current one. It sends at most the last 600 characters (`LiveUpdate::tail`), cut at a character boundary, and at a word boundary when the text has spaces.

**Caption.** `live-caption.svelte` shows at most three lines in a card that has the look of the pill.

- Stable words have full contrast. Volatile words are dimmer.
- Each word has a key from its position in the dictation and its text. A word that stays keeps its element, and only a new or changed word fades in (180 ms).
- When a line is added, the text slides to its new position (220 ms). Older lines leave at the top, under a short fade.
- A dot pulses after the last word while the recording continues.
- `Intl.Segmenter` finds the words, also in languages without spaces. The text direction is automatic.
- With Reduce Motion, nothing animates.

The caption stays during Transcribing, Cleaning up and Pasting. It clears when a new recording starts, when the state is Idle, and when an error card shows. An event of another recording is ignored.

### 4.10 Settings window

**Settings → Dictation → Recording** gets the toggle **Live transcript**. The hint names both effects (words in the overlay, paste sooner). With AWS Transcribe selected, the cloud notices say that the audio is sent while the user dictates, and that AWS already has the audio of a cancelled recording up to the cancel.

## 5. Edge Cases

| Case | Handling |
|---|---|
| The model loads when the recording starts | No live task starts. At the stop, the file path waits for the model. No caption. |
| The model is reloaded or replaced during a recording | `initialize` clears the session, so each decode after it fails. The task ends at its next commit, and the file is transcribed. |
| **Live transcript** is turned off during a recording | The task ends, and with it a cloud request. The file is transcribed after the stop. |
| A stop or cancel directly after the start, before the live task starts | No task starts for that recording. |
| The speech engine or the AWS options change in Settings during a recording | `install_engine` drops the handle. This also ends a cloud request. The file is transcribed with the new engine. |
| The engine is busy for more than 10 s, or the Mac is too slow for the model | The tap passes its limit and closes. The task returns an error, and the file is transcribed. |
| The live decode at the stop takes more than 15 s | The file is transcribed. If the engine does not answer, the existing deadline and `asr_stuck` apply. |
| The engine is stuck (`asr_stuck`) | No live task starts, and a live result is not awaited. The stop fails at once, as before. |
| The language or the transcript mode changes during a recording | The file is transcribed with the new options. |
| Recording too short, or the microphone gave only silence | Nothing is transcribed, as before. The handle is dropped. |
| The microphone fails during the recording | The captured part is in the tap and in the WAV. The live result is used if it is complete. The entry is marked as interrupted and nothing is pasted, as before. |
| AWS connection lost during the recording | The task returns an error. After the stop, the file path sends the WAV. |
| AWS, recording cancelled | The request ends at the cancel. The audio before the cancel was sent. History keeps an entry without text. |
| Parakeet model with vocabulary terms | Preview without the boost. The transcript is the file result with the boost. |
| Japanese or Chinese selected | Chunk plan, the same cuts as the file path. |
| Settings lock busy at the start | No live transcription for this recording. |
| A stop at the same moment as the start of the next recording | The handle has the number of its recording. A stop takes only the handle of its own recording. |
| Quit Anyway during a recording | Unchanged. The WAV is finalized. The live task ends with the process. |
| `asr-parakeet` (ONNX) build | `live` returns `None`. File only. |
| Overlay near the top of a display | The caption shows below the pill. |

## 6. File Changes

| File | Change |
|---|---|
| `src-tauri/vendor/fluidaudio-rs/patches/cohere-live-windows.patch` | New: three SDK functions become `public` |
| `src-tauri/vendor/fluidaudio-rs/build.rs` | Apply the patch with its checksums |
| `src-tauri/vendor/fluidaudio-rs/swift/FluidAudioBridge.swift` | Live entry points, sessions, `sotto_asr_transcribe_samples` |
| `src-tauri/vendor/fluidaudio-rs/src/lib.rs` | Rust wrappers |
| `src-tauri/vendor/fluidaudio-rs/README.md` | Describe the patch and the live interface |
| `src-tauri/src/asr/live.rs` | New: types, `Windows`, `Activity`, `run_windows`, `LiveHandle`, `live_job` |
| `src-tauri/src/asr/engine.rs` | Trait methods |
| `src-tauri/src/asr/fluidaudio_backend.rs` | Live methods, Cohere file path through `read_at_16k`, the real-model check |
| `src-tauri/src/asr/aws_transcribe.rs` | Shared session, live request |
| `src-tauri/src/audio/recovery.rs`, `capture.rs` | `AudioTap`, `TapOutlet`, `TappedAudio` |
| `src-tauri/src/audio/wav.rs` | `MonoWav`, `read_at_16k` |
| `src-tauri/src/pipeline.rs` | `start_live`, `live_result`, `PipelineEvents::spawn` and `live_caption` |
| `src-tauri/src/state.rs`, `models.rs` | Setting, mirror, `tapped_audio`, `live` |
| `src-tauri/src/hotkeys/manager.rs`, `commands/overlay.rs`, `commands/speech.rs` | Events, overlay frame, `caption_below`, drop the handle with the engine |
| `src-tauri/src/test_support.rs` | Live support in the mocks |
| `src/lib/components/live-caption.svelte` | New: the caption |
| `src/lib/components/overlay-pill.svelte` | Caption, layout for both sides |
| `src/lib/components/settings-dictation.svelte`, `settings-speech-engine.svelte`, `settings-advanced.svelte` | Toggle and cloud wording |
| `src/lib/utils/tauri.ts`, `src/lib/stores/settings.svelte.ts` | Types and defaults |
| `benchmarks/ui/fixture.mjs`, `run.mjs`, `production-smoke.mjs` | New fields, overlay size |
| `scripts/check-live-transcript.py` | New: parity and timing check on the real model |
| `README.md`, `SECURITY.md`, `DEVELOPMENT.md`, `docs/designs/architecture.md`, `CHANGELOG.md`, `.claude/CLAUDE.md`, `.claude/rules/project.md`, `AGENTS.md` | Document the behaviour |

## 7. Testing Strategy

**Unit tests (Rust).**

- `live::Windows`: the windows and the tail rule of the sliding plan match a reference implementation of the file loop for many lengths and piece sizes. The chunk plan cuts only after `single`, and at the point that `live_cut` returns.
- `run_windows` with a scripted engine: commit order, final text, `source_samples`, the trailing silence, resampled input, previews of the newest audio only, no previews in silence, a preview error does not end the task, a commit error does.
- Stable and volatile split, including text without spaces, and `LiveUpdate::tail`.
- `AudioTap`: chunks arrive in order, the tap ends with the recording, the tap closes at its limit, and the WAV is complete in each case.
- Pipeline: the live result is delivered without a file transcription. The file is transcribed when the result is a preview, failed, absent, short of samples, late, or made with other options. No task starts with the setting off or without a loaded model. A cloud cancel, a new engine and a late result stop the task.
- AWS: the pump sends the bytes that the file path sends, in 100 ms events. Partial and final results give the right updates. A tap that closed at its limit and a request that ended are errors.
- Overlay frame functions.

**Frontend tests.** Caption rendering, stable and volatile parts, keyed words, clearing, both sides, the setting and its cloud wording.

**Check on the real model.** `scripts/check-live-transcript.py` makes speech with `say`: 8 s, 52 s and about 4.5 minutes in English at 16, 44.1 and 48 kHz, and Japanese for the chunk plan. The ignored test `asr::fluidaudio_backend::real_model` sends each file through the recording writer and its tap at the speed of a microphone. For each file, the live transcript must equal the transcript of the recorded file. The check also prints the time of each pass, the caption after each update, and the time from the end of the audio to the text. With `--previous-model` it loads a Parakeet model and reports the preview.

**Manual.** Dictate with the app: short, longer than 35 s, with pauses, with a cancel, with the overlay at the top of the display, and with AWS Transcribe.

## 8. Migration Plan

No data migration. `live_transcript` is absent in saved settings and reads as `true`. Saved overlay positions stay valid.

A recording at 44.1 kHz or 48 kHz now reaches Cohere through another resampler than in v0.15.0 (section 4.6). Its text can differ in a word from the text that v0.15.0 gave for the same recording.

## 9. Security Considerations

- **Local engine.** Nothing new leaves the Mac. The transcript text goes to the overlay window only: the adapter sends the event to that window, and no other window listens for it.
- **AWS Transcribe.** With the setting on, audio goes to the service during the recording, not after it. Thus AWS has the audio of a cancelled recording up to the cancel. The Settings text, `README.md` and `SECURITY.md` say so. With the setting off, the behaviour is as before.
- **Screen.** The caption shows dictated text on the display. The setting turns it off.
- **Log and disk.** The live path writes no transcript text to the log, and stores no audio and no text on disk. The overlay webview does not write the text to its console.

## 10. Cost Analysis

- **Compute.** The speech model runs during the recording. Preview passes used 0.36 to 0.44 of the recording time on an Apple M2 Pro (section 12). In silence, no pass runs.
- **Memory.** The open window: at most 35 s of 16 kHz audio (2.2 MB), plus at most 10 s of capture-rate audio in the tap. The file path of Cohere holds the whole recording at 16 kHz, as the SDK did before.
- **Network (AWS).** The same audio as before, sent while it is recorded. A dictation whose live request fails is sent again after the stop, and AWS bills it two times.
- **Dependencies.** None added.

## 11. Implementation Tasks

- [x] SDK patch, Swift entry points, Rust wrappers
- [x] `asr/live.rs`: types, `Windows`, `run_windows`
- [x] Engine trait and `FluidAudioEngine`
- [x] Parity and timing check on the real model, with the results in section 12
- [x] `AudioTap` in the writer and the capture start
- [x] Setting and mirror
- [x] Pipeline: start, stop, cancel, paste source
- [x] One resampler for the live path and the file path
- [x] AWS Transcribe live request
- [x] Overlay frame and events
- [x] Caption and Settings UI
- [x] Documentation and changelog

## 12. Implementation Status

Implemented in v0.16.0.

**Deviations from version 0.1 of this specification.**

- Sessions: `live_begin` returns a number, and `live_decode` refuses another number (review finding 3).
- Previews decode the newest 6 s and not the whole open window. The first implementation decoded the whole window: a pass took up to 2.7 s, and the caption stood still for up to 6.6 s.
- `Activity` stops previews in silence.
- The file path of Cohere resamples in Rust (review finding 1).
- `LiveTranscript` has no `finish_secs`. The pipeline measures the wait.
- Parakeet windows are 15 s with a 5 s search, not 20 s.
- The check on the real model is an ignored test, not an example binary.
- The overlay window grows only when the setting is on.

**Measurements** on an Apple M2 Pro (12 cores) with Cohere Transcribe 2.0 Nano, from `python3 scripts/check-live-transcript.py` on 2026-12-10. Each fixture goes through the writer and the tap at the speed of a microphone (the 52 s fixture at 48 kHz at 2 times that speed, the Japanese one also). "File" is a transcription of the recorded file, directly after the live run in the same process.

| Fixture | Audio | Live text equals file text | Stop to text | File | Windows | Previews | Slowest preview | Longest time without a caption update |
|---|---|---|---|---|---|---|---|---|
| English, 16 kHz | 8.2 s | Yes | 0.42 s | 0.31 s | 1 | 12 | 0.33 s | 0.8 s |
| English, 16 kHz | 51.9 s | Yes | 0.97 s | 1.71 s | 2 | 69 | 0.44 s | 1.0 s |
| English, 48 kHz | 51.9 s | Yes | 0.76 s | 3.04 s | 2 | 34 | 0.40 s | 1.3 s |
| English, 16 kHz | 253.2 s | Yes | 0.67 s | 9.02 s | 9 | 325 | 1.09 s | 2.0 s |
| English, 48 kHz | 253.2 s | Yes | 0.61 s | 16.62 s | 9 | 333 | 1.41 s | 2.5 s |
| English, 44.1 kHz | 253.2 s | Yes | 0.56 s | 15.80 s | 9 | 319 | 0.49 s | 1.6 s |
| Japanese, 16 kHz (chunk plan) | 186.2 s | Yes | 0.37 s | 6.62 s | 13 | 78 | 0.99 s | 2.3 s |

- The first caption showed 0.4 s to 0.7 s after the start of the audio.
- Preview passes used 0.37 to 0.39 of the recording time.
- The longest times without a caption update are at a window commit: the commit of a 35 s window takes about 2 s.
- The check is a development build. Its file times at 44.1 kHz and 48 kHz include a resampler that is not optimized. The 16 kHz rows compare the model work only. With an optimized build (`--release`), the file of the 253 s fixture at 48 kHz took 8.25 s, and the live text came 0.54 s after the stop.
- Against the spoken text, the live text and the file text had the same word errors (9 of 786 words in the long fixtures).

With a Parakeet model (`--previous-model`), the check reports the preview only. The text of a dictation then always comes from the file.

**AWS Transcribe**, against the service on 2026-12-10 (`en-US`, synthetic speech at 48 kHz through the tap at the speed of a microphone, with a temporary test that is not in the repository):

| Audio | Live text equals file text | Stop to text | File request after the stop | Caption updates | First caption | Longest time without an update |
|---|---|---|---|---|---|---|
| 8.2 s | Yes | 0.39 s | 2.02 s | 19 | 0.9 s | 0.6 s |
| 29.8 s | Yes | 0.50 s | 7.90 s | 64 | 0.8 s | 0.6 s |

After the handle was dropped (the cancel), the task ended in less than 2 ms, and the tap closed.

## 13. Review Notes

A review agent did three passes on version 0.1: correctness against the code and the SDK, completeness, and clarity. It confirmed the window parity for identical 16 kHz input, the order and the end of the tap, the engine lock and the AWS request. Its findings and their resolutions:

| # | Finding | Resolution |
|---|---|---|
| 1 | The two paths use different resamplers, so the texts are equal only at 16 kHz | Section 4.6: one resampler. The check requires equal texts at 44.1 and 48 kHz. |
| 2 | With the padding, the audio can pass a window boundary at the stop | Step 3 of section 4.4 is a loop, and it runs again after the padding. Unit tests cover 34.5 s and 35 s minus the padding. |
| 3 | The live state had no session identity, so a model fall-back during a recording could give a partial text | Session numbers (sections 4.3 and 4.5). |
| 4 | The stop waited 15 s for results that could not be used | `start_live` and `live_result` skip a stuck or unloaded engine. A plan that is not authoritative returns at the end of the audio. |
| 5 | An AWS live task continued after an engine change | `install_engine` drops the handle. |
| 6 | The stable text can change | Accepted and documented in section 4.4. The caption keys each word, so only a changed word fades in again. |
| 7 | The sample count and the silence needed exact definitions | `StopJob.sample_count`. The silence is pushed at the capture rate before `finish`. |
| 8 | Audio was still sent after a cloud cancel | `cancel` drops the handle before it finalizes the capture. |
| 9 | The language and the mode could differ between the paths | `LiveHandle.options` (section 4.8). |
| 10 | Overlay: layout flag sent too late, saved positions, drags | `publish_caption_side` before the show. The fit check uses 110 points. `OverlaySession.caption_below`. |
| 11 | The engine lock must not be held while the task runs | Section 4.3 states the order. |
| 12 to 18 | Wording of the chunk rule, old handles, `AsrResult` fields, the 600-character cut, the log, the task order | Corrected in sections 4.3, 4.4, 4.8, 4.9 and 9. |
| 19 | The larger window takes clicks in its transparent area | The window grows only with the setting on. The remaining limit is in section 4.9. |

After the implementation, two review agents and the author did three more passes on the code: correctness and races, failure paths and privacy, and a read of the complete diff. They confirmed the window parity against the SDK source, the padding and sample counts, the FFI, the lock order, the failure paths of the AWS request and the text slicing. Their findings and the resolutions:

| Finding | Resolution |
|---|---|
| A stop or cancel before `start_live` left a task for a recording that had ended. With AWS, that task sent the recording. | `start_live` checks the state and the recording number under the `live` lock. |
| A cloud cancel ended the request only after the SDK sent the events that waited (up to 0.8 s). | `live_audio` ends the audio at once. |
| **Live transcript** turned off during a recording did not stop the request in progress. | `apply_runtime_preferences` drops the handle. |
| The whole caption faded in again when the 600-character cut moved back. | `cutWords` in `live-caption.svelte` also finds words that came back at the start. |
| In a loud room, `Activity` can find no speech, and the caption then changed only every 30 s. | A preview pass also runs after 4 s of audio without one. |
| A failed preview logged a warning for each pass until the next commit. | Only the first failure of a sequence is logged. |
