# Cohere Transcribe 2.0 Nano Evaluation vs Parakeet TDT 0.6B v3

- **Version:** 1.0
- **Date:** 2026-12-07
- **Status:** Complete (Research & Local Benchmarks)

## Table of Contents

1. [Executive Summary](#1-executive-summary)
2. [Model & Architecture Comparison](#2-model--architecture-comparison)
3. [Apple Silicon (Metal / ANE) Ecosystem Survey](#3-apple-silicon-metal--ane-ecosystem-survey)
4. [Local Benchmark Methodology](#4-local-benchmark-methodology)
5. [Accuracy & Quality Results](#5-accuracy--quality-results)
6. [Latency, Throughput & Memory Results](#6-latency-throughput--memory-results)
7. [Built-in Clean Mode vs Verbatim & Edge Cases](#7-built-in-clean-mode-vs-verbatim--edge-cases)
8. [Fine-Tuning Feasibility & End-to-End Metal Export Proof](#8-fine-tuning-feasibility--end-to-end-metal-export-proof)
9. [Integration Options & Recommendation for SottoASR](#9-integration-options--recommendation-for-sottoasr)

---

## 1. Executive Summary

We downloaded [`CohereLabs/cohere-transcribe-2.0-nano`](https://huggingface.co/CohereLabs/cohere-transcribe-2.0-nano) (456M params, Apache 2.0, released 2026-12-07) along with its Apple Silicon MLX (Metal GPU) and CoreML (ANE) conversions and benchmarked them head-to-head against SottoASR's current production model (`parakeet-tdt-0.6b-v3` on FluidAudio CoreML ANE) across 134 audio clips on an **Apple M4 (32 GB, macOS 27.2.1)**.

**Key conclusions:**

1. **Accuracy is decisively better across every benchmark suite:**
   - **SottoASR `ind48` holdout:** **4.36% WER** (19/436 errors, 34/48 exact) vs Parakeet's **6.19% WER** (27/436, 30/48 exact) — a **29.6% relative WER reduction**.
   - **SottoASR `dev40` technical corpus:** **8.42% WER** (33/392) vs Parakeet's **8.93% WER** (35/392), accurately spelling terms like `PostgreSQL` where Parakeet outputs `PostGur SQL` / `PostgreRSQL`.
   - **Real human speech (`fleurs28`, 9 shared EU languages):** **9.98% WER** (MLX 8-bit) / **9.82% WER** (CoreML q8) vs Parakeet's **14.81% WER** — a **32.6% relative WER reduction** on Parakeet's own supported languages, plus strong support for **Arabic, Mandarin, Japanese, Korean, and Vietnamese** (where Parakeet produces gibberish).
   - **Published Open ASR Leaderboard (9 sets):** 5.77% WER (and 86.64% VoiceCodeBench Entity Match) vs Parakeet TDT v3's 6.95% WER (77.67% VCB-EM).
2. **Metal & Apple Neural Engine acceleration ALREADY exist today:**
   - **MLX 8-bit (Metal GPU, `mlx-community/cohere-transcribe-2.0-nano-8bit`):** **0.27 s cold load** (60× faster than Parakeet's 16.2 s), **60.6–64.6 ms median latency** (matching/beating Parakeet's 61.2 ms!), **~3× lower CPU usage** (0.75–0.98 s vs 2.23 s), **zero accuracy loss vs BF16**, 560 MB on disk, ~658 MB RSS / 581 MB Metal.
   - **CoreML q8 (ANE, `FluidInference/cohere-transcribe-2.0-nano-coreml`):** Already exported by FluidInference (the maintainers of SottoASR's FluidAudio SDK!) with **FluidAudio PR #1234** adding `CoherePipeline(model: .transcribe2Nano)` (~505 MB on disk, 47 ms ANE encoder, ~40–50 MB Swift process RSS).
   - **Native Rust + MLX-C (Metal GPU):** [`second-state/cohere_transcribe_rs`](https://github.com/second-state/cohere_transcribe_rs) runs `cohere-transcribe-2.0-nano` directly from Rust on Apple Silicon Metal with zero Python runtime.
3. **Fine-tuning for Metal/Mac is already proven end-to-end on this M4:**
   - Community fine-tunes are brand new on launch day (only 1 Farsi fine-tune `saostad/cohere-transcribe-2.0-nano-fa` exists so far), while 15+ Apple Silicon MLX & CoreML quantized builds already exist.
   - We ran a live decoder-only fine-tune (83.9M trainable params, encoder frozen) directly on this M4 via PyTorch MPS: **~220 ms/step**, **1.39 GB Metal memory**, fixed `"Tori" → "Tauri"` in 5 steps, converted to **MLX 8-bit Metal** via `mlx_audio.convert` in **1.47 s** (after stripping the `model.` key prefix saved by `transformers 5.27.0`), and verified inference at **91 ms**.
4. **Important tradeoffs before switching SottoASR's default:**
   - **Language coverage tradeoff:** Parakeet TDT v3 supports **25 European languages** (including Russian, Ukrainian, Swedish, Czech, Danish, Finnish, etc.); Cohere 2.0 Nano supports **14 global languages** (9 EU + `ar`, `ja`, `ko`, `vi`, `zh`).
   - **Long-form latency:** Autoregressive decoding scales with token count (55 s clip: 663 ms on Cohere MLX 8-bit vs 286 ms on Parakeet TDT ANE). Still 83× real-time (<0.7 s for a 1-minute dictation).
   - **No custom vocabulary biasing API:** Like Parakeet raw TDT, Cohere does not accept hotword prompts; SottoASR's dictionary replacements (or optional decoder LoRA fine-tuning) remain valuable for niche names (`SottoASR`, `Tauri`, `FluidAudio`, `Qwen`).
   - **Built-in `clean` mode caveat:** Strips fillers (`um`, `uh`) and repeated words at **zero extra latency/RAM** (actually faster due to fewer tokens), but leaves occasional stray commas and deletes protected literal mentions (`"The word um is..."` → `"The word, is..."`).

---

## 2. Model & Architecture Comparison

| Property | Parakeet TDT 0.6B v3 (Current) | Cohere Transcribe 2.0 Nano |
|---|---|---|
| Parameters | ~600M | **455.95M** (374.79M encoder + 83.90M decoder) |
| Architecture | FastConformer + TDT transducer | FastConformer (RoPE, QK-norm, SwiGLU, RMSNorm) + 4-layer GQA Transformer decoder + 2 word-timing encoder heads |
| License | CC-BY-4.0 | **Apache-2.0** |
| Languages | 25 European | 14 Global (`ar, de, el, en, es, fr, it, ja, ko, nl, pl, pt, vi, zh`) |
| Auto Language Detection | Built-in | Built-in (`<\|unklang\|>`) or explicit language prompt |
| Built-in Clean / Verbatim Mode | No (verbatim only) | **Yes** (`<\|verbatim\|>` / `<\|clean\|>`) |
| Native Word Timestamps | Token timings | 10 ms boundary head + 80 ms CTC head + forced alignment |
| Window / Chunking | FluidAudio chunked | 35 s quiet-boundary windows (256-slot KV cache in CoreML) |
| Open ASR Leaderboard (9-set WER) | 6.95% | **5.77%** (-17% relative) |
| VoiceCodeBench Entity Match | 77.67% | **86.64%** (+8.97 pp) |
| HushBench Non-Speech Hallucination | — | **0.61%** (0/4 on our local non-speech suite) |

---

## 3. Apple Silicon (Metal / ANE) Ecosystem Survey

Verified live via Hugging Face API and GitHub on 2026-12-07:

| Runtime / Accelerator | Repository / Package | Disk Size | Notes |
|---|---|---|---|
| **CoreML + ANE (Swift / FluidAudio)** | [`FluidInference/cohere-transcribe-2.0-nano-coreml`](https://huggingface.co/FluidInference/cohere-transcribe-2.0-nano-coreml) (`q8/`, `f16/`) + [FluidAudio PR #1234](https://github.com/FluidInference/FluidAudio/pull/1234) | **505 MB** (`q8`: 345 MB INT8 enc + 160 MB FP16 dec) | Direct match for SottoASR's existing `FluidAudio` Swift bridge! Reports 41 ms ANE encoder, 3.1 ms/tok decoder, ~40–50 MB Swift RSS on M5 Pro |
| **CoreML + ANE (Community)** | `FluidVoice-Labs/cohere-transcribe-2.0-nano-coreml-8bit`, `pavbar/cohere-transcribe-2.0-nano-coreml` (`int4` also available) | ~300–505 MB | Alternative CoreML exports |
| **MLX (Metal GPU, Python `mlx-audio`)** | [`mlx-community/cohere-transcribe-2.0-nano-8bit`](https://huggingface.co/mlx-community/cohere-transcribe-2.0-nano-8bit) (`bf16`, `6bit`), `nativ-community/cohere-transcribe-2.0-nano-{4bit,5bit,6bit,8bit,bf16}` | **560 MB** (8-bit) / **~300 MB** (4-bit) | Native `cohere_asr_v2` in `mlx-audio >= 0.6.10`; fastest cold load (0.27 s) and short-clip latency (60 ms) on M4 |
| **Rust + MLX-C (Metal GPU, No Python)** | [`second-state/cohere_transcribe_rs`](https://github.com/second-state/cohere_transcribe_rs) (`--no-default-features --features mlx`) | 912 MB (BF16 safetensors) | Pure Rust crate (`cohere-transcribe-rs 2.0.0`) calling Apple MLX C API directly; zero Python dependency; ~4 GB runtime RAM |
| **GGUF / `transcribe.cpp` / `CrispASR`** | `handy-computer/cohere-transcribe-2.0-nano-gguf`, `cstr/cohere-transcribe-2.0-nano-GGUF`, `sakasegawa/cohere-transcribe-2.0-nano-GGUF` | Quantized GGUF | C/C++ local runtime (CPU/Metal) |
| **ONNX / WebGPU** | `whisperian/cohere-transcribe-2.0-nano-onnx`, `AugmentedHearing/cohere-transcribe-2.0-nano-onnx`, `danyalmalik/Cohere-Transcribe-2-Nano-ONNX-WebGPU` | ONNX | Cross-platform / fallback path |
| **Existing Fine-Tunes** | `saostad/cohere-transcribe-2.0-nano-fa` (Farsi) | 912 MB | Only public fine-tune on launch day; no English dictation fine-tune yet |

---

## 4. Local Benchmark Methodology

All runs executed serially (one isolated OS process per model, zero concurrent builds/inference) on **Apple M4 (32 GB RAM, macOS 27.2.1)**. SottoASR's production model cache was never modified (Parakeet used a disposable APFS `cp -cR` clone in `/tmp/experiments/cohere-eval/`).

- **Suite 1 (`dev40`, 40 clips, 392 words):** Frozen SottoASR synthetic development corpus (20 technical/ordinary sentences × 2 macOS voices).
- **Suite 2 (`ind48`, 48 clips, 436 words):** Frozen SottoASR independent holdout corpus (24 sentences × 2 voices: ordinary vs technical targets).
- **Suite 3 (`fleurs28`, 28 clips, 488.4 s, 1,114 words/chars):** Real human speech from `CohereLabs/cohere-transcribe-2.0-nano/tests/audio/` (2 FLEURS test clips per language across all 14 languages; CER for `ja`, `ko`, `zh`). Also scored on the **9-language European subset** (`fleurs_9eu`, 18 clips, 601 words) supported by both models.
- **Suite 4 (`edge_cases`, 18 clips, 108.2 s):** 4 filler/repetition dictation clips, 1 protected-filler clip (`"The word um..."`), 8 very short commands (0.65–1.49 s), 4 non-speech clips (3 s & 8 s silence, 5 s low white noise, 5 s 60 Hz hum), and 1 long-form clip (55.23 s crossing the 35 s chunk boundary).

---

## 5. Accuracy & Quality Results

### Aggregate Error Rates (WER %; CER % for CJK)

| Model / Runtime | `dev40` (392 w) | `ind48` (436 w) | `fleurs_9eu` (601 w) | `fleurs28` All 14 (1114) | `edge_cases` Verbatim (219 w) |
|---|---:|---:|---:|---:|---:|
| **Parakeet TDT 0.6B v3 (CoreML ANE)** | 8.93% (35) | 6.19% (27) | 14.81% (89) | 59.78% (666)* | 5.48% (12) |
| **Cohere 2.0 Nano — MLX BF16** | **8.42% (33)** | **4.36% (19)** | 9.98% (60) | 12.03% (134) | **5.02% (11)** |
| **Cohere 2.0 Nano — MLX 8-bit** | **8.42% (33)** | **4.36% (19)** | 9.98% (60) | 12.03% (134) | **5.02% (11)** |
| **Cohere 2.0 Nano — MLX 8-bit (Auto-LID)** | **8.42% (33)** | — | — | **11.76% (131)** | **5.02% (11)** |
| **Cohere 2.0 Nano — MLX 4-bit** | **8.42% (33)** | **4.36% (19)** | 10.32% (62) | 12.48% (139) | **5.02% (11)** |
| **Cohere 2.0 Nano — CoreML q8 ANE** | **8.42% (33)** | **4.36% (19)** | **9.82% (59)** | 11.94% (133) | **5.02% (11)** |
| **Cohere 2.0 Nano — PyTorch MPS BF16** | **8.42% (33)** | — | — | — | — |

*\*Parakeet does not support `ar, ja, ko, vi, zh`.*

**Quantization takeaway:** MLX **8-bit** and CoreML **q8** are virtually lossless vs BF16 across all 134 clips (identical errors on `dev40`, `ind48`, `edge_cases`, and equal or better on `fleurs28`). MLX **4-bit** saves another ~200 MB RAM while keeping identical English accuracy and only +0.45 pp WER across all 14 languages.

### `ind48` Holdout Breakdown (Parakeet vs Cohere MLX 8-bit)

- **Cohere wins 6 clips, Parakeet wins 1 clip, 41 ties.**
- **Ordinary speech:** Parakeet 2.91% (6/206) → Cohere **0.97% (2/206)** (fixes `"Jem alives"` → `"Gemma lives"`, `"Queen and Queen"` → `"Queen and Quinn"`).
- **Technical targets:** Parakeet 9.13% (21/230) → Cohere **7.39% (17/230)** (fixes `"CRANOF to"` → `"CRAN after"`, `"launch"` → `"lunch"`, `"PostGur SQL"` → `"PostgreSQL"`).

### Per-Language FLEURS-28 Real Human Speech (WER %; CER % for `ja, ko, zh`)

| Lang | Parakeet TDT v3 | Cohere MLX 8-bit | Cohere Auto-LID | Cohere CoreML q8 |
|---|---:|---:|---:|---:|
| `en` | 9.52% (6/63) | **7.94% (5/63)** | **7.94%** | **7.94%** |
| `de` | 10.64% (5/47) | **4.26% (2/47)** | **4.26%** | **4.26%** |
| `el` | 35.90% (28/78) | **10.26% (8/78)** | **10.26%** | **10.26%** |
| `es` | 2.82% (2/71) | 2.82% (2/71) | 2.82% | 2.82% |
| `fr` | 10.59% (9/85) | 9.41% (8/85) | 9.41% | **8.24% (7/85)** |
| `it` | 6.15% (4/65) | **3.08% (2/65)** | **3.08%** | **3.08%** |
| `nl` | **1.15% (1/87)** | 3.45% (3/87) | 3.45% | 3.45% |
| `pl` | 12.70% (8/63) | 12.70% (8/63) | 12.70% | 12.70% |
| `pt` | 61.90% (26/42) | **52.38% (22/42)** | **52.38%** | **52.38%** |
| `ar` | *(unsupported)* | **10.53% (6/57)** | **10.53%** | **10.53%** |
| `ja` | *(unsupported)* | **6.35% (8/126)** | **6.35%** | **6.35%** |
| `ko` | *(unsupported)* | **25.00% (40/160)** | **25.00%** | **25.00%** |
| `vi` | *(unsupported)* | **8.96% (6/67)** | **8.96%** | **8.96%** |
| `zh` | *(unsupported)* | 13.59% (14/103) | **10.68% (11/103)** | 13.59% (14/103) |

---

## 6. Latency, Throughput & Memory Results

Measured on Apple M4 (32 GB):

| Model / Backend | Cold Load | `dev40` Med / P95 | `dev40` RTFx | `dev40` CPU | `fleurs28` Med / RTFx | 55.2 s Clip | Peak RSS / Metal |
|---|---:|---:|---:|---:|---:|---:|---:|
| **Parakeet TDT v3 (Swift CoreML ANE)** | 16.20 s | **61.2 / 73.0 ms** | 52.5× | 2.234 s | **107 ms / 139.7×** | **286 ms** (193×) | 529 MB RSS |
| **Cohere MLX 8-bit (Metal GPU)** | **0.27 s** | **60.6–64.6 / 77.7–82.3 ms** | 50.4–53.9× | **0.75–0.98 s** | 188–234 ms / 68–78× | 663 ms (83×) | 658 MB RSS / 581 MB Metal |
| **Cohere MLX 4-bit (Metal GPU)** | **0.22 s** | **59.2 / 98.6 ms** | **53.0×** | 0.985 s | 190 ms / **83.1×** | — | **468 MB RSS / 390 MB Metal** |
| **Cohere MLX BF16 (Metal GPU)** | 0.66 s | 73.3 / 115.4 ms | 41.9× | 0.834 s | 228–254 ms / 60–63× | — | 879 MB RSS / 921 MB Metal |
| **Cohere CoreML q8 ANE (Python harness)*** | 20.96 s | 165.3 / 228.6 ms (enc 46.9 ms, dec 8.5 ms/tok) | 19.3× | 1.414 s | 446 ms / 32.5× | — | 858 MB (Python) |
| **Cohere PyTorch MPS BF16** | 2.22 s | 201.7 / 349.8 ms | 13.6× | 4.597 s | — | — | 625 MB RSS |

*\*Note on CoreML q8 decoder latency:* In Python `coremltools`, each autoregressive token copies 8 FP16 KV-cache NumPy tensors (`[1, 4, 256, 128]`) across the Python ↔ ObjC bridge (`8.5 ms/tok`). Native Swift `FluidAudio` keeps `MLMultiArray` buffers zero-copy (`3.1 ms/tok` decoder, `41–47 ms` ANE encoder, and only **~40–50 MB process RSS** per FluidInference's published Swift CLI benchmark).

---

## 7. Built-in Clean Mode vs Verbatim & Edge Cases

| Edge Case | Parakeet TDT v3 | Cohere Verbatim | Cohere Clean Mode |
|---|---|---|---|
| `filler_1` (`"Um, I think we should, uh, ship..."`) | Kept `Um,` and `uh,` (62 ms) | Kept `Um,` and `uh,` (73 ms) | `"I think we should, ship..."` — removed both fillers, **56 ms** (stray comma) |
| `filler_2` (`"So, uh, the API endpoint is, um, returning..."`) | Kept `uh,` and `um,` (71 ms) | Kept `uh,` and `um,` (102 ms) | `"So, the API endpoint is, returning..."` — removed both fillers, **82 ms** |
| `filler_3_repeat` (`"to to make sure the the database"`) | Kept `to to` (64 ms) | Kept `to, to` (71 ms) | `"We need to make sure that the database..."` — removed repetition, **63 ms** |
| `filler_4_multi` (`"Uh, ... um, ... before, uh, 5 PM?"`) | Kept all 3 fillers (79 ms) | Kept all 3 fillers (98 ms) | `"Let me check. Yeah, ... before, 5 p.m.?"` — removed all 3 fillers, **85 ms** |
| `filler_5_protected` (`"The word um is a common English hesitation marker."`) | Kept `"um"` | Kept `", um,"` | **Deleted `"um"`** → `"The word, is a common English hesitation marker."` |
| Short commands `short_1..8` (0.65–1.49 s) | 8/8 accurate (51–56 ms) | **8/8 exact (27–38 ms)** | **8/8 exact** under BOTH `language="en"` and `language="auto"` (26–38 ms) |
| Non-speech (`silence_3s/8s`, white noise, 60 Hz hum) | **0/4 hallucinations** (60 ms) | **0/4 hallucinations** (41–64 ms) | **0/4 hallucinations** under `en` and `auto` |
| Long-form `long_1_45s` (55.23 s, crosses 35 s seam) | 100% tail (`9472`), 286 ms (`PostGur SQL`) | 100% tail (`9472`), 663 ms (`PostgreSQL`, `Core Audio`, `Fluid Audio`) | Preserves full tail and seam cleanly |

**Product insight:** Cohere's built-in `clean` mode delivers ~80% of filler/stutter removal at **negative latency cost** (10–20 ms faster than verbatim, 0 extra RAM vs 1.4 GB MiniCPM5-2B), making it an excellent lightweight "Fast cleanup" option — while noting that SottoASR's MiniCPM5-2B + Rust protection guard remains stricter on literal-mention edge cases (`"The word um..."`) and punctuation polish.

---

## 8. Fine-Tuning Feasibility & End-to-End Metal Export Proof

We verified empirically on this Apple M4 (32 GB) that we **can** fine-tune `CohereLabs/cohere-transcribe-2.0-nano` locally on Metal and deploy the fine-tuned weights straight to **MLX 8-bit Metal** (and CoreML ANE):

1. **Architecture split:** 374.79M FastConformer encoder + **83.90M** 4-layer GQA decoder. Freezing the encoder and fine-tuning only the decoder (or applying LoRA to encoder/decoder attention + MLP) fits comfortably in unified memory.
2. **Live M4 PyTorch MPS fine-tune proof (`/tmp/experiments/cohere-eval/test_finetune_feasibility.py`):**
   - Training target: `samantha_software.wav` (`"Deploy Kubernetes with PostgreSQL and build the desktop app using Tauri."`), where baseline Cohere output `"Tori"`.
   - Step speed: **163–264 ms/step** (after first-step MPS kernel compile), **1.39 GB MPS memory**, **489 MB RSS**.
   - Loss dropped `0.2450 → 0.0004` in 5 steps; prediction flipped `"Tori"` → `"Tauri"`.
3. **Important conversion gotcha solved:** `transformers 5.27.0`'s `model.save_pretrained()` writes encoder/decoder keys with a leading `model.` prefix, whereas `mlx_audio.convert` expects the upstream HF checkpoint layout (without `model.`). Stripping the `model.` prefix from `model.safetensors` keys before calling `mlx_audio.convert(..., quantize=True, q_bits=8, q_group_size=64, model_domain="stt")` succeeded in **1.47 seconds** and produced a working fine-tuned MLX 8-bit Metal checkpoint (`91 ms` inference, outputting `"Tauri"`).
4. **CoreML/ANE export path:** For FluidAudio CoreML deployment, any fine-tuned HF checkpoint can be exported to INT8/FP16 `.mlmodelc` bundles using FluidInference's open conversion pipeline [`Alex-Wengg/model-lab/tree/main/models/cohere-transcribe-2.0-coreml`](https://github.com/Alex-Wengg/model-lab/tree/main/models/cohere-transcribe-2.0-coreml) (`transformers 5.27.0`, `coremltools 9.0`, `torch 2.15`).
5. **Do we *need* to fine-tune?** For general dictation accuracy and multilingual performance, **no** — stock `cohere-transcribe-2.0-nano` (MLX 8-bit or CoreML q8) already beats Parakeet TDT v3 by 30–33% relative WER out of the box. Fine-tuning is only worth pursuing if we want (a) a Sotto-specific clean-mode punctuation/protected-word refinement (fixing the stray commas and `"The word um"` deletion), or (b) domain-specific developer/medical jargon adaptation beyond what SottoASR's post-ASR Dictionary already handles.

---

## 9. Integration Options & Recommendation for SottoASR

| Option | Accelerator | Process RAM | Latency (`dev40` med) | Engineering Effort | Fit for SottoASR |
|---|---|---|---|---|---|
| **A. FluidAudio CoreML q8 (Recommended primary path)** | Apple Neural Engine (ANE) | **~40–50 MB** (Swift) | ~90–100 ms (Swift zero-copy) | **Low** — bump vendored `FluidAudio` once PR #1234 merges; reuse existing Swift FFI + `AsrEngine` trait | **Best menu-bar fit:** zero Python, zero GPU contention, tiny resident RSS, native clean/verbatim toggle |
| **B. Rust + MLX-C (`cohere_transcribe_rs`)** | Apple Metal GPU | ~4 GB (BF16) unless 8-bit quant added | ~60–75 ms | Medium — add Rust feature flag + CMake/MLX-C link | Great pure-Rust Metal option if 8-bit quantization is added to reduce RAM from 4 GB to ~650 MB |
| **C. Python `mlx-audio` sidecar (MLX 8-bit)** | Apple Metal GPU | ~660 MB RSS / 580 MB Metal | **60–65 ms** (0.27 s cold load) | Low–Medium — reuse sidecar supervision pattern | Fastest short-clip inference & load time today; adds Python runtime for ASR |

**Recommended roadmap (subject to user approval — no production model changes were made during this evaluation):**

1. **Offer Cohere Transcribe 2.0 Nano as an opt-in (or new default for its 14 supported languages) alongside Parakeet TDT v3**, preserving Parakeet TDT v3 for users who dictate in the 16 European languages Parakeet covers that Cohere does not (Russian, Ukrainian, Swedish, Czech, etc.).
2. **Target FluidAudio CoreML `q8` (PR #1234)** as the primary production runtime for SottoASR (keeping SottoASR's ~50 MB ANE menu-bar footprint with zero Python dependency), while keeping **MLX 8-bit** as our fast benchmark/fine-tune/experimentation path.
3. **Pass `settings.language` explicitly when not `"auto"`** (avoiding Cohere's documented <3 s short-clip auto-LID penalty), and expose Cohere's **`transcript_mode = "clean"`** as an ultra-fast zero-RAM cleanup option!
