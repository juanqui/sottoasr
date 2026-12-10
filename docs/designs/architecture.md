# SottoASR — Architecture & Design Document

- **Version:** 3.4
- **Date:** 2026-12-10
- **Status:** Implemented
- **Author:** juanqui + Claude

---

## Table of Contents

1. [Summary](#1-summary)
2. [Problem Statement](#2-problem-statement)
3. [Design Overview](#3-design-overview)
4. [Technology Stack & Rationale](#4-technology-stack--rationale)
5. [Architecture](#5-architecture)
6. [Detailed Design](#6-detailed-design)
7. [Hotkey System](#7-hotkey-system)
8. [Audio Capture Pipeline](#8-audio-capture-pipeline)
9. [ASR Engine Integration](#9-asr-engine-integration)
10. [Paste-at-Cursor Mechanism](#10-paste-at-cursor-mechanism)
11. [Floating Overlay Window](#11-floating-overlay-window)
12. [System Tray & Menu](#12-system-tray--menu)
13. [Transcription History](#13-transcription-history)
14. [Permissions Management](#14-permissions-management)
15. [Edge Cases & Error Handling](#15-edge-cases--error-handling)
16. [File Structure](#16-file-structure)
17. [Testing Strategy](#17-testing-strategy)
18. [Security Considerations](#18-security-considerations)
19. [Performance Targets](#19-performance-targets)
20. [Cross-Platform Support](#20-cross-platform-support)

---

## 1. Summary

SottoASR is a local-first, privacy-first automatic speech recognition (ASR) application for macOS. The user presses a system-wide hotkey, speaks, and SottoASR pastes the transcribed text at the cursor. The default backend runs Parakeet Ultra, moondream's post-training of NVIDIA Parakeet TDT v3, through FluidAudio on CoreML and the Apple Neural Engine. ONNX Runtime remains an optional backend. Two optional cloud engines replace a local model only when the user selects them in Settings: Amazon Transcribe for speech, and Amazon Bedrock for AI cleanup. In the default configuration, audio and transcript text never leave the Mac.

The application lives only in the macOS menu bar (no Dock icon, no main window). It has two dictation modes: **press-and-hold** (hold the hotkey, speak, release to transcribe) and **toggle** (press once to start, press again to stop). A floating pill overlay with an audio waveform gives feedback during recording.

After Stop, the recording goes through ASR, optional acoustic vocabulary, exact replacements and optional AI cleanup. Then SottoASR pastes or copies the text, and only after that saves it in History. A private WAV file on disk holds each recording until History saves it, so an interrupted dictation can be recovered.

This version of the document describes the system after the [review remediation](../specs/2026-11-19-review-remediation.md), the [change to Parakeet Ultra](../specs/2026-11-19-parakeet-ultra-default.md), the [optional AWS Transcribe engine](../specs/2026-11-20-aws-transcribe-cloud-mode.md), the [optional AWS Bedrock cleanup engine](../specs/2026-11-20-bedrock-cleanup.md) and [live transcription](../specs/2026-12-09-live-transcription.md). The [September vocabulary/settings specification](../specs/2026-09-08-vocabulary-settings-performance.md) and the [batched stop-path specification](../specs/2026-09-13-batched-stop-path-correction.md) give the details of vocabulary and cleanup.

---

## 2. Problem Statement

### Design constraints

Dictation products differ in local/cloud execution, vocabulary mechanisms, history,
customization and cost. Sotto's requirements are local speech processing by default, explicit model setup, predictable
cursor delivery, recoverable history and a menu-bar interface. Current competitor
vocabulary mechanisms and Apple's supported contextual APIs are documented with
primary sources in the [ASR research](../research/2026-09-08-vocabulary-asr.md).

### Goals

1. **Privacy-first**: By default, all audio and text processing happens locally on the user's machine. Audio or text leaves the Mac only through a cloud engine, and only after the user selects it
2. **Low latency**: Transcription completes within 1-2 seconds of speech ending
3. **Two dictation modes**: Press-and-hold for quick dictation, toggle for longer sessions
4. **Invisible when idle**: Menu bar icon only, no Dock presence, no windows unless recording
5. **Paste anywhere**: Transcribed text appears at the cursor position in any application
6. **Transcription history**: Transcriptions stay available until the user deletes them or sets a retention period
7. **Polished UX**: Floating pill overlay with waveform animation during recording
8. **Performant**: <50 MB memory when idle, <200 MB during transcription

### Non-Goals

- Real-time streaming transcription (words appearing as spoken) — future enhancement
- Automatic fallback to a cloud service — a cloud engine runs only when the user selects it. A failure of a local engine never sends audio or text to the cloud
- Audio file transcription (file import) — future enhancement
- Speaker diarization — future enhancement
- Translation — future enhancement
- Mobile platforms — future enhancement (macOS first)

---

## 3. Design Overview

### High-Level Architecture

```mermaid
flowchart TB
    subgraph macOS["macOS System"]
        HK["Global Shortcuts"]
        MIC["Microphone"]
        CB["NSPasteboard"]
        AX["Accessibility API (CGEvent)"]
    end

    subgraph Core["Tauri Core Process (Rust)"]
        HM["hotkeys/manager.rs (shortcuts, overlay panel, TauriEvents)"]
        PL["pipeline.rs (start, stop, cancel)"]
        AR["audio/ (cpal capture, WAV writer)"]
        ASR["asr/ (FluidAudio bridge, optional AWS Transcribe)"]
        CL["llm/ (cleanup planner and validator, optional AWS Bedrock)"]
        PM["paste/ (clipboard, Cmd+V)"]
        TH["History store (transcriptions.json)"]
        TM["tray/ and updater/"]
    end

    subgraph Sidecar["Python Sidecar Process"]
        LLM["MiniCPM5 2B on MLX"]
    end

    subgraph WebView["WebView Windows (Svelte)"]
        OV["Overlay"]
        HV["History and recovery"]
        SV["Settings"]
        ON["Onboarding, About, Update"]
    end

    HK --> HM
    HM --> PL
    MIC --> AR
    PL --> AR
    AR -->|WAV file| ASR
    PL --> ASR
    PL --> CL
    CL -->|text windows, local engine| LLM
    PL --> PM
    PM --> CB
    PM --> AX
    PL -->|after delivery| TH
    HM -->|events| OV
    TH --> HV
    TM --> SV
```

### Key Design Decisions

| Decision | Choice | Rationale |
|----------|--------|-----------|
| Desktop framework | Tauri v2 (2.11) | Rust backend for audio/ASR performance, small bundle compared with Electron. Source: [Tauri docs](https://v2.tauri.app/) |
| Frontend framework | Svelte 5 | Small runtime, compiled reactivity. Source: [Svelte docs](https://svelte.dev/) |
| ASR engine (macOS) | FluidAudio 0.18.3 via the vendored bridge `src-tauri/vendor/fluidaudio-rs` | CoreML/Apple Neural Engine, Parakeet Ultra (600M parameters, 25 languages). Models are pinned to fixed commits and verified by SHA-256. |
| ASR engine (cross-platform) | parakeet-rs 0.3 (optional) | ONNX Runtime CPU fallback via the `asr-parakeet` feature flag |
| Cloud speech engine (optional) | Amazon Transcribe streaming through the AWS SDK for Rust | Off by default. For Macs with little free memory: in this mode no local speech model is in memory. See [Cloud Speech Engine](#cloud-speech-engine-aws-transcribe). |
| Cloud cleanup engine (optional) | Amazon Bedrock Converse API through the AWS SDK for Rust | Off by default. In this mode no sidecar starts and no cleanup model is in memory. The validator of the local engine checks every proposal. See [Cloud Cleanup Engine](#cloud-cleanup-engine-aws-bedrock). |
| Audio capture | cpal 0.16 | Audio input in Rust. Version 0.16 holds a stream weakly in its disconnect listener. With 0.15.3, a microphone opened from the device list continued to run after its stream was dropped. |
| Recording storage | Private WAV file per recording | A crash or a failed transcription keeps the audio for recovery |
| One stop path | `pipeline.rs` | Hotkeys, IPC and tests drive the same functions. Tauri effects go through the `PipelineEvents` trait. |
| Delivery order | Paste or copy, then save History | A slow history write does not delay the text |
| Paste mechanism | `NSPasteboard` + CGEvent `Cmd+V` | Works in all apps. The transcript is written as transient, concealed and local-only. The previous clipboard is restored in full. |
| Storage | JSON files with atomic, owner-only writes (`persistence.rs`) | Settings and history survive a crash during a write |
| Hotkeys | tauri-plugin-global-shortcut | System-wide shortcuts. Push-to-talk release is polled with `CGEventSourceKeyState`. |
| Overlay | tauri-nspanel | A non-activating NSPanel does not take focus from the target app |
| AI cleanup (default engine) | Python sidecar with mlx-lm, stock `openbmb/MiniCPM5-2B-MLX` | Runs on the GPU through MLX. Rust validates every proposed edit. |
| App type | Menu bar only (LSUIElement) | Standard pattern for dictation apps |

### Alternatives Considered and Rejected

| Alternative | Rejected Because |
|-------------|-----------------|
| **FluidAudio / fluidaudio-rs** | ~~Initially rejected~~ → **Adopted as primary macOS backend.** CoreML/ANE is much faster than ONNX on the CPU. Apple-only is acceptable because macOS is the primary target. parakeet-rs stays as a cross-platform fallback via a feature flag. |
| **whisper-rs** | Parakeet TDT v3 has better accuracy (6.34% avg WER on Open ASR Leaderboard) and faster inference. |
| **React + Vite** | Larger runtime, no advantage for this minimal UI. |
| **Next.js** | Must use static export mode, losing all SSR benefits. Adds unnecessary complexity for a desktop app. |
| **Electron** | 150-200 MB bundle, 300-500 MB memory. Antithetical to a lightweight, performant dictation tool. |
| **AXUIElement paste** | Only works in a few apps (TextEdit, Xcode). Clipboard + Cmd+V works universally. |
| **In-process cleanup with mlx-swift-lm** | Measured in a [spike](../research/2026-11-19-in-process-cleanup-spike.md). Its recommendation: not viable as a drop-in replacement today. |

---

## 4. Technology Stack & Rationale

### Runtime Dependencies

| Component | Package | Version | Purpose |
|-----------|---------|---------|---------|
| Desktop framework | `tauri` | 2.11 | Desktop app with Rust backend |
| Frontend | `svelte` | 5.x | Reactive UI with minimal runtime |
| Build tool | `vite` | 8.x | Multi-page frontend bundling |
| ASR (default) | `fluidaudio-rs` (vendored) | FluidAudio 0.18.3 | Swift bridge to FluidAudio on CoreML |
| ASR (optional) | `parakeet-rs` | 0.3 | Parakeet TDT inference via ONNX Runtime (`asr-parakeet`) |
| Audio capture | `cpal` | 0.16 | Microphone input |
| Resampling | `rubato` | 0.16 | Resample to 16 kHz, for live transcription, AWS Transcribe, the recording file of Cohere Transcribe 2.0 Nano and `asr-parakeet` |
| Cloud speech (optional) | `aws-config`, `aws-sdk-transcribestreaming` | 1.13 / 1.129 | AWS profiles and credentials for both cloud engines, the Amazon Transcribe streaming client |
| Cloud cleanup (optional) | `aws-sdk-bedrockruntime` | 1.157 | The Amazon Bedrock runtime client (Converse API) |
| HTTPS for the AWS SDK | `aws-smithy-http-client` | 1.5 | rustls with the `ring` provider, which the app already links |
| Audio encoding | `hound` | 3.5 | WAV file read/write |
| Global shortcuts | `tauri-plugin-global-shortcut` | 2.x | System-wide hotkey registration |
| Clipboard (History window) | `tauri-plugin-clipboard-manager` | 2.x | Copy from the History window |
| Logging | `tauri-plugin-log` | 2.x | Log file and frontend log forwarding |
| Updates | `tauri-plugin-updater` | 2.x | Signed app updates from GitHub Releases |
| Login item | `tauri-plugin-autostart` | 2.x | Launch at login |
| Overlay panel | `tauri-nspanel` | branch `v2.1` | Non-activating NSPanel |
| macOS interop | `core-graphics` + `core-foundation` | 0.24 / 0.10 | CGEvent for paste simulation |
| Clipboard (paste) | `arboard` | 3 | Plain clipboard writes |
| Language detection | `whatlang` | 0.18.0 | Skips cleanup for reliable non-English detections |
| Date/time | `chrono` | 0.4 | Timestamps |
| IDs | `uuid` | 1 | Recording and transcription identifiers |
| Async runtime | `tokio` | 1 | Async tasks and timeouts |
| User dirs | `dirs` | 6 | Platform data directories |

The cleanup sidecar runs `mlx` 0.32.2, `mlx-lm` 0.31.3, `transformers` 5.3.0 and `huggingface-hub` 1.7.2. `src-tauri/sidecar/requirements.lock` pins these and all of their dependencies with SHA-256 hashes.

### macOS System Requirements

- macOS 14 Sonoma or later (`minimumSystemVersion` 14.0)
- Apple Silicon (M1 or later)
- About 632 MB of disk for the speech model, about 103 MB for the optional vocabulary model, and about 1.4 GB for the optional cleanup model. An installation that upgraded from Parakeet TDT v3 also keeps that model (483 MB) until the user deletes it.
- Microphone permission (TCC — Transparency, Consent, and Control, Apple's privacy permissions framework)
- Accessibility permission (TCC) for paste-at-cursor

### Glossary

| Term | Definition |
|------|-----------|
| TCC | Transparency, Consent, and Control — Apple's privacy permissions framework for macOS |
| WER | Word Error Rate — percentage of incorrectly transcribed words |
| RTF | Real-Time Factor — ratio of processing time to audio duration. 20x RTF means 1 second of audio processes in 50ms |
| LSUIElement | An Info.plist key that hides the app from the macOS Dock, making it a background/agent app |
| NSPanel | A macOS window type designed for auxiliary/floating panels that do not take focus |
| Template image | A macOS menu bar image that automatically adapts to light/dark appearance |
| Sidecar | The Python process that runs the cleanup model. Rust starts it and talks to it through stdin and stdout. |
| Manifest | `model-manifest.json`, the SHA-256 and size of each speech and vocabulary model file |
| Generation | A counter for each recording. A late key release or timer cannot stop a newer recording. |
| Cloud mode | `speech_engine` is `aws_transcribe`. Amazon Transcribe replaces the local speech model. |
| Amazon Bedrock mode | The saved `cleanup_engine` is `aws_bedrock`. When cleanup is on, Amazon Bedrock replaces the local cleanup model. |
| Inference profile | An Amazon Bedrock identifier that routes a request to a model in a set of Regions. A geographic profile (`us.`, `ca.`, `eu.`, `jp.`, `au.`) keeps the request in its geography. A `global.` profile can use any commercial Region. |

---

## 5. Architecture

### Process Model

```mermaid
flowchart LR
    subgraph Core["Core Process (Rust + Swift bridge)"]
        A["Audio capture and WAV writer"]
        B["ASR (FluidAudio)"]
        C["Hotkeys and overlay panel"]
        D["Paste"]
        E["Pipeline and state"]
        F["Tray and updater"]
        G["History and recovery"]
    end

    subgraph WV["WebView Windows (Svelte)"]
        H["Overlay"]
        I["History"]
        J["Settings"]
        K["Onboarding, About, Update"]
    end

    subgraph PY["Python Processes"]
        L["Inference sidecar (offline)"]
        M["Download process"]
    end

    Core <-->|"IPC (invoke + events)"| WV
    Core <-->|"JSON lines on stdin/stdout"| PY
```

**Core process (Rust)** handles all sensitive and performance-critical operations:
- Audio capture and the private WAV file
- ASR model inference through the Swift bridge, which is linked into the process
- In cloud mode, the request to Amazon Transcribe. In Amazon Bedrock mode, the cleanup requests to Amazon Bedrock. The webviews never connect to AWS.
- Clipboard writes, the clipboard snapshot and the restore
- CGEvent posting (simulated paste)
- Global hotkey registration and the key listener of the shortcut recorder
- Tray icon, menu and update checks
- History, retention and recording recovery

**WebView windows (Svelte)** handle UI only. Components call the typed wrappers in `src/lib/utils/tauri.ts`, which is the only module that calls `invoke`. All UI state comes from commands and from events that Rust emits.

**Python processes** run the local cleanup model. The inference sidecar starts with `HF_HUB_OFFLINE=1` and never uses the network. The model download runs in a separate process with the same script. Both start with `python -I`, a cleared environment, `PATH=/usr/bin:/bin` and a fixed `HF_HUB_CACHE`. In Amazon Bedrock mode, the inference sidecar does not start ([Cloud Cleanup Engine](#cloud-cleanup-engine-aws-bedrock)).

### Startup

1. Start the recovery session (`recordings/session.state`) and set the activation policy to Accessory.
2. Check Accessibility without a prompt.
3. Start the key capture thread for the shortcut recorder.
4. Register the shortcuts one by one. If one fails, open Settings with the title "SottoASR — Review Keyboard Shortcuts".
5. Create the hidden overlay panel.
6. In cloud mode, mark the engine as ready at once: no onboarding, no model preparation. In local mode, if neither the current nor the previous speech model is on disk, open onboarding. Otherwise load ASR in the background. If only the previous model is on disk, the current one then downloads in the background ([section 9](#9-asr-engine-integration)).
7. If AI cleanup is on with the local engine, prepare and warm the sidecar in the background. An inconclusive runtime check is tried again after about 16, 30 and 60 seconds. In Amazon Bedrock mode, the preload returns before the preparation: no sidecar starts and no model loads.
8. Start the update checker and the retention timer (now, then every 6 hours).
9. Sync the login item, but only if the settings file loaded.
10. When the event loop is ready, create the tray icon and open History if recordings wait for recovery.

### State Machine

```mermaid
stateDiagram-v2
    [*] --> Idle

    Idle --> Recording: push-to-talk press OR toggle
    Recording --> Transcribing: release OR toggle OR auto-stop at 20 min
    Recording --> Transcribing: cancel (no paste)
    Transcribing --> CleaningUp: AI cleanup on and capture not interrupted
    Transcribing --> Idle: delivered, saved, or failed
    CleaningUp --> Idle: delivered, saved, or failed
```

**States** (`AppStateEnum` in `models.rs`):

| State | Description | Overlay |
|-------|-------------|---------|
| `Idle` | No dictation active | Hidden, or an error card |
| `Recording` | Capturing audio from the microphone | Pill with waveform, timer, Stop and Cancel |
| `Transcribing` | ASR, vocabulary, replacements, paste and history save | "Transcribing..." |
| `CleaningUp` | AI cleanup runs | "Cleaning up..." |
| `Pasting` | Defined in the enum and the overlay. The pipeline does not set it. | "Pasting..." |

A start request while the state is `Transcribing`, `CleaningUp` or `Pasting` does not start a recording. The pipeline emits `hotkey-busy`, and the overlay shows "Still working. Try again in a moment." for 1.5 s. Recovery reprocessing holds the app in `Transcribing`, so a dictation cannot start during it.

`set_state` and `get_state` recover a poisoned lock. The settings that hot paths read (`show_overlay`, `sound_cues`, `input_device`, `live_transcript`) have atomic mirrors in `AppState`. `update_settings` updates the mirrors after a successful save.

---

## 6. Detailed Design

### 6.1 IPC Commands (Frontend → Rust)

`lib.rs` registers these commands in `generate_handler!`:

| Group | Commands |
|---|---|
| Recording | `start_recording`, `stop_recording`, `cancel_recording` |
| History | `get_transcriptions`, `delete_transcription`, `clear_transcriptions`, `export_transcriptions_csv_file`, `reveal_csv_export` |
| Recovery | `get_recoverable_recordings`, `recover_recording`, `reveal_recovery_recording`, `delete_recovery_recording`, `get_recovery_notice` |
| Settings | `get_settings`, `update_settings`, `apply_shortcuts`, `reset_settings`, `get_settings_load_error`, `list_input_devices` |
| Permissions | `request_accessibility_permission`, `request_microphone_permission`, `check_all_permissions`, `open_accessibility_settings`, `fix_accessibility_permission`, `open_input_monitoring_settings`, `open_microphone_settings`, `open_url` |
| Key capture | `start_key_capture`, `stop_key_capture` |
| Speech model | `get_asr_backend`, `get_model_status`, `init_asr`, `redownload_speech_model`, `delete_previous_speech_model`, `download_model`, `complete_setup` |
| Speech engine | `get_aws_transcribe_options`, `test_aws_transcribe` |
| Vocabulary | `get_vocabulary_status`, `prepare_vocabulary_model` |
| AI cleanup | `get_llm_status`, `prepare_llm_model`, `repair_llm_runtime`, `delete_llm_model` |
| Cleanup engine | `get_bedrock_cleanup_options`, `test_bedrock_cleanup` |
| Updates | `check_app_update`, `perform_app_update`, `get_update_status` |
| Overlay and shell | `overlay_start_drag`, `dismiss_overlay_error`, `get_overlay_snapshot`, `restart_app`, `reveal_recording_audio`, `open_transcription_history` |

`stop_recording` and `cancel_recording` return after the recording is claimed and its WAV is finalized. The rest of the stop path runs in a spawned task and reports through events.

`apply_shortcuts`, `fix_accessibility_permission` and `open_input_monitoring_settings` have no frontend caller. The contract test lists them as known exceptions.

### 6.2 Tauri Events (Rust → Frontend)

| Event | Emitted when |
|-------|-------------|
| `state-changed`, `overlay-state` | The state or the overlay snapshot changes |
| `recording-started`, `recording-stopped`, `recording-cancelled` | A recording starts, stops or is cancelled |
| `recording-time-warning` | One minute before the 20-minute limit |
| `audio-level` | About 30 times a second during a recording |
| `live-transcript` | During a recording with `live_transcript` on, each time the live text changes. Only the overlay window receives it. The payload is `{ generation, stable, volatile }`, with at most the last 600 characters. |
| `hotkey-busy` | A start request arrives while a dictation is still processed |
| `recording-error`, `transcription-error`, `paste-error`, `history-save-error` | The pipeline reports a `Failure` of that kind |
| `llm-cleanup-status` | The cleanup outcome of a dictation is known |
| `paste-complete` | The text was pasted or copied |
| `transcription-complete`, `history-error` | History saved the entry, or the save failed |
| `history-changed` | Retention removed entries |
| `recovery-recordings-changed` | The list of recordings that wait for recovery changed |
| `asr-init-started`, `asr-init-complete`, `asr-init-error`, `setup-progress` | Speech model preparation and onboarding progress |
| `model-download-progress` | Every 500 ms during a speech model download |
| `llm-download-progress` | Every 2 s during the cleanup model download |
| `llm-preparation-changed` | Cleanup preparation starts or ends, or the task of a cleanup engine change ends |
| `vocabulary-status` | The vocabulary model status changes |
| `update-available`, `update-up-to-date`, `update-check-error`, `update-download-progress`, `update-installed` | App update checks and installs |
| `key-captured`, `key-modifier` | The shortcut recorder receives keys from the native key listener |

### 6.3 Data Models

**`Settings`** (`models.rs`). `Settings::normalize` trims text fields and drops replacement rows that are empty on both sides. `Settings::validate` runs on every save.

| Field | Default | Meaning |
|---|---|---|
| `push_to_talk_shortcut` | `CommandOrControl+Shift+Space` | Hold to record |
| `toggle_shortcut` | `CommandOrControl+Shift+D` | Press to start and stop |
| `cancel_shortcut` | `Escape` | Registered only while recording |
| `open_settings_shortcut` | `CommandOrControl+Shift+Comma` | Opens Settings |
| `*_shortcut_alt` | none | Alternates for push to talk, toggle and cancel |
| `show_overlay` | `true` | Show the recording pill |
| `live_transcript` | `true` | Transcribe during the recording, and show the caption next to the pill |
| `auto_paste` | `true` | Paste, or only copy when off |
| `restore_clipboard` | `true` | Restore the previous clipboard after a paste |
| `restore_focus_before_paste` | `true` | Paste into the app that was in front at the start |
| `launch_at_login` | `false` | Login item |
| `llm_cleanup_enabled` | `false` | AI cleanup |
| `llm_cleanup_mode` | `retype` | `retype`, or the experimental `replace` |
| `dictionary` | empty | Exact replacements, up to 200 rows |
| `vocabulary` | empty | Words for acoustic vocabulary, up to 100 |
| `auto_check_updates` | `true` | Periodic update checks |
| `input_device` | none | cpal device name. None follows the system default. |
| `sound_cues` | `false` | System sounds for start, stop, cancel, busy and error |
| `history_retention_days` | `0` | Delete history older than N days. 0 keeps it. |
| `audio_retention_days` | `0` | Delete kept recordings older than N days. 0 keeps them. |
| `speech_engine` | `local` | `local` (Parakeet Ultra on this Mac) or `aws_transcribe` |
| `aws_transcribe` | `language` `en-US`, no other value | `profile`, `region`, `language` and `vocabulary_name` of the cloud speech engine. The file omits a key that has no value. |
| `cleanup_engine` | `local` | `local` (MiniCPM5 2B on this Mac) or `aws_bedrock`. `llm_cleanup_enabled` still turns cleanup on and off. |
| `aws_bedrock` | `model` `haiku-5.5`, no other value | `profile`, `region` and `model` (`haiku-5.5`, `sonnet-5.5`, `opus-5.5` or `gpt-6.2-sol`) of the cloud cleanup engine. The file omits a key that has no value. |

`validate` rejects empty required shortcuts, shortcuts that do not parse, duplicate shortcuts (alternates and Open Settings included), a push-to-talk key that the release poller cannot watch, retention values above 3,650 days, and a microphone name with control characters or more than 256 characters. It also validates the dictionary and the vocabulary. For the cloud speech engine, it requires a profile when `speech_engine` is `aws_transcribe`. It checks the profile name, the Region, the language and the custom vocabulary name in both modes. For the cloud cleanup engine, it requires a profile when cleanup is on and `cleanup_engine` is `aws_bedrock` ("Choose an AWS profile for AWS Bedrock."). It checks the profile name and the Region of `aws_bedrock` in both modes.

The model no longer has `model_path`, `language` or `max_history`. `persist_settings` still writes them with the fixed values `""`, `"auto"` and `500`, because earlier builds require these keys to parse the file. Without them, a rollback registers no hotkeys.

**`Transcription`** (`models.rs`):

| Field | Meaning |
|---|---|
| `id` | Recording ID (UUID). The WAV file is `sotto_<id>.wav`. |
| `text` | Delivered text: ASR with vocabulary, replacements and accepted cleanup |
| `raw_text` | Original ASR text, present when post-processing changed the text |
| `duration_ms`, `word_count`, `created_at` | Recording facts |
| `saved_at` | Time of the first history save. Retention measures age from here. |
| `cancelled` | The user cancelled the recording |
| `capture_error` | The capture was interrupted. The text covers only the captured part. |
| `llm_cleanup_status` | Cleanup outcome (`Applied`, `Rejected`, `TimedOut`, `Unavailable` and more) |
| `cleanup_suggestion`, `llm_applied` | Fields of earlier versions, still read |

**`ModelStatus`** has `engine`, `initializing`, `error`, `downloaded`, `loaded`, `path`, `name`, `size_bytes`, `integrity_warning`, `notice` and `previous_model`. `engine` is `local` or `aws_transcribe`. In cloud mode, `name` is "AWS Transcribe", `loaded` and `downloaded` are true, `path` is none, and `notice` is "SottoASR sends each dictation to Amazon Transcribe in (region) with the AWS profile (name)." In local mode, the warning is set when a speech model file that was already on disk differs from the manifest. `name` is "Parakeet Ultra (CoreML)" or "Parakeet TDT v3 (CoreML)", and `path` is the folder of the loaded model. `notice` is set while Parakeet Ultra is prepared in the background, and after a fallback to Parakeet TDT v3. `previous_model` (`name`, `size_bytes`) is set while Parakeet TDT v3 is still on disk and Parakeet Ultra is loaded with no file mismatch; the model dashboard then offers to delete it.

**`LlmStatus`** (`get_llm_status`, `prepare_llm_model`, `repair_llm_runtime`) has `enabled`, `busy`, `available`, `unavailable_reason`, `downloaded`, `downloading`, `preparing`, `setup_error`, `loaded`, `model_name`, `model_url`, `download_size_mb`, `model_path`, `last_cleanup_status`, `engine`, `notice` and `cloud_error`. The fields before `engine` keep their meaning in both modes. Their model fields describe the local model, because the Settings window prepares and removes the local model in both modes. Thus `loaded` is true only for a registered sidecar process. `engine` is the saved cleanup engine, `local` or `aws_bedrock`. In Amazon Bedrock mode, `notice` is "SottoASR sends dictation text to Amazon Bedrock in (region) with the AWS profile (name). The model is (model)." `cloud_error` then says why no request can be made, for example "Choose an AWS profile for AWS Bedrock in Settings." In local mode, both are none.

**`OverlaySnapshot`** (`commands/overlay.rs`) is the overlay state that `overlay-state` sends: `revision`, `generation`, `state`, `started_at_ms`, `loading_model`, `caption_below` and `error`. `caption_below` is true when the caption goes below the pill, because the window has no room above it.

---

## 7. Hotkey System

### Registration

`tauri-plugin-global-shortcut` registers the shortcuts. At launch, `setup_hotkeys` registers each shortcut from the in-memory settings on its own. A shortcut that is empty, does not parse, is a duplicate, or cannot be registered is skipped and reported. The other shortcuts stay registered. If the settings file cannot be read, the default shortcuts register.

A settings save that changes shortcuts requires the Idle state. If the new shortcuts cannot be registered, the previous ones return.

### Press-and-Hold Mode

```mermaid
sequenceDiagram
    participant U as User
    participant HK as Shortcut plugin
    participant M as hotkeys/manager.rs
    participant P as pipeline.rs

    U->>HK: Press hotkey
    HK->>M: Pressed
    M->>P: start (generation N)
    Note over M: Poll the key every 33 ms with CGEventSourceKeyState
    U->>HK: Release hotkey
    M->>P: claim_and_finish (generation N)
    M->>P: complete (spawned task)
    P->>P: ASR, vocabulary, replacements, cleanup
    P->>P: paste or copy, then save History
    P->>P: Idle
```

The push-to-talk handler polls the key state with `CGEventSourceKeyState` every 33 ms, starting 100 ms after the press. When the key is up, the recording stops. `Settings::validate` refuses a push-to-talk key that the poller cannot watch. At the 20-minute limit the recording stops even if the key is still held.

### Toggle Mode

The toggle shortcut stops the recording when the state is Recording. Otherwise it starts one. The same `pipeline::start`, `claim_and_finish` and `complete` functions run as in press-and-hold mode.

### Cancel Mechanism

The cancel shortcut (default `Escape`) is registered when a recording starts and unregistered when it stops or is cancelled. Thus `Escape` works normally in other apps.

Cancel pastes nothing. With the local engine, the pipeline still transcribes the recording and saves it in History as cancelled. In cloud mode with `live_transcript` off, the pipeline does not send the recording. With `live_transcript` on, AWS already has the audio up to the cancel, and the pipeline sends nothing more. In cloud mode, History keeps a cancelled entry without text, and the WAV is deleted ([Cloud Speech Engine](#cloud-speech-engine-aws-transcribe)). A cancelled recording that is too short to transcribe leaves an empty cancelled entry.

### Generations

Each recording has a generation number. `claim_recording_end(generation)` ends only that recording. A late key release, an auto-stop timer or a device error from an older recording cannot stop a newer one. The completion step compares both the job ID and the generation before it delivers text.

### Shortcut Recorder

The shortcut recorder in Settings uses a native CGEventTap. The tap is enabled only while a shortcut is recorded. Capture starts only in the Idle state. While it runs, the global shortcuts are unregistered and a recording cannot start. The callback enables the tap again when macOS disables it for a timeout or for user input. If the native tap cannot start, the recorder uses the keyboard events of the Settings window.

---

## 8. Audio Capture Pipeline

### Flow

```mermaid
flowchart LR
    MIC["Selected or default microphone"] --> CPAL["cpal input stream"]
    CPAL -->|"mono f32 at the device rate"| Q["Bounded queue"]
    Q --> W["Disk writer (audio/recovery.rs)"]
    W -->|"checkpoint every 1 s"| WAV["recordings/sotto_ID.wav"]
    W -->|"each written chunk, Live transcript on"| TAP["Audio tap, at most 10 s"]
    TAP --> LIVE["Live transcription (asr/live.rs)"]
    WAV -->|"on stop, when no live transcript is used"| ASR["ASR"]
```

### Device Selection

`start_recording_capture_with_errors` passes `state.input_device` to the cpal backend. The backend always opens a device from `input_devices()`: the named one, or the entry whose name equals the name of the default device. Names are compared after trimming. These devices get the disconnect listener of cpal. cpal 0.16 holds the stream weakly in that listener. With 0.15.3, a microphone opened from the device list continued to run after its stream was dropped. If more than one device has the name of the default device, the backend uses `default_input_device()`, so that it cannot open the wrong one. At stop, the backend pauses the stream before it drops it.

A selected device that is absent is an error: `The microphone "<name>" is not connected. Connect it, or choose another microphone in Settings.` There is no silent fallback to another microphone. `list_input_devices` gives Settings the device names, without duplicates, and marks the default.

### Checks at Start

- If `microphone_authorization()` is `Denied` or `Restricted`, the start fails with an error that names the Microphone pane of System Settings. If it is `NotDetermined`, opening the device makes macOS show its prompt.
- If no device is available, the error is "No microphone is available. Connect a microphone, then try again."
- If the recordings folder is unusable, recording is disabled until the problem is resolved.

### The WAV File

The disk writer is the only code that touches the disk. Audio callbacks only put chunks in the queue. The queue holds up to 10 s of audio at the sample rate of the stream. If more audio waits, the recording stops with "Recording storage could not keep up" instead of dropping speech.

| Point | Action |
|---|---|
| Start | Write the WAV header, `sync_all` the file and the folder |
| Every 1 s | Update the header and `fsync` the data |
| Stop | Append 750 ms of silence, finalize the header, `sync_all` |

Files are mono 32-bit float at the device sample rate. The folder has mode 0700 and each file 0600, opened with `O_NOFOLLOW`. A symlinked folder is refused.

### Audio Tap

With `live_transcript` on, capture opens an `AudioTap` (`audio/recovery.rs`) for the recording. The disk writer moves each chunk into the tap after it wrote the chunk to the WAV file. The live transcription reads the tap ([Live Transcription](#live-transcription)). The tap holds at most 10 s of audio. If the live transcription falls more than 10 s behind, the tap closes. The recording continues, and the pipeline transcribes the file after the stop.

### Stall Watchdog

For a live device, the writer reports a capture error once when no chunk arrives for 5 s before the first chunk, or for 2 s after it. The watchdog uses a monotonic clock that does not advance while the Mac sleeps. Mock backends in tests have no watchdog. A capture error marks the dictation as interrupted: the WAV is kept and nothing is pasted.

### Digital Silence

The writer records whether any sample was not zero. If a recording has at least 4,000 samples and all of them are exactly zero, `finish_recording_capture` deletes the WAV and reports: "The microphone sent only silence. Turn on Microphone access for SottoASR in System Settings > Privacy & Security > Microphone, and check that the microphone is not muted." Recordings with fewer than 4,000 samples are too short to transcribe and are deleted. Errors from `finish_recording_capture` are microphone or storage errors, so the pipeline reports them as recording failures.

### Audio Level Metering

The capture callback computes one RMS level for each 1/30 s of audio, for every size of device buffer. The overlay receives each level as `audio-level`.

The overlay keeps the last 150 levels in a ring buffer and draws the waveform on a canvas. The bars do not move. Each bar shows the level at its own distance behind a position that follows the newest level on every frame. Thus the levels pass through the bars at a steady speed, although they arrive in uneven steps. The bars and the gaps between them are whole device pixels, and the canvas element has the size of its own pixels. As a result, the bars are equally wide and equally spaced on 1× and 2× displays. The height scale follows the loudest level of the last 5 s. Frames run only while a level still moves. With Reduce Motion, the overlay shows a steady row of dots.

### Sound Cues

When `sound_cues` is on, `audio/cue.rs` plays a system sound from `/System/Library/Sounds` through `NSSound`: Tink (start), Pop (stop), Bottle (cancel), Funk (busy) and Basso (error). It never blocks the caller.

### Recording Limit

A recording stops automatically after 20 minutes. The overlay shows a countdown during the last minute.

---

## 9. ASR Engine Integration

### FluidAudio Bridge

`src-tauri/vendor/fluidaudio-rs` is a small, ASR-only Swift bridge with a synchronous C interface. It uses FluidAudio 0.18.3, which SwiftPM fetches at a pinned commit. `build.rs` applies two checksum-guarded patches to the SDK, `model-registry-revision.patch` and `tree-lister-revision.patch`. They make model downloads read the pinned commits instead of `main`. The two earlier patches for vocabulary alignment and CTC tensor access are upstream in 0.18.3 (FluidAudio #961 and #1039). [The bridge README](../../src-tauri/vendor/fluidaudio-rs/README.md) is the reference for the bridge.

FluidAudio 0.18.3 has its own `ModelRegistry.revisionOverrides`, but the bridge does not use it. With a revision other than `main`, the SDK's `ModelCache` deletes local files that the remote listing does not contain, and whole bundles with one mismatching file. That would delete `.sotto-integrity.json` and the copies that a re-download keeps.

| Manifest entry | Model | Repository | Folder | Files |
|---|---|---|---|---|
| `speech` | Parakeet Ultra | `FluidInference/parakeet-ultra-coreml` | `parakeet-ultra` | 18 files, 632 MB |
| `previous_speech` | Parakeet TDT v3 (INT8), kept only for existing installations | `FluidInference/parakeet-tdt-0.6b-v3-coreml` | `parakeet-tdt-0.6b-v3` | 21 files, 483 MB |
| `vocabulary` | CTC 110M | `FluidInference/parakeet-ctc-110m-coreml` | `parakeet-ctc-110m-coreml` | 12 files, 103 MB |

The models are cached in `~/Library/Application Support/FluidAudio/Models/`. The bridge takes the model version from the folder name: `parakeet-ultra` loads as Parakeet Ultra and `parakeet-tdt-0.6b-v3` as Parakeet TDT v3. Both use the same four bundles and the same compute units.

### Model Download and Verification

`model-manifest.json` lists the SHA-256 and size of each file that the bridge loads. `asr/integrity.rs` checks the speech and the vocabulary model with the same policy before CoreML loads anything. A record in `.sotto-integrity.json` keeps the verdict of each file by size, modification time and inode. Thus a file is hashed again only after it changes. This includes a file with a known mismatch, so its warning stays without a new hash at each launch.

- A file is fresh when the current preparation wrote it, that is, it was absent or different when the preparation started. The record saves the files that are present before the first download starts. The model folder is created first for this, and a preparation that cannot save the snapshot stops before it downloads. Thus a preparation that stops early (a quit, a lost network, a read error) is judged against its real start the next time. When the pinned commit changes, every file is judged again, but the rejections and the saved start stay.
- A fresh file that fails the check stops the load and stays on disk. It was never in use, so the next preparation that can download deletes it and fetches it again.
- A file that was already on disk and fails the check still loads, because blocking it gives no protection for a file that is already in use. `ModelStatus.integrity_warning` is set, and Settings offers **Re-download speech model**. Only this confirmed re-download replaces the file.
- `redownload_speech_model` requires the Idle state at its start. It moves the failing files of the speech model, and of the vocabulary model if it was prepared, aside. Then it downloads them at the pinned commit, verifies them, and deletes the moved copies. If the download fails, it moves the copies back and removes `.partial` leftovers. Then it reloads the engine. Dictation continues with the loaded model while the files download. A dictation that starts while the vocabulary files are replaced runs without the vocabulary boost (`model::VOCABULARY_FILES`). The model dashboard shows the progress.
- If the app quits during a re-download, the next preparation moves back every file whose place is empty.

Download and verification run outside the engine lock. The lock covers only loading and compilation. During preparation, `init_asr` emits `model-download-progress` every 500 ms. The progress is the size of the cache folder against the manifest total.

### Speech Model Selection and Upgrade

Earlier versions used Parakeet TDT v3. `asr/model.rs` decides which verified speech model to load, and `FluidAudioEngine::load` reads the selected folder. A model is loadable when the manifest check finds no missing file and no fresh mismatch. Steps 1 and 2 use no network:

1. Parakeet Ultra is loadable: load it.
2. Otherwise Parakeet TDT v3 (`previous_speech`) is loadable: load it, and mark an upgrade as pending.
3. Otherwise download and verify Parakeet Ultra with progress, as on a new installation, and load it.

`is_model_available` is true when the files of either model are present, so an existing installation does not see onboarding again. The app never downloads Parakeet TDT v3 again. It only verifies and loads it.

With an upgrade pending, `init_asr` starts the upgrade in the background and returns. The upgrade downloads and verifies Parakeet Ultra without progress events. Then it waits until the app is Idle, checking twice a second for at most 10 minutes, and reloads the engine with Parakeet Ultra. A dictation that stops during the reload waits for it, then gets its transcript. While Parakeet TDT v3 serves, Settings shows "Ready" and the `notice`.

`parakeet-tdt-0.6b-v3/` and the older `parakeet-tdt-0.6b-v3-coreml/` stay on disk until the user deletes them. The first is the fallback when CoreML cannot load Parakeet Ultra; nothing reads the second. An older app version still loads its `parakeet-tdt-0.6b-v3/` folder and ignores `parakeet-ultra/`. During the change the cache holds both speech models (483 MB and 632 MB), and peak resident memory rises by about 157 MiB (487 to 644 MiB in the LibriSpeech run).

`delete_previous_speech_model` deletes those two folders after a confirmation in the model dashboard, and returns the bytes freed. It deletes only when all of these hold: Parakeet Ultra is the selected model, the engine has a model loaded, and Parakeet Ultra's files pass the manifest check with no missing file and no mismatch. Thus the next start loads Parakeet Ultra without the fallback. The command holds the preparation claim, so `init_asr`, the background upgrade and a re-download cannot select Parakeet TDT v3 during the deletion. It does not take the engine lock. Symbolic links are removed and not followed. The [specification](../specs/2026-11-19-delete-previous-speech-model.md) lists the cases.

### Transcription Flow

`pipeline::transcribe_with_deadline` runs every transcription of a file, including recovery reprocessing. A live transcript that the pipeline uses does not go through it ([Live Transcription](#live-transcription)).

1. If an earlier call missed its deadline and still holds the engine, fail at once with a message to quit and reopen SottoASR.
2. If the model loads, or downloads before its load, wait for it. The wait checks 20 times a second, for at most 5 minutes. In the dictation pipeline, the overlay shows "Loading speech model..." during the wait. After 5 minutes, fail with "Speech model is still loading; your recording was kept."
3. If the load failed, fail at once with that error and "Your recording was kept." If nothing loads the model, fail at once with "Speech model is not loaded; your recording was kept. Open Settings to load it."
4. Otherwise call the engine with a deadline of 60 s plus half the recording length.
5. If the deadline passes, set `asr_stuck` and fail. The blocking call cannot be stopped. It clears `asr_stuck` when it returns.

In every case the audio is kept and the state returns to Idle.

### Live Transcription

With `live_transcript` on, `pipeline::start_live` starts a live task when a recording starts (`asr/live.rs`, `live_job`). It starts only when the speech model is loaded and the engine is not stuck. The task calls `AsrEngine::live`. The engine reads the audio tap and resamples the audio to 16 kHz with `Resampler16k`. A live task belongs to one recording (its generation) and one engine session. A model reload, a change of the speech engine or a new recording ends it.

**Windows.** The local engine runs `run_windows`. It decodes the windows that the long-audio path of the model decodes after the stop, with the same model, while the audio arrives. No second model loads. For Cohere Transcribe 2.0 Nano, the windows are 35 s long and start every 30 s. The SDK's own function merges them on the 5 s overlap. For Japanese and Chinese, the first window is up to 35 s long. Then the chunks are at most 20 s long, and they end at the quietest point (the SDK's rule). The engine uses `live_begin`, `live_decode` and `live_cut` of the [bridge](../../src-tauri/vendor/fluidaudio-rs/README.md).

**Preview passes.** Between complete windows, the task decodes the newest seconds of audio again (about 6 s) for the caption. A preview pass starts when speech arrived, and also after 4 s of audio without a pass. Two passes are at least 400 ms apart, and the passes leave the engine free for more than half of the time. Each update goes to the overlay as `live-transcript`, with the stable text and the volatile text.

**Use of the live transcript.** At the stop, `pipeline::live_result` waits up to 15 s (`LIVE_FINISH_WAIT`) for the task. It uses the live transcript only when all of these conditions are true:

- The task ended without an error within 15 s of the stop.
- The task received every sample of the recording.
- The language and the transcript mode did not change during the recording.
- The engine gives the same text for the file. Cohere Transcribe 2.0 Nano and AWS Transcribe do.

Otherwise `pipeline::complete` transcribes the WAV file, as with the setting off. The WAV file stays the source of truth. No transcript text goes to the log.

**Parakeet models.** SottoASR uses Parakeet Ultra and Parakeet TDT v3 only until Cohere Transcribe 2.0 Nano is downloaded, or when it does not load. Their live text is a preview for the caption: 15 s windows without the vocabulary boost. Their transcript always comes from the file, with the vocabulary boost. The `asr-parakeet` (ONNX) build has no live transcription.

**The file path of Cohere Transcribe 2.0 Nano.** Both paths must give the same text at every microphone rate. Thus the file path now resamples the WAV in Rust (`audio::wav::read_at_16k`, `Resampler16k`). It gives the samples to the bridge (`FluidAudio::transcribe_samples`). Before, the Swift bridge resampled the file with the SDK's `AudioConverter`. Parakeet models still read the file in the bridge.

### Vocabulary

With vocabulary words saved, the bridge also runs the CTC 110M model and returns candidate scores and exact ranges beside the untouched TDT text. The Rust policy in `asr/vocabulary.rs` decides which substitutions are safe. For a recording of 30 s or less, the bridge decodes the audio once and gives the same samples to both models. Longer recordings keep the file path, because the SDK streams them from disk.

Saving a changed, non-empty vocabulary prepares the vocabulary model. Dictation itself never downloads a model. In cloud mode the vocabulary model does not load, and the custom vocabulary of the AWS account applies instead.

### Performance Expectations

On 2026-11-19, on an M2 Pro with 32 GB and CoreML CPU + Neural Engine, Parakeet Ultra had a median time per clip of 59.1 ms and 56.6 ms on the two sets of synthetic clips (Parakeet TDT v3: 58.4 ms and 55.1 ms). On LibriSpeech test-other, its peak resident memory was 644 MiB (Parakeet TDT v3: 487 MiB), and its total decode time was 254 s (Parakeet TDT v3: 225 s). On 2026-09-08, on an M4 with 32 GiB, Parakeet TDT v3 with CPU+ANE had a 62.70 ms warm median on short synthetic clips. The [Parakeet Ultra research](../research/2026-11-19-parakeet-ultra.md) and the [model measurements](../../benchmarks/asr/README.md) give the method and the limits.

### Cloud Speech Engine (AWS Transcribe)

The optional cloud speech engine sends the recording to Amazon Transcribe instead of loading a local model. It is off by default. The [AWS Transcribe specification](../specs/2026-11-20-aws-transcribe-cloud-mode.md) is the reference: it gives the measurements, the decisions, the error texts and the edge cases.

**Settings.** `speech_engine` is `local` (default) or `aws_transcribe`. The `aws_transcribe` object holds `profile`, `region`, `language` (default `en-US`) and `vocabulary_name`. The AWS fields are in their own object, because the settings file still has the legacy top-level key `language`. `normalize` trims the three optional strings and turns an empty value into none.

**Profiles, Regions and languages.** `aws/profiles.rs` lists the profiles of `~/.aws/config` and `~/.aws/credentials`, or of the files that `AWS_CONFIG_FILE` and `AWS_SHARED_CREDENTIALS_FILE` name. It uses the parser of the AWS SDK and puts `default` first. The two cloud engines share this list ([Cloud Cleanup Engine](#cloud-cleanup-engine-aws-bedrock)). `asr/aws_transcribe.rs` holds the Regions of the streaming endpoint table as a constant list. The languages are the language codes of the SDK. The Region in use is `aws_transcribe.region`, or else the Region of the profile. The user selects one language: the engine does not use language identification, because it returned no text for short dictations.

**One engine object at a time.** `AppState.asr_engine` holds one boxed `AsrEngine`. `engine::create_engine(&Settings)` returns `TranscribeEngine` for `aws_transcribe`, else the local engine. `AppState.cloud_speech` records that the installed engine sends audio to a cloud service. In cloud mode no `FluidAudioEngine` exists in the process, and only that type can load Parakeet Ultra or the vocabulary model. Thus no local speech model and no vocabulary model is in memory. `AsrEngine` has no "unload" method: to release the models, the old engine object is dropped, and ARC frees them in the Swift bridge.

**Engine change.** `update_settings` calls `speech::settings_saved` (`commands/speech.rs`). If `speech_engine` changed, or the `aws_transcribe` options changed while the cloud engine is selected, it starts a task that calls `speech::install_engine`. Thus Save does not wait:

1. Take the engine lock. A transcription or a model load that runs finishes first.
2. Make the engine for the settings of this moment, and put it in place of the old one. Set `cloud_speech`.
3. Drop the old engine on a blocking worker.
4. Cloud mode: mark the engine as loaded, clear the load error and emit `asr-init-complete`. Local mode: run `init_asr`, which verifies, downloads if necessary, and loads.

Each task reads the settings when it has the lock, so two fast changes end in the state of the last one. A model load that already runs when the user saves cloud mode cannot stop, because CoreML blocks. It finishes, and then step 2 drops the model. In cloud mode, `init_asr` returns before any preparation, the vocabulary preparation returns at once, `install_vocabulary` on the cloud engine fails, and `get_vocabulary_status` reports `supported: false`.

**The request.** `TranscribeEngine` implements `transcribe_file` as the local engine does, so the pipeline, recovery and the deadline do not change:

1. Open the WAV with `hound`, mix the channels to mono, resample to 16 kHz with `Resampler16k` (`audio/resample.rs`) and convert to 16-bit PCM.
2. Send `StartStreamTranscription` with the language, the sample rate, PCM, and the custom vocabulary name if one is set. The audio stream reads the file while the service accepts data, so the file is never in memory as a whole.
3. Keep the first alternative of each final result. Join the results with a space, or with no separator for Japanese and Chinese.

The request goes over TLS to `transcribestreaming.<region>.amazonaws.com`, with the IAM action `transcribe:StartStreamTranscription`. The engine builds the SDK client at the first request and keeps it. The request has its own time limit, shorter than the deadline of the pipeline, so it ends with its own error and releases the engine. If the request fails before the first result because of a connection error, the engine sends it once more. It does not retry service errors or credential errors.

With `live_transcript` off, the audio goes after the recording ends, not while the user speaks. Thus a recording that the user cancels never leaves the Mac. The cost is the wait: on a 150 s recording the service worked at 4.3 times real time. Thus the wait after a dictation is about a quarter of its length, plus about 0.6 s.

**Live request.** With `live_transcript` on, `TranscribeEngine::live` opens one `StartStreamTranscription` request when the recording starts (`live_request`). `pump_live_audio` sends the audio of the tap while the user speaks, as 16 kHz 16-bit PCM in events of 100 ms. The endpoint, the IAM action, the profile and the Region are the same as for the file. Partial results are the volatile words of the caption. Partial-result stabilization is off. At the stop, the engine sends 750 ms of silence and ends the audio. The final results are the transcript. Thus, after the stop, only the end of the audio remains. No new IAM permission is necessary.

If the live request fails, the pipeline sends the recorded file after the stop, as with the setting off. The causes are no connection, a service error, or a closed tap. Then AWS receives that audio two times, and bills it two times. With the setting on, Settings → Dictation → Speech recognition shows two texts. They say that SottoASR sends the audio while the user dictates, and that AWS has the audio up to a cancel.

**Credentials.** SottoASR stores no AWS credentials. `aws::sdk_config` gives the SDK a `ProfileFileCredentialsProvider` that reads the selected profile only: no environment variables, no instance metadata. The SDK resolves static keys, IAM Identity Center, `credential_process` and assumed roles, and signs the request. A `credential_process` command runs through `/bin/sh` with the environment of the app. An app that Finder starts does not have the `PATH` of the shell, so the command needs its full path. Logs name the profile and the Region, never a key or a token.

**Errors.** One function maps each SDK error to a sentence for the user, for example "AWS profile (name) cannot use Amazon Transcribe. It needs the permission transcribe:StartStreamTranscription." The pipeline shows the text and keeps the recording, as for a local failure. Section 4.6 of the specification lists each text.

**Cancel.** In cloud mode, `pipeline::complete` does not transcribe a cancelled recording. `save_cancelled` writes a cancelled History entry without text, and the WAV is deleted after History saved the entry. With `live_transcript` off, the recording never leaves the Mac. With `live_transcript` on, AWS already has the audio up to the cancel. The pipeline ends the live request at the cancel and sends nothing more. In local mode, a cancelled recording gets its transcript and History keeps the text, as before.

**Commands.** `get_aws_transcribe_options` returns the profiles (name and Region), a profile load error, the Regions (code and name) and the language codes. `test_aws_transcribe(options)` sends one second of silence with the values in the Settings window, before Save, through a new client. It returns the Region and the time, or the error text. It does not touch the installed engine.

### Cloud Cleanup Engine (AWS Bedrock)

The optional cloud cleanup engine sends the cleanup windows of a dictation to a model in Amazon Bedrock instead of the local sidecar. It is off by default. The [AWS Bedrock specification](../specs/2026-11-20-bedrock-cleanup.md) is the reference: it gives the measurements, the decisions, the error texts and the edge cases.

**Settings.** `cleanup_engine` is `local` (default) or `aws_bedrock`. `llm_cleanup_enabled` keeps its meaning: cleanup is on or off. The engine is a second choice. The `aws_bedrock` object holds `profile`, `region` (none: the Region of the profile) and `model` (default `haiku-5.5`). `normalize` trims the two strings and turns an empty value into none.

**Shared AWS code.** The `aws` module holds the code that AWS Transcribe and Amazon Bedrock share:

| Item | Content |
|---|---|
| `aws/profiles.rs` | `AwsProfile` and `list()`, moved from `asr/aws_profiles.rs` |
| `aws::resolve(profile, region, profiles, service)` | The selected profile must be in the AWS files. The Region is the one of the settings, else the one of the profile. The errors name the service. |
| `aws::sdk_config(profile, region, retry)` | rustls with `ring`, `ProfileFileCredentialsProvider` for the selected profile only, and a connection time limit of 10 s |
| `aws::Cause`, `aws::cause(error)` | What an `SdkError` means: a service error with its code and message, a credentials error, a connection error, or another error |
| `aws::credentials_text`, `aws::shortened` | The credentials sentences of both engines |

**Regions, models and inference profiles.** `llm/bedrock.rs` holds 17 Regions and four models: Claude Haiku 5.5, Claude Sonnet 5.5, Claude Opus 5.5 and GPT-6.2 Sol. Each model accepts only requests that name an inference profile. `route(region, model)` returns the geographic profile of the Region if AWS has one for the model, else the `global.` profile:

| Geography | Prefix | Regions | Models |
|---|---|---|---|
| United States | `us.` | `us-east-1`, `us-east-2`, `us-west-1`, `us-west-2` | All four |
| Canada | `ca.` | `ca-central-1` | Haiku 5.5, Sonnet 5.5 |
| European Union | `eu.` | `eu-central-1`, `eu-north-1`, `eu-west-1`, `eu-west-2`, `eu-west-3` | Haiku 5.5, Sonnet 5.5, Opus 5.5 |
| Japan | `jp.` | `ap-northeast-1`, `ap-northeast-3` | Haiku 5.5, Opus 5.5 |
| Australia | `au.` | `ap-southeast-2` | Haiku 5.5, Sonnet 5.5, Opus 5.5 |

The inference profile identifier is the prefix and the model identifier, for example `us.anthropic.claude-haiku-5-5`. A geographic profile keeps the request inside its geography. A global profile lets Amazon Bedrock select any commercial Region. Thus the Region that the user selects decides where AWS processes the text, when AWS has a profile for that. Settings shows the profile and a sentence for the geography before Save, for example "AWS processes the text in the United States." or "AWS can process the text in any commercial AWS Region."

**The backend.** `BedrockCleanup` implements `LlmBackend`, the trait of the sidecar. The planner, the windows, the validator, the deadlines and the status values do not change. `cleanup_batch` sends one Converse request for each window, and all requests of a batch run at the same time. A batch has at most 16 windows, and 16 requests in sequence do not fit the 10 s of a batch. Each request has:

- the inference profile and `maxTokens` 4,096. It has no `temperature`, because all four models reject it.
- the pinned prompt pair of the sidecar, from `llm/cleanup-prompts.json`. A test proves that the hash of this file is `PROMPT_SHA256`.
- for a Claude model, `{"output_config": {"effort": "low"}}` in `additionalModelRequestFields`, because cleanup needs no reasoning.
- a time limit of 10 s, the limit of a local batch.

The backend joins the `text` blocks of the answer and ignores `reasoningContent` blocks. The stop reason `max_tokens`, a missing text, a text longer than 32,000 bytes, throttling or the time limit fails only that window, and its region stays raw. A failure of the credentials, the permission, the request or the connection fails the batch with a sentence for the user. The delivered text is always rebuilt from the source bytes. Thus the model can only cause deletions that the validator authorizes, as the local model can.

The backend builds the SDK client when it is made and keeps it. The SDK retries a request one time. The backend blocks on the requests with the handle of the current Tokio runtime, because the planner already calls a backend on a blocking worker.

**One cleanup backend at a time.** `engine::ensure_running` is the only place that makes a backend. It reads the cleanup engine and the Bedrock options of the saved settings:

| Saved engine | Resident handle | Result |
|---|---|---|
| Local | Local and alive | Use it |
| Local | None, dead, or a Bedrock backend | Drop it. Start the sidecar. |
| Amazon Bedrock | A Bedrock backend with the same options | Use it |
| Amazon Bedrock | A Bedrock backend with other options | Drop it. Make a new one. |
| Amazon Bedrock | The local sidecar | Stop the sidecar. Make a Bedrock backend. |

`ensure_running` also makes a new backend after an error that drops the handle, so a new sign-in works without a restart. `load_locked`, the load of the local model for Settings and app start, calls `ensure_local`, the local half of the factory. It never gets a Bedrock backend. In Amazon Bedrock mode, no path starts the sidecar:

| Path | In Amazon Bedrock mode |
|---|---|
| App start preload (`lib.rs`) | Returns before the preparation |
| Stop-path cleanup and History reprocess (`ensure_running`) | Makes the Bedrock backend |
| Recording-start prewarm (`prewarm_sidecar`) | Sends nothing. If a local sidecar is resident and no operation runs, it stops the sidecar. |
| Settings preparation (`prepare_llm_model`, `repair_llm_runtime`) | Runs only when the user asks for the local engine in the window |

**Engine change.** `update_settings` calls `llm::cleanup_settings_saved(app, previous, current)` (`commands/llm.rs`), which replaces `notify_on_cleanup_preference_saved`. It starts a task if cleanup went off, or if the engine or the Bedrock options changed. The task takes `llm_operation`, reads the settings again, and emits `llm-preparation-changed` so that open windows read the status again:

| Saved state | Action |
|---|---|
| Cleanup off | Stop the resident backend |
| Amazon Bedrock | Stop the resident backend. The next cleanup makes the Bedrock backend. |
| Local, and the previous engine was Amazon Bedrock | Drop the Bedrock backend. Start the preparation of the local model in the background, as app start does. |

A user can prepare the local model in the window while Amazon Bedrock is saved, and then not save. The local sidecar is then resident in Amazon Bedrock mode, until the next recording start or the next cleanup stops it. This is the only time when the setting says Amazon Bedrock and a local cleanup model is in memory.

**Credentials and errors.** As for AWS Transcribe, SottoASR stores no credentials, and the SDK reads the selected profile only. One function maps each cause to a sentence for the user, for example "AWS profile (name) cannot use (model) in Amazon Bedrock. It needs the permission bedrock:InvokeModel and access to the model." No sentence contains the words that `is_zombie_error` looks for. Section 4.6 of the specification lists each text. Logs name the profile, the Region and the model, never a key, a token or dictation text.

**Commands.** `get_bedrock_cleanup_options` returns the profiles (name and Region), a profile load error, the Regions and the models (id and name). Each Region has its code, its name, and for each model the inference profile and the sentence for where AWS processes the text. `test_bedrock_cleanup(options)` sends the fixed sentence "Please um keep this readiness check short." in retype mode through a new backend, with the values in the Settings window, before Save. It returns the Region, the model, the inference profile and the time, or the error text. It does not touch the resident backend.

**Interface.** `settings-cleanup-engine.svelte` in the Dictation tab selects "On this Mac" or "AWS Bedrock". With "AWS Bedrock", it shows the profile, the Region, the model, the route, **Test connection** and the notice. If the user turns cleanup on with AWS Bedrock, no local preparation runs. The model dashboard shows "AWS Bedrock" and hides "Repair cleanup runtime". "Remove cleanup model" is disabled only while cleanup is on with the local engine, so a user of Amazon Bedrock can remove the local model.

---

## 10. Paste-at-Cursor Mechanism

### Delivery Order

`pipeline::deliver` runs after ASR:

1. Apply exact replacements, unless the capture was interrupted.
2. Run AI cleanup with the backend of the saved cleanup engine, if cleanup is on and the capture was not interrupted.
3. Set `last_transcription`.
4. Paste or copy the text, if the capture was not interrupted and the text is not empty.
5. Save the entry in History.
6. Delete the WAV, if the capture was not interrupted and the save succeeded.

If the paste succeeds but the history save fails, the overlay shows `history-save-error` with the path of the kept audio.

### Target Selection

If `restore_focus_before_paste` is on, the target is the app that was in front at the start. If the user switched to another app during the recording, the target is that app. If `restore_focus_before_paste` is off, the paste goes to the app in front.

The pipeline decides at delivery which app is to receive the paste: the target app, or the app in front when there is no target. If that app is SottoASR itself, the pipeline copies the text instead and reports "SottoASR was the active app, so the text was copied instead of pasted."

If `auto_paste` is off, the pipeline only copies the text. If a paste fails, the pipeline copies the text as a fallback and the error card says "Text is on the clipboard".

### Paste Steps (`paste/macos.rs`)

1. Make sure that Accessibility is trusted (`AXIsProcessTrusted`).
2. Write the transcript to the clipboard (see the next section).
3. Wait 30 ms.
4. If the target app is not in front, activate it with `activateWithOptions:` (option 2, without all windows) and wait for it. The fallback is `/usr/bin/osascript`. If the target is already in front, skip this step.
5. Post `Cmd+V` through CGEvent. If the first attempt fails, try once more after 50 ms.
6. Schedule the clipboard restore.

### Clipboard Write and Restore

If `restore_clipboard` is on, `paste/pasteboard.rs` works with `NSPasteboard` directly:

- **Snapshot.** Read every pasteboard item as `(type, bytes)` pairs, one type at a time. If the running total passes 64 MB, abandon the snapshot. One large representation can still be read in full before the limit applies.
- **Transient write.** Write the transcript with `prepareForNewContentsWithOptions:` and `NSPasteboardContentsCurrentHostOnly`, so it does not go to Universal Clipboard. Add the markers `org.nspasteboard.TransientType`, `org.nspasteboard.ConcealedType` and `org.nspasteboard.AutoGeneratedType`, so that clipboard managers skip it.
- **Restore.** After 500 ms, write all items back with their original types, but only if the change count of the pasteboard is still the one after our write. If the user copied something in the meantime, the restore is skipped.
- **No snapshot.** If the snapshot was abandoned, the transcript is written as a normal copy and stays on the clipboard.

If `restore_clipboard` is off, or in copy-only mode, the transcript is a normal copy. A paste that starts while a restore is pending takes that restore over, so the clipboard that the user had before the first paste returns. A paste counts as in flight from its snapshot until its restore is scheduled. At exit, `paste::wait_for_pending_restore` waits up to 800 ms for pastes in flight and for scheduled restores. One lock serializes the pasteboard calls of the module, and the new contents are built before the pasteboard is cleared.

### Requirements

- **Accessibility permission** must be granted in System Settings → Privacy & Security → Accessibility.
- `AXIsProcessTrusted()` can return true before the permission works. At launch, SottoASR also does a functional check with an `AXUIElement` query and logs the result.

---

## 11. Floating Overlay Window

### Design

The overlay is a borderless, transparent, always-on-top pill. `precreate_overlay` creates it hidden at startup, so that the first recording does not take focus. Each time the overlay shows, it gets its frame: 300 × 110 points, or 300 × 190 points with `live_transcript` on. `tauri-nspanel` converts it to an NSPanel with the `NonactivatingPanel` style mask and the floating level. A click on the pill or on its error card does not activate SottoASR. An error card does not take keyboard focus when it appears, so typing continues to go to the app of the user. The overlay window accepts the first click, so a click on a button works at once. A click on the card can give it keyboard focus. The user can drag the pill. SottoASR saves its position in `overlay_positions.json`.

### States

| Phase | Content |
|---|---|
| Recording | Waveform, timer, Stop button and Cancel button. A banner shows "Recording stops in M:SS" during the last minute. |
| Transcribing | "Transcribing...", or "Loading speech model..." while the dictation waits for the model |
| Cleaning up | "Cleaning up...". After 5 s it says that cleanup takes longer than usual. |
| Cleanup result | A badge: "Cleaned", "Original kept", "Cleanup unavailable", "Cleanup failed", "Cleanup timed out" and more. It stays 800 ms for an applied result and 2,000 ms for a failure. |
| Busy | "Still working. Try again in a moment." for 1.5 s |
| Error | A card with a title ("Recording unavailable", "Transcription failed", "Paste failed", "History not saved"), the error, and **Show audio**, **History** or **Dismiss** |

The error card stays until the user dismisses it or starts a new recording. It shows even when `show_overlay` is off. `show_overlay` reads the atomic mirror in `AppState`, so a busy settings lock cannot hide the pill.

The overlay pill keeps its own dark palette, because it floats over arbitrary content. The other windows follow the system appearance through `prefers-color-scheme`.

### Live Caption

With `live_transcript` on, the window has the 110-point region of the pill and 80 points for the caption (`hotkeys/manager.rs`: `PILL_REGION_HEIGHT`, `CAPTION_HEIGHT`, `OVERLAY_HEIGHT`). The caption is above the pill. When the window has no room above the pill on the display, the caption goes below it (`overlay_frame`). A saved position stays the origin of the pill region, so it keeps its meaning on both sides (`pill_origin`). `OverlaySnapshot.caption_below` tells the webview the side.

`live-caption.svelte` shows the words of the `live-transcript` event in at most three lines. Volatile words, which the next update can change, are dimmer. The caption stays while SottoASR transcribes, cleans up and pastes, and goes away with the overlay. The text is never typed or pasted into the target app before the stop. With `show_overlay` off, the backend sends no caption, but the live transcript still makes the paste sooner. The window takes mouse clicks in its whole frame, also where the caption area is empty.

---

## 12. System Tray & Menu

### Tray Icon

The tray icon is a template image. It is created at `RunEvent::Ready`, after the event loop is ready, to prevent duplicate icons ([tauri#9480](https://github.com/tauri-apps/tauri/issues/9480)). The menu opens on a left click.

### Menu

| Item | Behavior |
|---|---|
| Copy Last Transcription | Copies the last transcript of this session |
| View Transcription History | Opens the History window |
| Settings... | Opens the Settings window |
| Check for Updates... / Update Available — `<version>` / Restart to Update | Opens the update window or restarts into the installed update |
| Copy Diagnostics | Copies the app version, the macOS version and the last 100 log lines, with the home folder shown as `~` |
| About SottoASR | Opens the About window |
| Quit SottoASR | Exits the app |

`setup_tray_menu` registers `on_menu_event` once. A refresh only rebuilds the menu, so each click runs its action once.

### Quit During a Dictation

If the state is not Idle, `begin_exit` refuses the exit and a dialog "Finish dictation before quitting" offers **Keep SottoASR Open** and **Quit Anyway**. Quit Anyway sets `force_exit`. If a recording runs, it claims the end of the recording first and finalizes the WAV. If a stop already holds the recording, Quit Anyway waits up to 2 s for that stop to finish the file. The next launch offers the WAV for recovery.

### Updates

The update checker runs 15 s after launch and then every 4 hours, if `auto_check_updates` is on and the settings file loaded. Each check has a 30 s timeout. The update window ignores check events unless it is checking itself, and it moves to the ready state on `update-installed`.

**Restart.** "Restart Now" calls `restart_app`. On macOS it starts a small shell helper in its own process group and then exits the app in the normal way. The helper waits until the app's process has ended (at most 60 s), then starts the bundle with `/usr/bin/open -n` (`relaunch.rs`). Thus LaunchServices starts the new copy as Finder does. Tauri's own restart starts the executable in the bundle as a child of the exiting process. After an update replaced the bundle, macOS refused that child on 2026-11-19 ("Security policy would not allow process" in the system log), so the app closed and did not come back. A child that does start has the old process as its responsible process, and then lacks its Accessibility and Input Monitoring grants. Tauri's restart remains only for a binary outside an `.app` bundle, such as a development build.

---

## 13. Transcription History

### Storage

History is `~/Library/Application Support/com.sottoasr.app/transcriptions.json`. `persistence.rs` writes it atomically with mode 0600. Entries are newest first. The store keeps at most 5,000 entries. An entry that the limit removes also loses its WAV and receipt, unless it is an interrupted entry. The store sets `saved_at` at the first save.

### Deletion and Retention

- `delete_transcription` and `clear_transcriptions` remove the entries and then their WAV files and receipts. The confirmation dialogs say that the kept audio is deleted. When a tombstone receipt is necessary, it is written before the audio is deleted. If the audio delete then fails, that tombstone is removed again, so the recording stays in the recovery list. While another SottoASR instance owns the recordings folder, a history delete removes the entries and leaves the audio.
- `enforce_retention` removes history entries older than `history_retention_days`, measured from `saved_at` (or from `created_at` for entries of earlier versions). It removes the audio of an entry only when the entry was not interrupted. The audio of an interrupted entry follows `audio_retention_days`.
- `enforce_retention` removes recordings older than `audio_retention_days`, by modification time. This includes recordings that wait for recovery.
- Retention runs at startup, every 6 hours, and when a retention setting changes. It runs only in the Idle state and skips silently until the next pass otherwise. It counts a value above 3,650 days as 3,650 days.
- Deletion and retention never touch the active recording, and act only when they get the recovery claim. Thus they cannot remove a file that a reprocess reads.

### Recording Recovery

`commands/recovery.rs` lists every `sotto_<id>.wav` in `recordings/` that has no completed history entry and no receipt, and that is 15 seconds or longer (`MIN_RECOVERY_DURATION_MS`). An interrupted entry does not count as completed. A file with no readable length is also listed, with its error. At launch, SottoASR opens History when recordings wait for recovery or when the previous session did not end cleanly.

A shorter recording is not listed, and it does not open History at launch: to say the words again is faster than to recover them. Its WAV stays in `recordings/`, and `enforce_retention` removes it with the other recordings. This rule also applies to a dictation that failed, for example because Amazon Transcribe did not answer. The error card of the overlay has **Show audio** for that file.

- **Reprocess** transcribes the WAV with `transcribe_with_deadline` and the installed engine, runs cleanup if it is on, and saves the result in History. In cloud mode, this sends the recording to Amazon Transcribe. In Amazon Bedrock mode, cleanup sends the text windows to Amazon Bedrock. It never pastes. It keeps the WAV and writes a receipt, so the recording is not offered again.
- **Show in Finder** reveals the WAV.
- **Delete audio** deletes the WAV and its receipt.
- Older recordings in the system temporary folder are copied into `recordings/`. The originals are not changed. If a legacy copy still exists when a recording is deleted, a tombstone receipt stops the next scan from importing it again.

`recordings/session.state` holds `running` while the app runs and `clean` after a normal exit. A file lock stops a second instance from using the folder.

### History Window

The History window (680 × 760) shows 50 entries per page, newest first, with a search over all history and filters for cleanup results. Each entry can show the original text and the changes. **Export CSV** writes all entries to `~/Downloads/SottoASR-transcriptions-<date>-<uuid>.csv` with mode 0600 and offers **Show in Finder**. Cells that start with `=`, `+`, `-` or `@` get a leading `'`. Relative times refresh every minute.

---

## 14. Permissions Management

### Required Permissions

| Permission | Purpose | How SottoASR asks |
|------------|---------|----------------|
| Microphone | Audio capture | Onboarding **Grant Access**, or the macOS prompt at the first recording |
| Accessibility | Simulated `Cmd+V` | `AXIsProcessTrustedWithOptions` with the prompt option, from onboarding or Settings → Advanced |
| Input Monitoring | Native key listener of the shortcut recorder | Optional. Without it, the recorder uses the keyboard events of the Settings window. |

### Implementation

- `microphone_authorization()` reads the AVFoundation authorization status through the Objective-C runtime and never shows a prompt.
- `request_microphone_permission` returns at once if the status is known. If it is not determined, it opens the default input device to make macOS show the prompt.
- `check_all_permissions` reports Microphone, Accessibility (trusted, and the functional check) and Input Monitoring. "Restart needed" means trusted but not functional.
- `open_url` opens only `https` links whose host is exactly `huggingface.co`, `github.com`, `sottoasr.app`, `docs.aws.amazon.com` or `aws.amazon.com`, without user information. It runs `/usr/bin/open`.
- System tools are started by their full path: `/usr/bin/open`, `/usr/bin/osascript`, `/usr/bin/tccutil`, `/usr/bin/curl`, `/usr/bin/shasum` and `/usr/bin/tar`.

---

## 15. Edge Cases & Error Handling

### Audio Issues

| Scenario | Handling |
|----------|----------|
| Microphone permission denied or restricted | Start fails with an error that names the Microphone pane of System Settings |
| No microphone available | Start fails: "No microphone is available. Connect a microphone, then try again." |
| Selected microphone not connected | Start fails with the device name. No fallback to another microphone. |
| Microphone disconnected or silent during recording | cpal error or watchdog. The dictation is interrupted, the WAV is kept, nothing is pasted. |
| Bluetooth microphone slow to deliver its first buffer | The first-chunk limit is 5 s |
| Input delivers only exact zeros | The WAV is deleted and the silence error names both causes |
| Very short recording (fewer than 4,000 samples) | Deleted. A cancelled short recording leaves an empty cancelled entry. |
| Recording reaches 20 minutes | Stops automatically. A countdown shows during the last minute. |
| Capture queue full | Recording stops with "Recording storage could not keep up" |

### ASR Issues

| Scenario | Handling |
|----------|----------|
| Model still loading | The dictation waits for the model, for at most 5 minutes, then continues. After 5 minutes it fails and the recording is kept. |
| Model not loaded and nothing loads it | Fails at once. The recording is kept. |
| Transcription exceeds its deadline | Recording kept. Later dictations fail at once until the stuck call returns. |
| Freshly downloaded model file fails the manifest | Error. The files are kept and nothing loads. |
| Existing model file differs from the manifest | Loads with a warning. Settings offers a confirmed re-download. |
| Setup fails in onboarding | Onboarding shows the error text and **Try Again** retries in place |
| Background Parakeet Ultra download fails (for example offline) | Parakeet TDT v3 stays in use. No error is shown. The next launch tries again. |
| Background Parakeet Ultra file fails the manifest | Parakeet Ultra is not loadable, and Parakeet TDT v3 keeps serving. The next preparation fetches the file again. |
| Verified Parakeet Ultra files that CoreML cannot load | Parakeet TDT v3 loads if it is on disk, and Settings shows the `notice`. On a new installation the load error is shown. |
| App not Idle within 10 minutes after the background download | No reload. Parakeet Ultra loads at the next launch. |
| Re-download or `init_asr` while the background upgrade runs | Refused by the preparation claim. The model in use is unaffected. |
| Parakeet TDT v3 in use, and one of its files differs from the manifest | Loads with the warning. A confirmed re-download fetches Parakeet Ultra. |
| AWS Transcribe request fails (credentials, permission, Region, connection, time limit) | The error text names the cause. The recording is kept for recovery. |
| Start in cloud mode without a local model on disk | No onboarding and no download. Dictation works. |
| Switch to cloud mode during a local model load | The load finishes, then the engine change drops the model |
| Live transcription falls more than 10 s behind the recording | The audio tap closes. The recording continues, and the file is transcribed after the stop. |
| Live transcription fails, or does not end within 15 s of the stop | The file is transcribed |
| Model reload or speech engine change during a recording | The live task ends. The file is transcribed after the stop. |
| Language or transcript mode changes during a recording | The file is transcribed |
| AWS Transcribe live request fails | The recorded file is sent after the stop. AWS receives and bills that audio two times. |

### Paste Issues

| Scenario | Handling |
|----------|----------|
| Accessibility permission not granted | Paste fails, the text is copied, and the error card says so |
| The app that is to receive the paste is SottoASR | Text is copied instead of pasted |
| Paste succeeds, history save fails | Text is delivered. The overlay shows the save error and the audio path. |
| Clipboard holds more than 64 MB | Snapshot abandoned. The transcript stays on the clipboard. |
| User copies during the 500 ms restore window | Change count differs. The restore is skipped. |
| Quit right after a paste | The exit waits up to 800 ms for the restore |

### Hotkey and Settings Issues

| Scenario | Handling |
|----------|----------|
| A saved shortcut cannot be registered at launch | It is skipped. The others stay registered. Settings opens for review. |
| Invalid settings on save | Save is refused with the reason. Nothing is written. |
| Incomplete replacement row | Save is blocked with an inline message |
| Settings file cannot be read | Default shortcuts register. Settings offers **Back up and reset**, which renames the file to `settings.json.unreadable-<UTC timestamp>` and writes defaults. |
| Shortcut change while recording | Refused until the app is Idle |
| Key capture requested while recording or transcribing | Refused. Shortcuts stay registered. |
| Start request while a dictation is processed | `hotkey-busy`, busy cue, and the "Still working" notice |
| Quit during a dictation | Dialog with **Quit Anyway**. The WAV is finalized and offered at the next launch. |
| App crash during recording | The WAV up to the last checkpoint (about 1 s) is offered at the next launch |

### Cleanup Issues

| Scenario | Handling |
|----------|----------|
| Long dictation reaches the 60 s cleanup limit | No chunk is sent once less than 15 s (the response deadline of one request) is left of the 60 s. Thus cleanup ends within 60 s, and the budget never stops a healthy sidecar. Validated edits apply, the rest stays raw. |
| Sidecar unavailable or a request times out | Dispatch stops. The rest stays raw. |
| Runtime packages differ from the lock | Cleanup loads on the existing runtime, and the preparation returns. Then a separate background sync (at most one per launch, not shown as preparing) rebuilds the runtime from the lock with short pip network limits. The old runtime stays aside until the new one loads, and comes back if the new one does not load. If the sync fails, cleanup continues on the existing runtime. If cleanup does not load on the out-of-date runtime, the preparation rebuilds it at once with the normal pip settings. |
| Quit during setup or a repair | The next preparation removes the unfinished build in `llm-venv.staging` and moves back a runtime that was left aside. A preparation that finds the runtime Ready removes leftover aside copies. |
| Cleanup model download makes no progress for 120 s | The download stops with an error |
| No native arm64 Python 3.11 to 3.14 installed | A pinned standalone Python is downloaded and verified. A partial download that a quit left behind is removed. |
| Amazon Bedrock mode: the credentials, the permission, the request or the connection fails | The batch fails with the error text. The dictation is pasted without cleanup. The next cleanup makes a new backend, so a new sign-in works without a restart. |
| Amazon Bedrock mode: one window is throttled, stops at `max_tokens`, has no text, or passes its 10 s limit | Only that window stays raw. The other windows apply. |
| Amazon Bedrock mode: the profile is not in the AWS files, or the Region of the profile is not in the list | `cloud_error` is set and the status is "Unavailable". The model dashboard shows "Needs attention". |
| Amazon Bedrock mode: start offline | The app starts. A cleanup fails with the connection text, and the dictation is pasted without cleanup. |
| The cloud model rewrites or adds words | The validator rejects the proposal. The text stays as it was. |
| A dictation with nothing to clean, or in another language | No window is sent. Nothing goes to AWS. |
| Switch to Amazon Bedrock during a local cleanup | The save task waits for `llm_operation`. The cleanup ends locally, then the task stops the sidecar. |
| The user prepares the local model in Settings while Amazon Bedrock is saved, and does not save | The sidecar stays resident until the next recording start or the next cleanup stops it |

---

## 16. File Structure

[DEVELOPMENT.md](../../DEVELOPMENT.md) lists the project layout and every Rust module. The main parts:

```
sottoasr/
├── *.html                          # Vite page entries: index, overlay, history, settings,
│                                   # onboarding, about, update
├── src/                            # Svelte frontend: entry scripts and src/lib/
│   └── lib/components/live-caption.svelte  # The live caption of the overlay
├── src-tauri/
│   ├── src/                        # Rust backend
│   │   ├── pipeline.rs             # The only dictation pipeline
│   │   ├── hotkeys/manager.rs      # Shortcuts, overlay panel, TauriEvents adapter
│   │   ├── audio/                  # Capture, WAV writer, cues, resampling
│   │   ├── asr/                    # Engines, model preparation, integrity
│   │   │   ├── live.rs             # Live transcription: windows, preview passes, the task of one recording
│   │   │   └── aws_transcribe.rs   # AWS Transcribe engine (optional, cloud), with the live request
│   │   ├── aws/                    # Shared AWS code: profile list, SDK configuration, error reading
│   │   ├── paste/                  # Paste, pasteboard snapshot and restore
│   │   ├── llm/                    # Cleanup backends, download, planner, validation
│   │   │   └── bedrock.rs          # AWS Bedrock cleanup backend (optional, cloud)
│   │   ├── commands/               # IPC handlers
│   │   │   ├── llm.rs              # Cleanup status and preparation, Bedrock options and test, engine change
│   │   │   └── speech.rs           # AWS options, connection test, engine change
│   │   ├── tray/, updater/         # Menu bar and updates
│   │   └── state.rs, models.rs, persistence.rs, dictionary.rs, process.rs, relaunch.rs
│   ├── sidecar/                    # llm_cleanup.py, requirements.in, requirements.lock
│   ├── vendor/fluidaudio-rs/       # Swift bridge, patches, model-manifest.json
│   │   └── patches/cohere-live-windows.patch  # Makes three Cohere long-audio functions public
│   ├── capabilities/               # default.json, history.json, settings-close.json
│   └── .cargo/                     # config.toml (linker), audit.toml
├── scripts/                        # ci-checks.sh, pre-release-check.sh, probes, tests
│   └── check-live-transcript.py    # Live transcript check on the real speech model
└── docs/designs/architecture.md    # This document
```

---

## 17. Testing Strategy

### Rust Tests (`cargo test`)

| Area | Tests |
|--------|-------|
| Pipeline | The tests drive the production `pipeline.rs` through a collecting `PipelineEvents`. They cover a stale generation, paste before the history save, a history failure after a paste, the own-PID target, the ASR deadline (with a paused clock), busy starts, Quit Anyway and concurrent stop and cancel. |
| Capture | A live backend that stops sending triggers one interrupted capture. A mock backend never does. All-zero capture is an error and removes the WAV. A checkpoint survives an abrupt process exit. |
| ASR | A fresh mismatched file is an error and stays on disk. An existing mismatched file loads with a warning. The manifest and the revision patch agree. |
| Paste | Snapshot and restore of two items with several types on a unique pasteboard. The restore is skipped after a foreign change. An oversized snapshot is abandoned. The transient write carries the three markers. |
| Settings | Duplicate shortcuts and invalid replacement rows are refused. The written file still parses for a build that requires the legacy keys. Reset backs up the file and refuses unless Idle. `open_url` rejects other hosts. The tray handler is registered once. |
| History | Delete and clear remove audio and receipts. Retention removes only expired entries, measures from the save, keeps interrupted audio and never touches the active recording. A deleted legacy recording is not imported again. |
| Cleanup | The lock and the sidecar pins agree. Every lock entry has a hash, and the install requires hashes. A drifted runtime is stale. Repair replaces a runtime whose interpreter link is broken. A stalled download fails after the stall limit. Dispatch stops on a transport failure and on the budget. Repeated number words stay. |
| AWS Transcribe | Settings defaults and rules, the profile list from sample files, the audio source, the error text from built SDK errors, the engine selection and change, cancel in cloud mode. No test calls AWS. |
| AWS Bedrock | Settings defaults and rules, each inference profile route, the prompt hash and the request text, each answer and each error text from built Converse outputs and SDK errors, the engine selection with stand-in backends, the save hook. No test calls AWS. |
| Live transcription | The windows of the live plans are the windows of the batch path for every length. Previews wait for audio that no window covers. The tap gets the audio of the file in order, and a reader that falls behind loses the tap. The pipeline delivers a live transcript without a transcription of the file, and transcribes the file when the live transcript cannot be used. A cloud cancel, a new engine and a new recording stop a live task. |

### Other Tests

| Suite | Command | Covers |
|---|---|---|
| Frontend | `npm test` | Components and stores. `tauri.test.ts` checks every wrapper against `generate_handler!` and every plugin call against the capability files. |
| Sidecar | `python3 -m unittest discover -s src-tauri/sidecar -p 'test_*.py'` | Sidecar protocol and preparation, without a model or the network |
| Scripts | `python3 -m unittest discover -s scripts -p 'test_*.py'` | Workflow pins and secret scopes, the release target check |
| ONNX backend | `cargo test --no-default-features --features custom-protocol,asr-parakeet --lib audio::resample` | Resampler output length and tail at 48 kHz to 16 kHz |
| Swift bridge (manual) | `python3 scripts/check-asr-cache.py`, `python3 scripts/check-vocabulary-cache.py` | Loaders keep every file after a failed load or download; model URLs use the pinned commits |
| Live transcript (manual) | `python3 scripts/check-live-transcript.py` (`--quick` for the short fixtures) | On the real speech model, the live transcript equals the transcript of the recorded file at each sample rate. The full run takes about 20 minutes. |
| Configuration | `bash scripts/ci-checks.sh` | Versions, capabilities, command registration, changelog, website badge |

PR CI (`.github/workflows/ci.yml`) runs all of these except the Swift bridge probes and the live transcript check. It also runs `cargo clippy --all-targets -- -D warnings`, `cargo audit` with the `zip` check, `npm audit --omit=dev`, and an unsigned bundle build. `scripts/pre-release-check.sh` runs the same steps locally.

### Manual Testing Checklist

- [ ] Press-and-hold hotkey activates recording, release transcribes and pastes
- [ ] Toggle hotkey starts recording on first press, stops on second press
- [ ] Escape cancels recording without pasting, and History shows a cancelled entry
- [ ] Overlay pill appears during recording with waveform animation
- [ ] With **Live transcript** on, the caption shows the words next to the pill, and nothing is pasted before the stop. Near the top of the display, the caption is below the pill.
- [ ] Overlay does not steal focus from target application
- [ ] A selected microphone that is unplugged before start gives an error
- [ ] Unplugging the microphone during recording interrupts the dictation and keeps the audio
- [ ] "Copy Last Transcription" copies to clipboard
- [ ] Clipboard contents (text and an image) return after a paste
- [ ] History shows past transcriptions, and delete removes the kept audio
- [ ] Settings can be changed and persist across restart
- [ ] Microphone and Accessibility prompts appear in onboarding
- [ ] App does not appear in Dock (LSUIElement)
- [ ] Paste works in: Terminal, VS Code, Chrome, Safari, Slack, Notes
- [ ] With AWS Transcribe selected, **Test connection** answers, and a dictation is transcribed with **Live transcript** on and off. With the setting off, a cancelled recording is not sent.
- [ ] With AWS Bedrock selected, **Test connection** answers for each model, a dictation is cleaned, and no cleanup sidecar starts

A development build shares the data folder and the global shortcuts of an installed SottoASR. Quit the installed app before manual tests.

---

## 18. Security Considerations

### Privacy

- **Local by default.** In the default configuration, SottoASR sends no recordings or transcript text over the network. Speech recognition runs in the app process. The cleanup sidecar runs with the Hugging Face offline mode on.
- **Optional cloud speech engine.** Only with AWS Transcribe selected, the Rust code sends audio over TLS to the Amazon Transcribe streaming endpoint of the Region. It sends the audio of each dictation, a kept recording that the user recovers, and one second of silence for a connection test. With `live_transcript` on, the audio goes while the user speaks, and a cancelled recording was sent up to the cancel. If the live request fails, the file goes after the stop, so AWS receives that audio two times. With `live_transcript` off, the audio goes after the recording ends, and a cancelled recording is never sent. It never sends History to Amazon Transcribe. By default, AWS can keep the audio to improve its services, unless an AWS Organizations opt-out policy applies. The Settings notice says so.
- **Live caption.** The caption shows the live text on screen, next to the pill. The text goes only to the overlay window, with at most the last 600 characters: the adapter sends the event to that window, and no other window listens for it. The live transcription writes no transcript text to the log or to disk.
- **Optional cloud cleanup engine.** Only with cleanup on and Amazon Bedrock selected, the Rust code sends text over TLS to the Amazon Bedrock runtime endpoint of the selected Region (`bedrock-runtime.<region>.amazonaws.com`, action `bedrock:InvokeModel`). It sends the windows of a dictation text that can change, after the dictation ends, and the same for a recording that the user reprocesses. A connection test sends one fixed sentence. It never sends audio, History, vocabulary words, replacement rules, a cancelled recording, or a text with nothing to clean. AWS processes the text in the geography of the inference profile, or in any commercial Region for a global profile. Settings shows which.
- **Data use by Amazon Bedrock.** Model providers have no access to the prompts and the completions. For OpenAI models such as GPT-6.2 Sol, Amazon Bedrock keeps traffic that its classifier flags for up to 30 days, for automated abuse detection. The Settings notice says so for GPT-6.2 Sol. AWS bills the input and output tokens.
- **What comes back from Amazon Bedrock.** A proposal. The validator authorizes deletions only, and the delivered text is rebuilt from the source bytes. A model that follows an instruction in the dictation cannot put its answer into the text.
- **AWS credentials.** SottoASR stores none, for either cloud engine. The AWS SDK for Rust reads the AWS files of the user, and can run a `credential_process` command from them with the rights of the user, as the AWS CLI does.
- **Network requests.** The app connects to GitHub for update checks and downloads, and for the standalone Python when no Python 3.11 to 3.14 is installed. It connects to Hugging Face for the speech, vocabulary and cleanup models, and to PyPI for the cleanup runtime. With AWS Transcribe or AWS Bedrock selected, it also connects to AWS. [SECURITY.md](../../SECURITY.md) lists each request and when it happens.
- **Pinned downloads.** The speech and vocabulary models are pinned to fixed commits and verified against `model-manifest.json`. The cleanup model is pinned to one revision and each file is verified by SHA-256. The runtime installs only wheels whose SHA-256 matches `requirements.lock`. The standalone Python is pinned by URL and SHA-256, and extracted only after the hash matches. App updates are verified against the signing key in the app.
- **No telemetry.** No analytics, crash reporting or usage tracking.
- **Clipboard.** The transient transcript is excluded from clipboard history and from Universal Clipboard. Restored items keep their original types, including sensitivity markers.
- **Data on disk.** Settings, history, recordings and CSV exports are written with owner-only permissions. The recordings folder is 0700. History and recordings are not encrypted. Retention deletes data only after the user selects a period or confirms a delete dialog that names the audio.

### Webview Restrictions

- The content security policy allows connections only to the app itself (`connect-src 'self' ipc: tauri: asset: https://asset.localhost`). Only Rust code connects to AWS.
- `capabilities/default.json` grants only `core:default`, `core:window:allow-close` and `log:default` to all windows. `history.json` adds clipboard text writes for the History window. `settings-close.json` adds `allow-destroy` for the Settings window.
- Application commands can be called from every window. All windows load first-party content under the same policy.

### Process Safety

- The cleanup runtime runs `python -I` with a cleared environment. Python is found only in fixed install locations (Homebrew, `/usr/local`, MacPorts, python.org, `~/.local/bin`) or in the provisioned folder, never on `PATH`. The probe accepts only a native arm64 Python 3.11 to 3.14.
- Child processes (sidecar, downloads, `curl`) are owned by the app, so a quit stops them.
- Unsafe code is used for FFI with macOS APIs (CGEvent, NSPasteboard, AVFoundation, Accessibility) and libc.

### Supply Chain

- Both workflows pin each action to a full commit SHA. Secrets are declared only in the steps that sign the app.
- `cargo audit` runs in CI. `src-tauri/.cargo/audit.toml` ignores six `zip` advisories, because `zip` is built only for Windows. CI fails if `cargo tree -i zip --target aarch64-apple-darwin` prints a dependency. The fixed `zip` needs Tauri 2.12, so Tauri stays on 2.11 for now.
- `npm audit --omit=dev` blocks both workflows.
- The AWS SDK for Rust and its HTTP stack add 43 crates: 42 for AWS Transcribe, and `aws-sdk-bedrockruntime` (Apache-2.0) for Amazon Bedrock. `cargo audit` covers them. The SDK clients use `ring`, so the app links no second TLS library.

---

## 19. Performance Targets

| Metric | Target | Measurement |
|--------|--------|-------------|
| Memory (idle) | <50 MB | Activity Monitor RSS |
| Memory (recording) | <150 MB | Activity Monitor RSS |
| Memory (transcribing) | <300 MB | Activity Monitor RSS, without the cleanup sidecar |
| CPU (idle) | <0.1% | Activity Monitor |
| Startup time | <1 second | Time from launch to tray icon visible |
| Recording latency | <50 ms | Time from hotkey press to audio capture start |
| Transcription latency (local engine) | <1.5s for 10s audio | Time from recording stop to text pasted, without cleanup |
| Bundle size | <15 MB (without model) | Built .app size |
| Speech model size | 632 MB | Parakeet Ultra CoreML bundles (`model-manifest.json`) |

The paste path waits 30 ms after the clipboard write and 50 ms after `Cmd+V`. It waits for activation only when the target app is not in front. With AWS Transcribe and `live_transcript` off, the wait after a dictation is about a quarter of its length, plus about 0.6 s. With `live_transcript` on, only the end of the audio remains after the stop. With AWS Bedrock, one cleanup window took a median of about 0.7 s with Claude Haiku 5.5, Claude Sonnet 5.5 or GPT-6.2 Sol, and about 1.5 s with Claude Opus 5.5 (`us-west-2`, 2026-11-20). The windows of a batch go at the same time.

A measurement on an Apple M2 Pro with Cohere Transcribe 2.0 Nano and `live_transcript` on gave these values (2026-12-10, 16 kHz audio). The text of a dictation of 253 s came 0.7 s after the stop, and a transcription of the recorded file took 9.0 s. For a dictation of 52 s, the times were 1.0 s and 1.7 s. A dictation of 8 s has no gain (0.4 s and 0.3 s). The specification has the complete table.

---

## 20. Cross-Platform Support

The `asr-parakeet` feature replaces FluidAudio with parakeet-rs on ONNX Runtime. It downloads the ONNX model (`istupakov/parakeet-tdt-0.6b-v3-onnx`) from a pinned Hugging Face commit and checks the size and SHA-256 of each file. `transcribe_file` reads the WAV, resamples it to 16 kHz with rubato and reports the real duration. PR CI type-checks this feature and runs its resampler tests. The release build does not include it.

```bash
cargo tauri build --no-default-features --features custom-protocol,asr-parakeet
```

The rest of the app (capture, paste, the overlay, the tray and the cleanup sidecar) uses macOS APIs. A port to another platform needs new implementations of these parts.

---

## Review Notes

These notes record the review passes of the original design (version 1, March 2026). Later versions changed many of the designs that they discuss.

### Review Pass 1 — Assumption Validation
**Completed 2026-03-20.** Found 2 invalid, 5 partially validated, 7 validated assumptions. Key fixes applied:
- ❌ Fixed parakeet-rs API: `Recognizer` does not exist → use `ParakeetTDT::from_pretrained()` and `transcribe_samples()`
- ❌ Fixed overlay focus-stealing: Tauri's `focus: false` broken on macOS → must use NSPanel/native window manipulation
- ⚠️ Corrected WER (6.34% not 6.05%), model size (~670 MB not ~600 MB), RTF estimates (~20-30x CPU)
- ⚠️ Noted `cocoa`/`objc` crates deprecated → switched to `core-graphics`/`core-foundation`
- ⚠️ Noted rubato 1.0 and cpal 0.17 available; keeping 0.16/0.15 for ecosystem stability
- ⚠️ Added `skipTaskbar` has no macOS effect → use `ActivationPolicy::Accessory`
- Added parakeet-rs 4-5 minute model audio length limit documentation

### Review Pass 2 — Completeness & Consistency
**Completed 2026-03-20.** Found 17 missing elements, 7 contradictions, 10 undefined terms, 10 flow gaps. Key fixes applied:
- Added AppState struct definition and ModelStatus Rust struct
- Fixed `stop_recording` to return `()` (transcription is async via events)
- Added missing events: recording-cancelled, paste-complete/error, model download lifecycle
- Fixed overlay visibility contradiction: stays visible during Transcribing (spinner mode)
- Added glossary defining TCC, WER, RTF, LSUIElement, NSPanel, template image, FIFO
- Fixed "ring buffer" terminology to "pre-allocated Vec<f32> buffer"
- Added cross-mode hotkey conflict handling and Escape priority rules
- Clarified network access: only for model download, never for audio/text
- Clarified vanilla Svelte (not SvelteKit) with Vite multi-page entries
- Added model loading latency handling (what happens when model not yet loaded)

### Review Pass 3 — Clarity & Actionability
**Completed 2026-03-20.** Found 5 vague phrases, 10 implementability issues, 4 coherence issues, 8 missing files, 7 code sample issues. Key fixes applied:
- Fixed SvelteKit→vanilla Svelte project layout (removed routes/, added multi-page HTML entries)
- Fixed AppState to use tokio::sync::Mutex for async fields, crossbeam channel for audio
- Fixed WER inconsistency (6.05%→6.34% in all locations)
- Fixed Svelte 5 waveform code to use $state() rune
- Committed to direct NSWindow FFI approach (rejected tauri-nspanel as unnecessary dependency)
- Added TypeScript ModelStatus.loaded field
- Specified 14 waveform bars with documented design rationale

---

## Implementation Status

| Component | Status | Notes |
|-----------|--------|-------|
| Rust backend | ✅ Complete | One pipeline in `pipeline.rs`, Tauri adapter in `hotkeys/manager.rs` |
| Svelte frontend | ✅ Complete | Seven windows, components call the wrappers in `tauri.ts` |
| ASR — FluidAudio (macOS) | ✅ Complete | CoreML/ANE, pinned and verified models |
| ASR — parakeet-rs (cross-platform) | ✅ Complete | ONNX Runtime CPU, feature-flagged, pinned and verified model |
| ASR — AWS Transcribe (cloud, optional) | ✅ Complete | Off by default. AWS profile of the user, no local model in memory |
| Audio capture pipeline | ✅ Complete | Microphone selection, private WAV checkpoints, stall watchdog |
| Paste at cursor | ✅ Complete | CGEvent `Cmd+V`, full clipboard snapshot and restore |
| AI cleanup | ✅ Complete | Python sidecar, hash-locked runtime, pinned MiniCPM5 2B |
| AI cleanup — AWS Bedrock (cloud, optional) | ✅ Complete | Off by default. AWS profile of the user, four models, no sidecar and no cleanup model in memory |
| System tray + menu | ✅ Complete | Copy Last, History, Settings, Updates, Diagnostics, About, Quit |
| Floating overlay | ✅ Complete | Canvas waveform, busy notice, error card, non-activating panel |
| Onboarding flow | ✅ Complete | Permissions, model download with progress, error and retry |
| Transcription history | ✅ Complete | JSON store, retention, recovery, CSV export |
| Settings | ✅ Complete | Four tabs, validation on save, Back up and reset |
| Production build | ✅ Complete | Signed and notarized `.app` and `.dmg` |

### Deviations from Original Design

| Area | Original Plan | Actual Implementation | Reason |
|------|--------------|----------------------|--------|
| ASR engine | parakeet-rs only | FluidAudio (default) + parakeet-rs (feature flag) | FluidAudio uses CoreML/ANE for vastly better performance on macOS |
| Waveform rendering | CSS DOM bars | Canvas 2D with ring buffer | DOM bars caused layout reflow; Canvas is 60fps smooth |
| Dynamic range | Fixed amplification | Rolling-window normalization with sqrt curve | Fixed gain caused clipping or invisible bars |
| Overlay | Direct NSWindow FFI | `tauri-nspanel` non-activating panel | Not recorded |
| Window management | All windows created at startup | On-demand creation with `ActivationPolicy` switching | Accessory policy hides windows; must switch to Regular temporarily |
| Routing | SvelteKit routes | Vite multi-page with root HTML entries | Vanilla Svelte + Vite simpler than SvelteKit for desktop app |
| Svelte stores | `.ts` files | `.svelte.ts` files | `$state()` runes only compiled in `.svelte` and `.svelte.ts` files |
| macOS interop | `cocoa` + `objc` crates | `core-graphics` + `core-foundation` | `cocoa`/`objc` are deprecated |
| Storage | `tauri-plugin-store` | JSON files with atomic writes (`persistence.rs`) | Crash-safe writes and owner-only permissions |
| Audio buffer | In-memory buffer | Private WAV file with checkpoints | Recovery after a crash or a failed transcription |
| Clipboard restore | Text only | Every item and type, through `NSPasteboard` | Images and files were lost after a paste |
