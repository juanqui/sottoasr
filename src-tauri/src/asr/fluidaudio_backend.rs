//! FluidAudio ASR backend — macOS only.
//!
//! Uses the speech model that `model::prepare_speech_model` chose (Cohere
//! Transcribe 2.0 Nano, or a Parakeet model of an earlier release) with
//! CoreML's CPU/Neural Engine configuration. Reproducible local accuracy
//! and performance evidence lives in benchmarks/asr.
//!
//! `model::prepare_speech_model` downloads missing files at the pinned
//! revision and verifies them before `init()` loads them.
//! Models are cached at:
//!   ~/Library/Application Support/FluidAudio/Models/
//!
//! Reference: https://github.com/FluidInference/fluidaudio-rs

use super::engine::{AsrEngine, AsrResult, PreparedVocabulary};
use super::live::{LiveContext, LiveSession, LiveTask};

/// FluidAudio-powered ASR engine.
/// Wraps fluidaudio-rs which bridges to the FluidAudio Swift SDK via C FFI.
pub struct FluidAudioEngine {
    audio: Option<fluidaudio_rs::FluidAudio>,
    ready: bool,
}

impl FluidAudioEngine {
    pub fn new() -> Self {
        Self {
            audio: None,
            ready: false,
        }
    }

    /// Loads the verified files of the selected speech model; `replace` loads
    /// them over a loaded model.
    fn load(&mut self, replace: bool) -> Result<(), String> {
        let (directory, name) = super::model::selected_speech_model()
            .ok_or("Could not find your Application Support folder.")?;
        log::info!("Loading {name} from {}", directory.display());

        // Create the FluidAudio bridge
        if self.audio.is_none() {
            self.audio = Some(fluidaudio_rs::FluidAudio::new()
                .map_err(|e| format!("Failed to create FluidAudio: {:?}", e))?);
        }
        let audio = self.audio.as_mut().ok_or("FluidAudio bridge unavailable")?;

        if !audio.is_apple_silicon() {
            log::warn!("Intel Mac detected — ASR may not be available or will run on CPU");
        }

        // Runs on a blocking worker. Loading never downloads, and failed
        // CoreML loads preserve cached model files.
        self.ready = false;
        let loaded = if replace { audio.reload_asr(&directory) } else { audio.init_asr(&directory) };
        loaded.map_err(|e| format!("Failed to initialize ASR: {:?}", e))?;

        if !audio.is_asr_available() {
            return Err("ASR initialization completed but ASR is not available".into());
        }

        log::info!("FluidAudio ready ({name}, CoreML/ANE)");
        self.ready = true;
        Ok(())
    }
}

impl AsrEngine for FluidAudioEngine {
    fn init(&mut self) -> Result<(), String> {
        if self.ready {
            return Ok(());
        }
        self.load(false)
    }

    fn reload(&mut self) -> Result<(), String> {
        self.load(true)
    }

    fn is_ready(&self) -> bool {
        self.ready
    }

    fn transcribe_file(&mut self, path: &str) -> Result<AsrResult, String> {
        self.transcribe_file_with_vocabulary(path, &[])
    }

    fn install_vocabulary(&mut self, model: PreparedVocabulary) -> Result<(), String> {
        if self.audio.is_none() {
            self.audio = Some(fluidaudio_rs::FluidAudio::new()?);
        }
        match model {
            PreparedVocabulary::FluidAudio(model) => {
                self.audio.as_mut().ok_or("FluidAudio bridge unavailable")?.attach_vocabulary(model);
                Ok(())
            }
            #[cfg(test)]
            PreparedVocabulary::Mock => Err("Cannot install a mock in the real ASR backend".into()),
        }
    }

    fn unload_vocabulary(&mut self) {
        if let Some(audio) = self.audio.as_mut() { audio.unload_vocabulary(); }
    }

    fn transcribe_file_with_vocabulary(&mut self, path: &str, terms: &[String]) -> Result<AsrResult, String> {
        self.transcribe_file_with_options(path, terms, "auto", crate::models::AsrTranscriptMode::Verbatim)
    }

    fn transcribe_file_with_options(
        &mut self,
        path: &str,
        terms: &[String],
        language: &str,
        transcript_mode: crate::models::AsrTranscriptMode,
    ) -> Result<AsrResult, String> {
        let audio = self.audio.as_mut()
            .ok_or("FluidAudio not initialized. Call init() first.")?;
        let supports_vocab = super::model::selected_model_supports_vocabulary();
        // The SDK reads the vocabulary tokenizer from disk for each boosted
        // dictation. While its folder is being replaced, transcribe unboosted.
        let files = if !supports_vocab || terms.is_empty() {
            None
        } else {
            super::model::VOCABULARY_FILES.try_read().ok()
        };
        let effective_terms: &[String] = if files.is_some() { terms } else { &[] };
        let lang_opt = match language.trim() {
            "" | "auto" => None,
            other => Some(other),
        };
        let mode_opt = (!supports_vocab).then_some(transcript_mode.as_str());
        let started = std::time::Instant::now();
        if !supports_vocab {
            // A model that gives the transcript of a live transcription:
            // the file is resampled here as that audio was, so the model
            // gets the same samples from both.
            let (samples, duration_secs) = crate::audio::wav::read_at_16k(std::path::Path::new(path))?;
            let text = audio.transcribe_samples(&samples, lang_opt, mode_opt)
                .map_err(|e| format!("Transcription failed: {e}"))?;
            let elapsed = started.elapsed().as_secs_f64();
            return Ok(AsrResult {
                text,
                unboosted_text: None,
                duration_secs,
                processing_time_secs: elapsed,
                rtfx: if elapsed > 0.0 { (duration_secs / elapsed) as f32 } else { 0.0 },
            });
        }
        let result = audio.transcribe_file_with_options(path, effective_terms, lang_opt, mode_opt)
            .map_err(|e| format!("Transcription failed: {e}"))?;
        drop(files);
        let text = if supports_vocab && !effective_terms.is_empty() {
            let candidates = serde_json::from_str::<Vec<super::vocabulary::Candidate>>(&result.vocabulary_candidates)
                .unwrap_or_default();
            super::vocabulary::apply_candidates(&result.text, effective_terms, &candidates)
        } else {
            result.text.clone()
        };
        let elapsed = started.elapsed().as_secs_f64();
        Ok(AsrResult {
            unboosted_text: (text != result.text).then_some(result.text),
            text,
            duration_secs: result.duration,
            processing_time_secs: elapsed,
            rtfx: if elapsed > 0.0 { (result.duration / elapsed) as f32 } else { 0.0 },
        })
    }

    fn transcribe_samples(&mut self, samples: &[f32], sample_rate: u32) -> Result<AsrResult, String> {
        // FluidAudio's Rust API only supports file-based transcription.
        // Write samples to a temp WAV file, transcribe it, then delete.
        let temp_dir = std::env::temp_dir();
        let temp_path = temp_dir.join(format!("sotto_recording_{}.wav", uuid::Uuid::new_v4()));

        crate::audio::wav::write_recording_wav(&temp_path, samples, sample_rate)?;

        // Transcribe the file
        let result = self.transcribe_file(
            temp_path.to_str().ok_or("Invalid temp path")?
        );

        crate::audio::wav::finish_recording_wav(&temp_path, result)
    }

    fn is_model_available(&self) -> bool {
        super::model::is_model_available()
    }

    fn backend_name(&self) -> &'static str {
        "FluidAudio (CoreML/ANE)"
    }

    fn live(&mut self, context: LiveContext) -> Option<LiveTask> {
        Some(Box::pin(super::live::run_windows(context)))
    }

    fn live_begin(
        &mut self,
        language: &str,
        transcript_mode: crate::models::AsrTranscriptMode,
    ) -> Result<LiveSession, String> {
        if !self.ready {
            return Err("The speech model is not loaded".into());
        }
        let audio = self.audio.as_mut().ok_or("FluidAudio not initialized. Call init() first.")?;
        // The same options as `transcribe_file_with_options` passes.
        let language = match language.trim() {
            "" | "auto" => None,
            other => Some(other),
        };
        let mode = (!super::model::selected_model_supports_vocabulary()).then_some(transcript_mode.as_str());
        let begun = audio.live_begin(language, mode)?;
        serde_json::from_str(&begun).map_err(|error| format!("Unreadable live plan {begun}: {error}"))
    }

    fn live_decode(&mut self, session: u64, samples: &[f32], offset: usize, commit: bool) -> Result<String, String> {
        self.audio.as_mut().ok_or("FluidAudio not initialized. Call init() first.")?
            .live_decode(session, samples, offset, commit)
    }

    fn live_cut(&mut self, audio: &[f32], from: usize, to: usize) -> usize {
        fluidaudio_rs::live_cut(audio, from, to)
    }
}

/// A check on the real speech model. `scripts/check-live-transcript.py`
/// makes the audio and runs it; it never downloads.
#[cfg(test)]
mod real_model {
    use super::*;
    use crate::asr::engine::{with_engine, SharedAsrEngine};
    use crate::asr::live::live_job;
    use crate::audio::recovery::{audio_tap, RecordingWriter};
    use crate::models::AsrTranscriptMode;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    #[derive(serde::Deserialize)]
    struct Fixture {
        path: String,
        /// `auto`, or a language code of the model.
        language: String,
        /// How much faster than real time the audio arrives.
        speed: f64,
        /// Load a Parakeet model of an earlier release, not the current model.
        #[serde(default)]
        previous_model: bool,
    }

    /// The real engine, with the time of every live pass.
    struct Timed {
        engine: FluidAudioEngine,
        /// `(seconds of audio, seconds of work, commit)` for each pass.
        passes: Arc<Mutex<Vec<(f64, f64, bool)>>>,
    }

    impl AsrEngine for Timed {
        fn init(&mut self) -> Result<(), String> { self.engine.init() }
        fn is_ready(&self) -> bool { self.engine.is_ready() }
        fn transcribe_file(&mut self, path: &str) -> Result<AsrResult, String> { self.engine.transcribe_file(path) }
        fn transcribe_file_with_options(
            &mut self,
            path: &str,
            terms: &[String],
            language: &str,
            transcript_mode: AsrTranscriptMode,
        ) -> Result<AsrResult, String> {
            self.engine.transcribe_file_with_options(path, terms, language, transcript_mode)
        }
        fn transcribe_samples(&mut self, samples: &[f32], rate: u32) -> Result<AsrResult, String> {
            self.engine.transcribe_samples(samples, rate)
        }
        fn is_model_available(&self) -> bool { self.engine.is_model_available() }
        fn backend_name(&self) -> &'static str { self.engine.backend_name() }
        fn live(&mut self, context: LiveContext) -> Option<LiveTask> { self.engine.live(context) }
        fn live_begin(&mut self, language: &str, mode: AsrTranscriptMode) -> Result<LiveSession, String> {
            self.engine.live_begin(language, mode)
        }
        fn live_decode(&mut self, session: u64, samples: &[f32], offset: usize, commit: bool) -> Result<String, String> {
            let started = Instant::now();
            let text = self.engine.live_decode(session, samples, offset, commit);
            self.passes.lock().unwrap().push((samples.len() as f64 / 16_000.0, started.elapsed().as_secs_f64(), commit));
            text
        }
        fn live_cut(&mut self, audio: &[f32], from: usize, to: usize) -> usize { self.engine.live_cut(audio, from, to) }
    }

    /// Records each fixture through the real writer and its audio tap, as a
    /// dictation does, and prints one JSON line with the live transcript,
    /// the transcript of the recorded file, and the times.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs the speech model on this Mac; run scripts/check-live-transcript.py"]
    async fn the_live_transcript_of_a_recording_is_the_transcript_of_its_file() {
        let fixtures: Vec<Fixture> = serde_json::from_str(
            &std::env::var("SOTTO_LIVE_FIXTURES").expect("SOTTO_LIVE_FIXTURES lists the fixtures as JSON"),
        )
        .unwrap();
        if fixtures.iter().any(|fixture| fixture.previous_model) {
            assert!(
                crate::asr::model::fall_back_to_previous_speech_model("live transcription check"),
                "no Parakeet model of an earlier release is on this Mac"
            );
        }
        let passes = Arc::new(Mutex::new(Vec::new()));
        let timed = Timed { engine: FluidAudioEngine::new(), passes: Arc::clone(&passes) };
        let engine: SharedAsrEngine = Arc::new(tokio::sync::Mutex::new(Box::new(timed)));
        with_engine(&engine, |engine| engine.init()).await.expect("open SottoASR once to download the speech model");

        for fixture in fixtures {
            let mut reader = hound::WavReader::open(&fixture.path).unwrap();
            let rate = reader.spec().sample_rate;
            let samples: Vec<f32> = reader.samples::<i16>().map(|sample| sample.unwrap() as f32 / 32_768.0).collect();
            let directory = tempfile::tempdir().unwrap();
            let recording = directory.path().join("recording.wav");
            let (tap, outlet) = audio_tap();
            let (writer, sender, rate_sender) =
                RecordingWriter::start(recording.clone(), Arc::new(|error| panic!("{error}")), false, Some(tap)).unwrap();
            rate_sender.send(rate).unwrap();
            passes.lock().unwrap().clear();
            let updates = Arc::new(Mutex::new(Vec::new()));
            let started = Instant::now();
            let update_sink = Arc::clone(&updates);
            let (handle, task) = live_job(1, LiveContext {
                engine: Arc::clone(&engine),
                audio: outlet.at_rate(rate),
                language: fixture.language.clone(),
                transcript_mode: AsrTranscriptMode::Verbatim,
                on_update: Box::new(move |update| {
                    update_sink.lock().unwrap().push((started.elapsed().as_secs_f64(), update));
                }),
            });
            tokio::spawn(task);

            // 10 ms buffers, as a microphone delivers them.
            let chunk = (rate / 100) as usize;
            for (index, piece) in samples.chunks(chunk).enumerate() {
                sender.send(piece.to_vec()).unwrap();
                // Against the clock, so that late wake-ups do not add up.
                let due = Duration::from_secs_f64((index + 1) as f64 * 0.01 / fixture.speed);
                if let Some(wait) = due.checked_sub(started.elapsed()) {
                    tokio::time::sleep(wait).await;
                }
            }
            let stopped = Instant::now();
            let written = tokio::task::spawn_blocking(move || writer.finish()).await.unwrap().unwrap();
            let live = handle.finish(Duration::from_secs(120)).await.expect("the live transcription ends");
            let stop_to_text = stopped.elapsed().as_secs_f64();

            let language = fixture.language.clone();
            let path = recording.to_string_lossy().into_owned();
            let batch = with_engine(&engine, move |engine| {
                engine.transcribe_file_with_options(&path, &[], &language, AsrTranscriptMode::Verbatim)
            })
            .await
            .unwrap();

            let passes = passes.lock().unwrap().clone();
            let previews: Vec<_> = passes.iter().filter(|(_, _, commit)| !commit).collect();
            let slowest_preview = previews.iter().map(|(_, secs, _)| *secs).fold(0.0, f64::max);
            let preview_work: f64 = previews.iter().map(|(_, secs, _)| *secs).sum();
            let updates = updates.lock().unwrap();
            // Without the settled update at the end of the audio.
            let caption: Vec<f64> = updates.iter().filter(|(_, update)| !update.volatile.is_empty()).map(|(at, _)| *at).collect();
            let longest_gap = caption.windows(2).map(|pair| pair[1] - pair[0]).fold(0.0, f64::max);
            let shown = updates.last().map(|(_, update)| format!("{}{}", update.stable, update.volatile)).unwrap_or_default();
            // The end of the caption at each update, with its volatile part in brackets.
            let captions: Vec<(f64, String)> = updates.iter().map(|(at, update)| {
                let text = format!("{}[{}]", update.stable, update.volatile);
                let skip = text.chars().count().saturating_sub(70);
                ((*at * 10.0).round() / 10.0, text.chars().skip(skip).collect())
            }).collect();
            println!("{}", serde_json::json!({
                "live_fixture": fixture.path,
                "audio_secs": samples.len() as f64 / rate as f64,
                "sample_rate": rate,
                "authoritative": live.authoritative,
                "complete": live.source_samples == written.sample_count,
                "equal": live.text == batch.text,
                "live_text": live.text,
                "batch_text": batch.text,
                "last_caption": shown,
                "stop_to_text_secs": stop_to_text,
                "batch_secs": batch.processing_time_secs,
                "commits": passes.len() - previews.len(),
                "previews": previews.len(),
                "slowest_preview_secs": slowest_preview,
                "preview_work_share": preview_work / stopped.duration_since(started).as_secs_f64(),
                "first_caption_secs": caption.first(),
                "longest_caption_gap_secs": longest_gap,
                "passes": passes,
                "captions": captions,
            }));
        }
    }
}
