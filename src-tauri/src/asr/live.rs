//! Live transcription: a recording is transcribed while its audio arrives.
//!
//! The WAV writer moves each captured chunk into a tap (`TappedAudio`). A
//! live task reads the tap, shows the words so far through `on_update`, and
//! returns the transcript soon after the audio ends. The WAV stays the source
//! of truth: the pipeline transcribes it when the live result is missing,
//! not complete, or not authoritative.
//!
//! Local engines use `run_windows`. It decodes the windows that the engine's
//! batch path decodes for the same audio, with the same model. Between
//! those windows it decodes the newest seconds again and again for the
//! caption. See docs/specs/2026-12-09-live-transcription.md.

// Only the FluidAudio engine uses the window driver.
#![cfg_attr(not(any(feature = "asr-fluidaudio", test)), allow(dead_code))]

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use tokio::sync::oneshot;
use tokio::time::Instant;

use super::engine::{with_engine, SharedAsrEngine};
use crate::audio::recovery::TappedAudio;
use crate::audio::resample::{Resampler16k, TARGET_RATE};
use crate::audio::wav::TRAILING_SILENCE_MS;
use crate::models::AsrTranscriptMode;

/// The shortest time between the end of one pass and the start of a preview pass.
const MIN_PASS_GAP: Duration = Duration::from_millis(400);
/// A preview pass starts only with this much audio that no window covers yet.
const MIN_PREVIEW_SAMPLES: usize = TARGET_RATE as usize / 2;
/// A preview pass starts only with this much audio since the last pass.
const MIN_FRESH_SAMPLES: usize = TARGET_RATE as usize / 5;
/// After the speech stops, one more preview pass runs when this much
/// silence followed, so the caption shows the last word complete. A user
/// who is done stops sooner than this, so the pass does not delay the
/// last window, which waits for a pass in progress.
const SETTLE_SAMPLES: usize = TARGET_RATE as usize * 3 / 2;
/// A preview pass also runs after this much audio without one. Speech that
/// is not much louder than the room (see `Activity`) then still shows.
const STALE_SAMPLES: usize = TARGET_RATE as usize * 4;
/// Sliding plans: a preview decodes at most about this much audio, the
/// newest part of the open window. The time of a pass grows with its audio
/// (about 75 ms for each second on an M2 Pro), so a preview of a whole 35 s
/// window would take more than 2 s.
const PREVIEW_SAMPLES: usize = TARGET_RATE as usize * 6;
/// How much of the last preview's audio the next shorter preview keeps, so
/// the two texts can be merged on what they share.
const PREVIEW_OVERLAP_SAMPLES: usize = TARGET_RATE as usize * 3;

/// What the caption shows: `stable + volatile` is the text so far. Later
/// updates keep `stable`, unless the model changes an earlier word.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct LiveUpdate {
    pub stable: String,
    pub volatile: String,
}

impl LiveUpdate {
    /// The update with at most `limit` characters, cut at the start, at a
    /// word boundary when the text has one. The caption shows only the
    /// newest lines, so a long dictation does not send its whole text on
    /// each update.
    pub fn tail(self, limit: usize) -> Self {
        let total = self.stable.chars().count() + self.volatile.chars().count();
        if total <= limit {
            return self;
        }
        let cut = |text: &str, skip: usize| -> String {
            let start = text.char_indices().nth(skip).map_or(text.len(), |(index, _)| index);
            let rest = &text[start..];
            // Drop the word that the cut went through.
            let whole = text[..start].ends_with(char::is_whitespace) || rest.starts_with(char::is_whitespace);
            match rest.find(char::is_whitespace) {
                Some(space) if !whole => rest[space..].trim_start().to_owned(),
                _ => rest.trim_start().to_owned(),
            }
        };
        let skip = total - limit;
        let stable_chars = self.stable.chars().count();
        if skip < stable_chars {
            Self { stable: cut(&self.stable, skip), volatile: self.volatile }
        } else {
            Self { stable: String::new(), volatile: cut(&self.volatile, skip - stable_chars) }
        }
    }
}

/// The result of a live transcription.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveTranscript {
    pub text: String,
    /// Capture-rate samples that the transcription received. The pipeline
    /// uses the text only when this is the length of the recording.
    pub source_samples: usize,
    /// The text is the result that the engine gives for the complete
    /// recording. When false, the text was a preview only.
    pub authoritative: bool,
}

/// Everything a live transcription needs for one recording.
pub struct LiveContext {
    pub engine: SharedAsrEngine,
    pub audio: TappedAudio,
    pub language: String,
    pub transcript_mode: AsrTranscriptMode,
    pub on_update: Box<dyn Fn(LiveUpdate) + Send + Sync>,
}

pub type LiveTask = Pin<Box<dyn Future<Output = Result<LiveTranscript, String>> + Send>>;

/// A live transcription that an engine began.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct LiveSession {
    /// The engine refuses a decode with the number of another session.
    #[serde(rename = "session")]
    pub id: u64,
    #[serde(flatten)]
    pub plan: LivePlan,
}

/// How an engine cuts a recording into windows. Lengths are 16 kHz samples.
/// The engine supplies the numbers of its own batch path.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum LivePlan {
    /// Windows of `window` samples that start every `hop` samples. The engine
    /// merges adjacent windows on their overlap and returns the whole text.
    Sliding { window: usize, hop: usize },
    /// A recording of at most `single` samples is one window. A longer one
    /// is cut into chunks of at most `max` samples, each at the quietest
    /// point of the last `search` samples before that limit. The chunk texts
    /// are joined with `separator`.
    Chunks {
        single: usize,
        max: usize,
        search: usize,
        separator: String,
        /// The engine's batch path gives the same text for the same audio.
        authoritative: bool,
    },
}

impl LivePlan {
    fn validate(&self) -> Result<(), String> {
        let valid = match self {
            Self::Sliding { window, hop } => *hop > 0 && hop < window,
            Self::Chunks { single, max, .. } => *max > 0 && max <= single,
        };
        if valid { Ok(()) } else { Err(format!("The speech engine gave an unusable live plan: {self:?}")) }
    }

    fn authoritative(&self) -> bool {
        match self {
            Self::Sliding { .. } => true,
            Self::Chunks { authoritative, .. } => *authoritative,
        }
    }
}

/// A window that is complete, in samples of the open audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Commit {
    /// The first `0` samples.
    Whole(usize),
    /// From the start to the quietest point of this range.
    Cut { from: usize, to: usize },
}

/// Which windows of a recording to decode, and the text they give. No I/O:
/// `run_windows` decodes what this type asks for.
struct Windows {
    plan: LivePlan,
    /// 16 kHz audio from the start of the open window.
    audio: Vec<f32>,
    /// 16 kHz samples received since the start of the recording.
    total: usize,
    /// Complete windows so far.
    committed: usize,
    /// The text of the complete windows.
    text: String,
    /// Where previews of the open window start, and where the last one ended.
    preview_from: usize,
    previewed: usize,
}

impl Windows {
    fn new(plan: LivePlan) -> Self {
        Self { plan, audio: Vec::new(), total: 0, committed: 0, text: String::new(), preview_from: 0, previewed: 0 }
    }

    /// Where the next preview starts in the open window. A sliding plan
    /// moves the start forward when the preview would be longer than
    /// `PREVIEW_SAMPLES`: to `PREVIEW_OVERLAP_SAMPLES` before the end of the
    /// last preview, so the engine can merge the two.
    fn preview_offset(&mut self) -> usize {
        if matches!(self.plan, LivePlan::Sliding { .. })
            && self.previewed > 0
            && self.audio.len() - self.preview_from > PREVIEW_SAMPLES
        {
            self.preview_from = self.preview_from.max(self.previewed.saturating_sub(PREVIEW_OVERLAP_SAMPLES));
        }
        self.preview_from
    }

    /// The next complete window, if there is one. `ended`: no audio follows.
    fn next_commit(&self, ended: bool) -> Option<Commit> {
        let open = self.audio.len();
        match &self.plan {
            LivePlan::Sliding { window, hop } => {
                if open >= *window {
                    Some(Commit::Whole(*window))
                } else if !ended || open == 0 {
                    None
                } else if self.committed == 0 || open > window - hop {
                    Some(Commit::Whole(open))
                } else {
                    // The last window already covered this tail.
                    None
                }
            }
            LivePlan::Chunks { single, max, search, .. } => {
                if (self.committed > 0 || self.total > *single) && open > *max {
                    Some(Commit::Cut { from: max - search.min(max), to: *max })
                } else if ended && open > 0 {
                    Some(Commit::Whole(open))
                } else {
                    None
                }
            }
        }
    }

    /// Records the window of `samples` samples that gave `text`, and moves
    /// to the next window.
    fn commit(&mut self, samples: usize, text: String) {
        match &self.plan {
            LivePlan::Sliding { window, hop } => {
                self.text = text;
                // A full window leaves its overlap for the next one.
                self.audio.drain(..if samples == *window { *hop } else { samples });
            }
            LivePlan::Chunks { single, separator, .. } => {
                // A recording that is one window keeps the engine's text as it is.
                let chunked = self.committed > 0 || self.total > *single;
                let piece = if chunked { text.trim() } else { text.as_str() };
                if !piece.is_empty() {
                    if !self.text.is_empty() {
                        self.text.push_str(separator);
                    }
                    self.text.push_str(piece);
                }
                self.audio.drain(..samples);
            }
        }
        self.committed += 1;
        (self.preview_from, self.previewed) = (0, 0);
    }

    /// Samples of the open window that no complete window covers.
    fn uncovered(&self) -> usize {
        match &self.plan {
            LivePlan::Sliding { window, hop } if self.committed > 0 => self.audio.len().saturating_sub(window - hop),
            _ => self.audio.len(),
        }
    }

    /// The text so far, given the engine's text for the open window.
    fn preview(&self, open: String) -> String {
        match &self.plan {
            LivePlan::Sliding { .. } => open,
            LivePlan::Chunks { separator, .. } => {
                let open = open.trim();
                if self.text.is_empty() || open.is_empty() {
                    format!("{}{open}", self.text)
                } else {
                    format!("{}{separator}{open}", self.text)
                }
            }
        }
    }
}

/// Splits each new text into the part that stays and the part that the next
/// update can change.
#[derive(Default)]
pub(super) struct Caption {
    last: String,
}

impl Caption {
    /// `settled`: the length of the start of `text` that no later update
    /// changes. The words after it that the last update also gave are
    /// stable too.
    pub(super) fn update(&mut self, text: &str, settled: usize) -> LiveUpdate {
        let stable_len = settled.max(agreed_prefix(&self.last, text));
        self.last.clear();
        self.last.push_str(text);
        LiveUpdate { stable: text[..stable_len].to_owned(), volatile: text[stable_len..].to_owned() }
    }
}

/// The length of the start that `previous` and `current` share, moved back
/// to the last word boundary: the last word can still grow. A text without
/// spaces keeps the whole shared start.
fn agreed_prefix(previous: &str, current: &str) -> usize {
    let shared = previous
        .char_indices()
        .zip(current.chars())
        .find(|((_, old), new)| old != new)
        .map_or(previous.len().min(current.len()), |((index, _), _)| index);
    match current[..shared].rfind(char::is_whitespace) {
        Some(space) => space + current[space..].chars().next().map_or(0, char::len_utf8),
        None if current.contains(char::is_whitespace) => 0,
        None => shared,
    }
}

/// The tap, resampled to 16 kHz.
struct Input {
    audio: TappedAudio,
    resampler: Resampler16k,
    source_samples: usize,
    ended: bool,
}

impl Input {
    /// Appends the audio that waits to `output`. With none waiting, waits
    /// for audio: until `deadline`, or without a limit. At the end of the
    /// audio it appends the silence that a stopped recording gets, so the
    /// windows are those of the WAV.
    async fn fill(&mut self, output: &mut Vec<f32>, deadline: Option<Instant>) -> Result<(), String> {
        if self.ended {
            return Ok(());
        }
        let mut next = match deadline {
            Some(deadline) => match tokio::time::timeout_at(deadline, self.audio.recv()).await {
                Ok(chunk) => chunk,
                Err(_) => return Ok(()),
            },
            None => self.audio.recv().await,
        };
        loop {
            let Some(chunk) = next else {
                if self.audio.truncated() {
                    return Err("it fell behind the microphone".into());
                }
                let silence = self.audio.sample_rate as u64 * TRAILING_SILENCE_MS as u64 / 1000;
                self.resampler.push(&vec![0.0; silence as usize], output)?;
                self.resampler.finish(output)?;
                self.ended = true;
                return Ok(());
            };
            self.source_samples += chunk.len();
            self.resampler.push(&chunk, output)?;
            next = match self.audio.try_recv() {
                Ok(chunk) => Some(chunk),
                Err(tokio::sync::mpsc::error::TryRecvError::Empty) => return Ok(()),
                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => None,
            };
        }
    }
}

/// Tells speech from a steady background, to start previews only when
/// there is something new to show. It never decides what is transcribed.
///
/// Speech changes its level by much more than a factor of four within a
/// second; a room does not. The quietest 30 ms so far is the background.
/// In a loud room the level of speech can stay below that factor;
/// `STALE_SAMPLES` covers that case.
struct Activity {
    floor: f32,
    energy: f32,
    filled: usize,
    blocks: usize,
    active: bool,
}

impl Activity {
    const BLOCK: usize = TARGET_RATE as usize * 3 / 100;
    /// Until the background is known, everything counts as speech.
    const WARMUP_BLOCKS: usize = 33;

    fn new() -> Self {
        Self { floor: f32::INFINITY, energy: 0.0, filled: 0, blocks: 0, active: false }
    }

    fn hear(&mut self, samples: &[f32]) {
        for sample in samples {
            self.energy += sample * sample;
            self.filled += 1;
            if self.filled == Self::BLOCK {
                let level = (self.energy / Self::BLOCK as f32).sqrt();
                self.floor = self.floor.min(level);
                self.blocks += 1;
                self.active |= self.blocks <= Self::WARMUP_BLOCKS || level > 4.0 * self.floor;
                (self.energy, self.filled) = (0.0, 0);
            }
        }
    }

    /// Whether speech arrived since the last call.
    fn take(&mut self) -> bool {
        std::mem::take(&mut self.active)
    }
}

/// Decodes `step` of `audio` on the engine, from `offset` (previews only).
/// Returns the audio, the length of the window and its text. The audio
/// moves to the worker and back, so it is not copied.
async fn decode(
    engine: &SharedAsrEngine,
    session: u64,
    audio: Vec<f32>,
    step: Commit,
    offset: usize,
    commit: bool,
) -> Result<(Vec<f32>, usize, Result<String, String>), String> {
    with_engine(engine, move |engine| {
        let samples = match step {
            Commit::Whole(samples) => samples,
            // A cut at the start would never advance.
            Commit::Cut { from, to } => engine.live_cut(&audio, from, to).max(1),
        };
        let text = engine.live_decode(session, &audio[offset..samples], offset, commit);
        Ok((audio, samples, text))
    })
    .await
}

/// The live transcription of a local engine. It commits each window when
/// its audio is complete, and decodes the newest audio between commits for
/// the caption. Engine calls take the engine lock one pass at a time, so
/// other work on the engine can run between passes.
pub async fn run_windows(context: LiveContext) -> Result<LiveTranscript, String> {
    let LiveContext { engine, audio, language, transcript_mode, on_update } = context;
    let LiveSession { id: session, plan } =
        with_engine(&engine, move |engine| engine.live_begin(&language, transcript_mode)).await?;
    plan.validate()?;
    let authoritative = plan.authoritative();
    let mut input = Input {
        resampler: Resampler16k::new(audio.sample_rate)?,
        audio,
        source_samples: 0,
        ended: false,
    };
    let mut windows = Windows::new(plan);
    let mut caption = Caption::default();
    let mut activity = Activity::new();
    // Audio since the last pass.
    let mut fresh = 0;
    // Speech arrived since the last pass.
    let mut spoke = false;
    // The last preview ended in speech: its last word can be incomplete.
    let mut unsettled = false;
    // Preview passes that failed since the last pass that did not.
    let mut failed_previews = 0;
    let mut next_preview = Instant::now();
    loop {
        let wants_preview = |fresh: usize, spoke: bool, unsettled: bool, windows: &Windows| {
            windows.uncovered() >= MIN_PREVIEW_SAMPLES
                && ((spoke && fresh >= MIN_FRESH_SAMPLES)
                    || (unsettled && fresh >= SETTLE_SAMPLES)
                    || fresh >= STALE_SAMPLES)
        };
        let before = windows.audio.len();
        let deadline = wants_preview(fresh, spoke, unsettled, &windows).then_some(next_preview);
        input.fill(&mut windows.audio, deadline).await?;
        let added = windows.audio.len() - before;
        activity.hear(&windows.audio[before..]);
        spoke |= activity.take();
        windows.total += added;
        fresh += added;
        if input.ended && !authoritative {
            // The pipeline transcribes the recording; a last preview has no reader.
            break;
        }
        while let Some(step) = windows.next_commit(input.ended) {
            let (audio, samples, text) =
                decode(&engine, session, std::mem::take(&mut windows.audio), step, 0, true).await?;
            windows.audio = audio;
            windows.commit(samples, text?);
            (fresh, spoke, unsettled) = (0, false, false);
            // The caption stood still for this window: it continues at once.
            next_preview = Instant::now() + MIN_PASS_GAP;
            let settled = if input.ended { windows.text.len() } else { 0 };
            on_update(caption.update(&windows.text, settled));
        }
        if input.ended {
            break;
        }
        if wants_preview(fresh, spoke, unsettled, &windows) && Instant::now() >= next_preview {
            let started = Instant::now();
            let offset = windows.preview_offset();
            let step = Commit::Whole(windows.audio.len());
            let (audio, samples, text) =
                decode(&engine, session, std::mem::take(&mut windows.audio), step, offset, false).await?;
            windows.audio = audio;
            if text.is_ok() {
                windows.previewed = samples;
            }
            unsettled = spoke;
            (fresh, spoke) = (0, false);
            next_preview = after_pass(started);
            match text {
                Ok(text) => {
                    failed_previews = 0;
                    on_update(caption.update(&windows.preview(text), 0));
                }
                // The next pass, or the commit of this window, can succeed.
                // The commit ends the task if the engine does not answer.
                Err(error) => {
                    failed_previews += 1;
                    if failed_previews == 1 {
                        log::warn!("Live preview pass failed: {error}");
                    }
                }
            }
        }
    }
    Ok(LiveTranscript { text: windows.text, source_samples: input.source_samples, authoritative })
}

/// When the next preview pass can start after the pass that began at
/// `started`: the engine stays free for more than half of the time.
fn after_pass(started: Instant) -> Instant {
    let took = started.elapsed();
    Instant::now() + MIN_PASS_GAP.max(took * 3 / 2)
}

/// The pipeline's end of a live transcription. Dropping it stops the task.
pub struct LiveHandle {
    pub generation: u64,
    /// The local language and transcript mode that the task started with.
    pub options: (String, AsrTranscriptMode),
    result: oneshot::Receiver<Result<LiveTranscript, String>>,
}

impl LiveHandle {
    /// The transcript, when the task gives one within `limit`.
    pub async fn finish(self, limit: Duration) -> Result<LiveTranscript, String> {
        match tokio::time::timeout(limit, self.result).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err("the live transcription stopped".into()),
            Err(_) => Err(format!("the live transcription did not finish in {} s", limit.as_secs())),
        }
    }
}

/// Makes the live transcription of the recording `generation`: the handle
/// for the pipeline, and the task for the caller to spawn. The task ends
/// when the transcription ends or the handle is dropped.
pub fn live_job(generation: u64, context: LiveContext) -> (LiveHandle, impl Future<Output = ()> + Send + 'static) {
    let (mut sender, result) = oneshot::channel();
    let options = (context.language.clone(), context.transcript_mode);
    let task = async move {
        let run = async {
            let engine = std::sync::Arc::clone(&context.engine);
            // The lock is held only to start: the task takes it again for each pass.
            let task = engine.lock().await.live(context);
            match task {
                Some(task) => task.await,
                None => Err("this speech engine transcribes only completed recordings".into()),
            }
        };
        tokio::select! {
            result = run => {
                if let Err(error) = &result {
                    log::info!("No live transcript for recording {generation}: {error}");
                }
                let _ = sender.send(result);
            }
            _ = sender.closed() => log::info!("Live transcription of recording {generation} stopped"),
        }
    };
    (LiveHandle { generation, options, result }, task)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asr::engine::{AsrEngine, AsrResult};
    use crate::audio::recovery::audio_tap;
    use std::sync::{Arc, Mutex};

    const RATE: usize = TARGET_RATE as usize;
    const SILENCE: usize = RATE * TRAILING_SILENCE_MS as usize / 1000;

    fn sliding() -> LivePlan {
        LivePlan::Sliding { window: 35 * RATE, hop: 30 * RATE }
    }

    fn chunks(authoritative: bool) -> LivePlan {
        LivePlan::Chunks { single: 35 * RATE, max: 20 * RATE, search: 10 * RATE, separator: "|".into(), authoritative }
    }

    /// Audio whose samples are their own index, so a window names its range.
    fn ramp(samples: usize) -> Vec<f32> {
        (0..samples).map(|index| index as f32).collect()
    }

    fn range_of(audio: &[f32]) -> (usize, usize) {
        let start = audio[0] as usize;
        (start, start + audio.len())
    }

    /// The windows that FluidAudio's `transcribeLong` decodes for `total` samples.
    fn batch_sliding(total: usize, window: usize, hop: usize) -> Vec<(usize, usize)> {
        if total <= window {
            return if total == 0 { vec![] } else { vec![(0, total)] };
        }
        let mut windows = Vec::new();
        let mut start = 0;
        while start < total {
            let end = (start + window).min(total);
            if !windows.is_empty() && end - start <= window - hop {
                break;
            }
            windows.push((start, end));
            if end >= total {
                break;
            }
            start += hop;
        }
        windows
    }

    /// The chunks of `transcribeLong` for a language without spaces, with a
    /// cut `back` samples before each chunk limit.
    fn batch_chunks(total: usize, single: usize, max: usize, back: usize) -> Vec<(usize, usize)> {
        if total <= single {
            return if total == 0 { vec![] } else { vec![(0, total)] };
        }
        let mut chunks = Vec::new();
        let mut start = 0;
        while start < total {
            let limit = start + max;
            if limit >= total {
                chunks.push((start, total));
                break;
            }
            let end = (limit - back).max(start + 1);
            chunks.push((start, end));
            start = end;
        }
        chunks
    }

    /// Feeds `total` samples in pieces of `step` and returns the committed windows.
    fn committed_windows(plan: LivePlan, total: usize, step: usize, back: usize) -> Vec<(usize, usize)> {
        let audio = ramp(total);
        let mut windows = Windows::new(plan);
        let mut committed = Vec::new();
        let mut fed = 0;
        loop {
            let ended = fed == total;
            while let Some(commit) = windows.next_commit(ended) {
                let samples = match commit {
                    Commit::Whole(samples) => samples,
                    Commit::Cut { from, to } => {
                        assert!(from <= to && to < windows.audio.len(), "the cut range lies in the open audio");
                        (to - back).max(1)
                    }
                };
                committed.push(range_of(&windows.audio[..samples]));
                windows.commit(samples, String::new());
            }
            if ended {
                return committed;
            }
            let next = (fed + step).min(total);
            windows.audio.extend_from_slice(&audio[fed..next]);
            windows.total += next - fed;
            fed = next;
        }
    }

    #[test]
    fn the_sliding_plan_commits_the_windows_of_the_batch_path_for_every_length() {
        let (window, hop) = (35 * RATE, 30 * RATE);
        let lengths = [
            0, 1, RATE, window - 1, window, window + 1, window + (window - hop), window + (window - hop) + 1,
            window + hop - 1, window + hop, window + hop + 1, 2 * hop + (window - hop), 2 * hop + (window - hop) + 1,
            200 * RATE + 77, 15 * 60 * RATE,
        ];
        for total in lengths {
            for step in [160, 4096, 7 * RATE, 50 * RATE] {
                assert_eq!(
                    committed_windows(sliding(), total, step, 0),
                    batch_sliding(total, window, hop),
                    "{total} samples in pieces of {step}"
                );
            }
        }
    }

    #[test]
    fn the_chunk_plan_commits_the_chunks_of_the_batch_path_for_every_length() {
        let (single, max) = (35 * RATE, 20 * RATE);
        let lengths = [
            0, 1, max, max + 1, single - 1, single, single + 1, single + max, 2 * single + 5,
            200 * RATE + 77, 15 * 60 * RATE,
        ];
        for total in lengths {
            for back in [0, 1, 3 * RATE, 10 * RATE] {
                for step in [160, 4096, 7 * RATE, 50 * RATE] {
                    assert_eq!(
                        committed_windows(chunks(true), total, step, back),
                        batch_chunks(total, single, max, back),
                        "{total} samples in pieces of {step}, cut {back} before the limit"
                    );
                }
            }
        }
    }

    #[test]
    fn chunk_texts_are_trimmed_and_joined_but_a_single_window_keeps_its_text() {
        let mut long = Windows::new(chunks(true));
        long.total = 36 * RATE;
        long.audio = vec![0.0; 36 * RATE];
        long.commit(15 * RATE, " one \n".into());
        long.commit(15 * RATE, "  ".into());
        assert_eq!(long.preview(" two ".into()), "one|two");
        assert_eq!(long.preview("".into()), "one");
        long.commit(6 * RATE, "three".into());
        assert_eq!(long.text, "one|three");
        assert!(long.audio.is_empty());

        let mut short = Windows::new(chunks(true));
        short.total = RATE;
        short.audio = vec![0.0; RATE];
        assert_eq!(short.preview(" open ".into()), "open");
        short.commit(RATE, "kept as it is\n".into());
        assert_eq!(short.text, "kept as it is\n");
    }

    #[test]
    fn previews_wait_for_audio_that_no_window_covers() {
        let mut windows = Windows::new(sliding());
        windows.audio = vec![0.0; 35 * RATE + 100];
        assert_eq!(windows.uncovered(), 35 * RATE + 100);
        windows.commit(35 * RATE, "text".into());
        assert_eq!(windows.audio.len(), 5 * RATE + 100, "the overlap stays for the next window");
        assert_eq!(windows.uncovered(), 100);
    }

    #[test]
    fn the_caption_keeps_the_words_two_passes_agree_on() {
        let mut caption = Caption::default();
        assert_eq!(caption.update("hello wor", 0), LiveUpdate { stable: "".into(), volatile: "hello wor".into() });
        assert_eq!(
            caption.update("hello world this", 0),
            LiveUpdate { stable: "hello ".into(), volatile: "world this".into() }
        );
        // The same text again: the last word can still grow.
        assert_eq!(
            caption.update("hello world this", 0),
            LiveUpdate { stable: "hello world ".into(), volatile: "this".into() }
        );
        // The model changed an earlier word.
        assert_eq!(
            caption.update("yellow world this is", 0),
            LiveUpdate { stable: "".into(), volatile: "yellow world this is".into() }
        );
        // A start that is settled is stable without a second update.
        assert_eq!(
            caption.update("mellow world. This is", 13),
            LiveUpdate { stable: "mellow world.".into(), volatile: " This is".into() }
        );
        assert_eq!(
            caption.update("mellow world. This is it.", 25),
            LiveUpdate { stable: "mellow world. This is it.".into(), volatile: "".into() }
        );
    }

    #[test]
    fn the_caption_handles_text_without_spaces_and_multibyte_characters() {
        let mut caption = Caption::default();
        caption.update("今日は天気", 0);
        assert_eq!(
            caption.update("今日は天気がいい", 0),
            LiveUpdate { stable: "今日は天気".into(), volatile: "がいい".into() }
        );
        let mut caption = Caption::default();
        caption.update("café été", 0);
        assert_eq!(
            caption.update("café étage", 0),
            LiveUpdate { stable: "café ".into(), volatile: "étage".into() }
        );
    }

    #[test]
    fn a_long_update_keeps_its_newest_characters_from_a_word_boundary() {
        let update = LiveUpdate { stable: "one two three four ".into(), volatile: "five six".into() };
        assert_eq!(update.clone().tail(100), update);
        assert_eq!(
            update.clone().tail(18),
            LiveUpdate { stable: "four ".into(), volatile: "five six".into() },
            "the cut went through 'three', which is dropped"
        );
        assert_eq!(
            update.clone().tail(13),
            LiveUpdate { stable: "four ".into(), volatile: "five six".into() },
            "a cut at a word boundary keeps the next word"
        );
        assert_eq!(update.clone().tail(5), LiveUpdate { stable: "".into(), volatile: "six".into() });
        let spaceless = LiveUpdate { stable: "今日は天気".into(), volatile: "がいい".into() };
        assert_eq!(spaceless.tail(4), LiveUpdate { stable: "気".into(), volatile: "がいい".into() });
    }

    #[test]
    fn previews_of_a_sliding_plan_keep_to_the_newest_seconds_of_the_window() {
        let mut windows = Windows::new(sliding());
        windows.audio = vec![0.0; PREVIEW_SAMPLES - RATE];
        assert_eq!(windows.preview_offset(), 0, "the first preview is the whole window");
        windows.previewed = windows.audio.len();
        windows.audio.resize(PREVIEW_SAMPLES, 0.0);
        assert_eq!(windows.preview_offset(), 0, "a preview can be as long as the limit");
        windows.previewed = PREVIEW_SAMPLES;
        windows.audio.resize(PREVIEW_SAMPLES + 100, 0.0);
        let moved = PREVIEW_SAMPLES - PREVIEW_OVERLAP_SAMPLES;
        assert_eq!(windows.preview_offset(), moved, "the overlap of the last preview stays");
        windows.previewed = PREVIEW_SAMPLES + 100;
        windows.audio.resize(moved + PREVIEW_SAMPLES, 0.0);
        assert_eq!(windows.preview_offset(), moved, "the start stays until the preview is too long again");
        windows.commit(windows.audio.len(), String::new());
        assert_eq!((windows.preview_from, windows.previewed), (0, 0), "a new window starts again");

        // A chunk plan always decodes its open chunk whole.
        let mut chunked = Windows::new(chunks(true));
        chunked.audio = vec![0.0; 30 * RATE];
        chunked.previewed = 20 * RATE;
        assert_eq!(chunked.preview_offset(), 0);
    }

    #[test]
    fn a_steady_background_is_not_speech_but_a_change_of_level_is() {
        let noise = |samples: usize| -> Vec<f32> { [0.01_f32, -0.01].into_iter().cycle().take(samples).collect() };
        let mut activity = Activity::new();
        activity.hear(&noise(RATE));
        assert!(activity.take(), "the first second always counts");
        activity.hear(&noise(3 * RATE));
        assert!(!activity.take(), "a steady level is the background");
        activity.hear(&[0.08; Activity::BLOCK]);
        assert!(activity.take(), "eight times the background is speech");
        assert!(!activity.take(), "each report is given once");
        // Blocks do not have to arrive whole.
        for piece in [0.08_f32; 2 * Activity::BLOCK].chunks(7) {
            activity.hear(piece);
        }
        assert!(activity.take());
        // Digital silence is a background of zero: any sound is above it.
        let mut muted = Activity::new();
        muted.hear(&vec![0.0; 2 * RATE]);
        muted.take();
        muted.hear(&[1.0e-4; Activity::BLOCK]);
        assert!(muted.take());
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    struct Decode {
        /// The samples of the recording that the audio covers.
        range: (usize, usize),
        offset: usize,
        commit: bool,
    }

    type Decodes = Arc<Mutex<Vec<Decode>>>;

    /// An engine whose "text" for a window is the range of the window. With
    /// a sliding plan it returns all ranges so far, as the real engine
    /// returns the whole text.
    struct RangeEngine {
        plan: LivePlan,
        session: u64,
        committed: Vec<String>,
        decodes: Decodes,
        fail_previews: bool,
        /// The commit with this index fails.
        fail_commit: Option<usize>,
    }

    impl RangeEngine {
        fn shared(plan: LivePlan) -> (SharedAsrEngine, Decodes) {
            Self::shared_with(plan, false, None)
        }

        fn shared_with(plan: LivePlan, fail_previews: bool, fail_commit: Option<usize>) -> (SharedAsrEngine, Decodes) {
            let decodes = Decodes::default();
            let engine = Self { plan, session: 0, committed: Vec::new(), decodes: Arc::clone(&decodes), fail_previews, fail_commit };
            (Arc::new(tokio::sync::Mutex::new(Box::new(engine) as Box<dyn AsrEngine>)), decodes)
        }
    }

    impl AsrEngine for RangeEngine {
        fn init(&mut self) -> Result<(), String> { Ok(()) }
        fn is_ready(&self) -> bool { true }
        fn transcribe_file(&mut self, _path: &str) -> Result<AsrResult, String> { Err("batch is not used".into()) }
        fn transcribe_samples(&mut self, _: &[f32], _: u32) -> Result<AsrResult, String> { Err("batch is not used".into()) }
        fn is_model_available(&self) -> bool { true }
        fn backend_name(&self) -> &'static str { "range" }

        fn live(&mut self, context: LiveContext) -> Option<LiveTask> {
            Some(Box::pin(run_windows(context)))
        }

        fn live_begin(&mut self, _language: &str, _mode: AsrTranscriptMode) -> Result<LiveSession, String> {
            self.session += 1;
            self.committed.clear();
            Ok(LiveSession { id: self.session, plan: self.plan.clone() })
        }

        fn live_decode(&mut self, session: u64, audio: &[f32], offset: usize, commit: bool) -> Result<String, String> {
            if session != self.session {
                return Err("this live transcription is no longer in progress".into());
            }
            // The audio is a ramp: its first sample is its place in the recording.
            let start = audio[0].max(0.0) as usize;
            let range = (start, start + audio.len());
            let mut decodes = self.decodes.lock().unwrap();
            let commits = decodes.iter().filter(|decode| decode.commit).count();
            decodes.push(Decode { range, offset, commit });
            if commit && self.fail_commit == Some(commits) {
                return Err("the model failed".into());
            }
            if !commit && self.fail_previews {
                return Err("a preview failed".into());
            }
            let name = format!("{}-{}", range.0, range.1);
            if !matches!(self.plan, LivePlan::Sliding { .. }) {
                return Ok(format!(" {name} "));
            }
            let mut all = self.committed.clone();
            all.push(name.clone());
            if commit {
                self.committed.push(name);
            }
            Ok(all.join(" "))
        }

        fn live_cut(&mut self, _audio: &[f32], from: usize, to: usize) -> usize {
            (from + to) / 2
        }
    }

    type Updates = Arc<Mutex<Vec<LiveUpdate>>>;

    fn live_context(engine: &SharedAsrEngine, audio: TappedAudio) -> (LiveContext, Updates) {
        let updates = Updates::default();
        let sink = Arc::clone(&updates);
        let context = LiveContext {
            engine: Arc::clone(engine),
            audio,
            language: "en".into(),
            transcript_mode: AsrTranscriptMode::Clean,
            on_update: Box::new(move |update| sink.lock().unwrap().push(update)),
        };
        (context, updates)
    }

    fn commits(decodes: &Decodes) -> Vec<(usize, usize)> {
        decodes.lock().unwrap().iter().filter(|decode| decode.commit).map(|decode| decode.range).collect()
    }

    fn previews(decodes: &Decodes) -> Vec<Decode> {
        decodes.lock().unwrap().iter().filter(|decode| !decode.commit).copied().collect()
    }

    #[tokio::test]
    async fn a_recording_is_committed_in_the_windows_of_its_file_and_ends_with_the_whole_text() {
        // 34.5 s of audio become 35.25 s with the stop padding, which is one
        // window more. 34.25 s become exactly one window.
        for total in [80 * RATE, 34 * RATE + RATE / 2, 35 * RATE - SILENCE, 3 * RATE] {
            let (engine, decodes) = RangeEngine::shared(sliding());
            let (tap, audio) = audio_tap();
            let (context, updates) = live_context(&engine, audio.at_rate(TARGET_RATE));
            let task = tokio::spawn(run_windows(context));
            assert!(feed(&tap, &ramp(total)).await);
            drop(tap);
            let transcript = task.await.unwrap().unwrap();

            // The recording that the batch path reads ends with the stop padding.
            let expected = batch_sliding(total + SILENCE, 35 * RATE, 30 * RATE);
            assert_eq!(commits(&decodes), expected, "{total} samples");
            assert!(decodes.lock().unwrap().iter().all(|decode| !decode.commit || decode.offset == 0));
            let text = expected.iter().map(|(start, end)| format!("{start}-{end}")).collect::<Vec<_>>().join(" ");
            assert_eq!(transcript, LiveTranscript { text: text.clone(), source_samples: total, authoritative: true });
            let last = updates.lock().unwrap().last().cloned().unwrap();
            assert_eq!(last, LiveUpdate { stable: text, volatile: String::new() }, "the last update is settled");
        }
    }

    #[tokio::test]
    async fn audio_is_resampled_before_it_is_cut_into_windows() {
        let (engine, decodes) = RangeEngine::shared(sliding());
        let (tap, audio) = audio_tap();
        let (context, _) = live_context(&engine, audio.at_rate(48_000));
        let task = tokio::spawn(run_windows(context));
        assert!(tap.send(vec![0.25; 48_000 * 2], 48_000));
        drop(tap);
        let transcript = task.await.unwrap().unwrap();
        assert_eq!(transcript.source_samples, 96_000, "the count is in capture-rate samples");
        let decoded: usize = commits(&decodes).iter().map(|(start, end)| end - start).sum();
        assert_eq!(decoded, 2 * RATE + SILENCE, "two seconds and the stop padding at 16 kHz");
    }

    /// Sends `audio` as a microphone does: 100 ms every 100 ms.
    async fn speak(tap: &crate::audio::recovery::AudioTap, audio: &[f32]) {
        for chunk in audio.chunks(RATE / 10) {
            assert!(tap.send(chunk.to_vec(), TARGET_RATE));
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Sends `audio` as fast as the transcription takes it.
    /// Returns false when the transcription stopped before the end.
    async fn feed(tap: &crate::audio::recovery::AudioTap, audio: &[f32]) -> bool {
        for chunk in audio.chunks(4096) {
            while tap.waiting() > RATE {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            if !tap.send(chunk.to_vec(), TARGET_RATE) {
                return false;
            }
        }
        true
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn previews_show_the_open_window_and_leave_the_engine_free_between_passes() {
        let (engine, decodes) = RangeEngine::shared(sliding());
        let (tap, audio) = audio_tap();
        let (context, updates) = live_context(&engine, audio.at_rate(TARGET_RATE));
        let task = tokio::spawn(run_windows(context));
        speak(&tap, &ramp(4 * RATE)).await;
        let passes = previews(&decodes);
        assert!(passes.len() >= 5, "about two previews a second: {passes:?}");
        assert!(passes.len() <= 10, "never more often than the pass gap permits: {passes:?}");
        assert!(passes.iter().all(|pass| pass.range.0 == 0 && pass.offset == 0));
        assert!(passes.windows(2).all(|pair| pair[1].range.1 >= pair[0].range.1 + MIN_FRESH_SAMPLES), "each preview has new audio");
        assert!(passes[0].range.1 >= MIN_PREVIEW_SAMPLES);
        assert!(commits(&decodes).is_empty(), "nothing is complete before the end");
        assert_eq!(updates.lock().unwrap().len(), passes.len());
        drop(tap);
        let transcript = task.await.unwrap().unwrap();
        assert_eq!(transcript.text, format!("0-{}", 4 * RATE + SILENCE));
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn previews_of_a_long_window_decode_only_its_newest_seconds() {
        let (engine, decodes) = RangeEngine::shared(sliding());
        let (tap, audio) = audio_tap();
        let (context, _) = live_context(&engine, audio.at_rate(TARGET_RATE));
        let task = tokio::spawn(run_windows(context));
        speak(&tap, &ramp(30 * RATE)).await;
        let passes = previews(&decodes);
        assert!(passes.last().unwrap().range.1 > 29 * RATE, "previews follow the audio to its end");
        for pair in passes.windows(2) {
            let (before, pass) = (pair[0], pair[1]);
            assert_eq!(pass.offset, pass.range.0, "the offset is the place in the open window");
            assert!(pass.range.1 - pass.range.0 <= PREVIEW_SAMPLES + RATE, "{pass:?}");
            assert!(pass.offset >= before.offset);
            if pass.offset > before.offset {
                assert!(before.range.1 - pass.offset >= PREVIEW_OVERLAP_SAMPLES - RATE / 10, "{before:?} then {pass:?}");
            }
        }
        assert!(passes.last().unwrap().offset > 20 * RATE);
        drop(tap);
        // The window of the transcript is still the whole recording.
        task.await.unwrap().unwrap();
        assert_eq!(commits(&decodes), [(0, 30 * RATE + SILENCE)]);
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn previews_stop_in_silence_after_one_that_settles_the_last_word() {
        let (engine, decodes) = RangeEngine::shared(sliding());
        let (tap, audio) = audio_tap();
        let (context, _) = live_context(&engine, audio.at_rate(TARGET_RATE));
        let task = tokio::spawn(run_windows(context));
        let room: Vec<f32> = [0.001_f32, -0.001].into_iter().cycle().take(RATE).collect();
        let voice: Vec<f32> = [0.2_f32, -0.2].into_iter().cycle().take(RATE).collect();
        // A second of the room, which also teaches the background level.
        speak(&tap, &room).await;
        speak(&tap, &voice).await;
        let spoken = previews(&decodes).len();
        assert!(spoken >= 2);
        speak(&tap, &room).await;
        speak(&tap, &room).await;
        // One preview can still hold the end of the speech; one more settles it.
        let settled = previews(&decodes).len();
        assert!(settled > spoken && settled <= spoken + 2, "{spoken} then {settled}");
        speak(&tap, &room).await;
        speak(&tap, &room).await;
        assert_eq!(previews(&decodes).len(), settled, "no preview of a silent room");
        for _ in 0..3 {
            speak(&tap, &room).await;
        }
        let stale = previews(&decodes).len();
        assert_eq!(stale, settled + 1, "one pass after four seconds without one");
        let settled = stale;
        speak(&tap, &voice).await;
        assert!(previews(&decodes).len() > settled, "speech starts the previews again");
        drop(tap);
        task.await.unwrap().unwrap();
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn a_failed_preview_is_skipped_but_a_failed_commit_ends_the_task() {
        let (engine, decodes) = RangeEngine::shared_with(sliding(), true, None);
        let (tap, audio) = audio_tap();
        let (context, updates) = live_context(&engine, audio.at_rate(TARGET_RATE));
        let task = tokio::spawn(run_windows(context));
        speak(&tap, &ramp(2 * RATE)).await;
        drop(tap);
        let transcript = task.await.unwrap().unwrap();
        assert!(!previews(&decodes).is_empty(), "previews ran");
        assert_eq!(transcript.text, format!("0-{}", 2 * RATE + SILENCE));
        assert_eq!(updates.lock().unwrap().len(), 1, "only the commit gave an update");

        let (engine, decodes) = RangeEngine::shared_with(sliding(), false, Some(1));
        let (tap, audio) = audio_tap();
        let (context, _) = live_context(&engine, audio.at_rate(TARGET_RATE));
        let task = tokio::spawn(run_windows(context));
        assert!(!feed(&tap, &ramp(80 * RATE)).await, "the task ended at the failed window");
        drop(tap);
        assert_eq!(task.await.unwrap().unwrap_err(), "the model failed");
        assert_eq!(commits(&decodes).len(), 2, "no window follows the failed one");
    }

    #[tokio::test]
    async fn a_transcription_ends_when_the_engine_is_replaced_or_begins_another_one() {
        // Settings can install another engine during a recording.
        let (engine, _) = RangeEngine::shared(sliding());
        let (tap, audio) = audio_tap();
        let (context, _) = live_context(&engine, audio.at_rate(TARGET_RATE));
        let task = tokio::spawn(run_windows(context));
        assert!(tap.send(ramp(RATE), TARGET_RATE));
        tokio::task::yield_now().await;
        *engine.lock().await = Box::new(crate::test_support::MockAsrEngine::with_text("another engine"));
        drop(tap);
        assert!(task.await.unwrap().is_err(), "the new engine has no part of this transcription");

        // A reload of the model, or a later recording, starts a new session.
        let (engine, decodes) = RangeEngine::shared(sliding());
        let (tap, audio) = audio_tap();
        let (context, _) = live_context(&engine, audio.at_rate(TARGET_RATE));
        let task = tokio::spawn(run_windows(context));
        assert!(tap.send(ramp(RATE), TARGET_RATE));
        while decodes.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
        with_engine(&engine, |engine| engine.live_begin("en", AsrTranscriptMode::Clean)).await.unwrap();
        drop(tap);
        let error = task.await.unwrap().unwrap_err();
        assert!(error.contains("no longer in progress"), "{error}");
    }

    #[tokio::test]
    async fn a_transcription_that_fell_behind_the_microphone_gives_no_transcript() {
        let (engine, decodes) = RangeEngine::shared(sliding());
        let (tap, audio) = audio_tap();
        let (context, _) = live_context(&engine, audio.at_rate(TARGET_RATE));
        assert!(tap.send(ramp(RATE), TARGET_RATE));
        // More than the tap holds: the writer drops the tap.
        assert!(!tap.send(vec![0.5; 10 * RATE], TARGET_RATE));
        drop(tap);
        let error = run_windows(context).await.unwrap_err();
        assert!(error.contains("fell behind"), "{error}");
        assert!(commits(&decodes).is_empty(), "no last window is decoded for a text that cannot be used");
    }

    #[tokio::test]
    async fn a_preview_only_plan_ends_at_the_end_of_the_audio_without_a_last_decode() {
        let (engine, decodes) = RangeEngine::shared(chunks(false));
        let (tap, audio) = audio_tap();
        let (context, _) = live_context(&engine, audio.at_rate(TARGET_RATE));
        let task = tokio::spawn(run_windows(context));
        let total = 50 * RATE;
        assert!(feed(&tap, &ramp(total)).await);
        drop(tap);
        let transcript = task.await.unwrap().unwrap();
        assert!(!transcript.authoritative);
        assert_eq!(transcript.source_samples, total);
        // (10 s + 20 s) / 2 = 15 s chunks while the audio arrived; the rest was never decoded.
        let committed = commits(&decodes);
        assert!(!committed.is_empty());
        assert!(committed.iter().all(|(start, end)| end - start == 15 * RATE), "{committed:?}");
        assert!(committed.last().unwrap().1 < total);
    }

    #[tokio::test]
    async fn the_handle_gives_the_transcript_and_stops_the_task_when_dropped() {
        // An engine without live transcription.
        let engine: SharedAsrEngine = Arc::new(tokio::sync::Mutex::new(
            Box::new(crate::test_support::MockAsrEngine::with_text("batch")) as Box<dyn AsrEngine>,
        ));
        let (_tap, audio) = audio_tap();
        let (context, _) = live_context(&engine, audio.at_rate(TARGET_RATE));
        let (handle, task) = live_job(7, context);
        assert_eq!(handle.generation, 7);
        assert_eq!(handle.options, ("en".to_owned(), AsrTranscriptMode::Clean));
        tokio::spawn(task);
        let error = handle.finish(Duration::from_secs(5)).await.unwrap_err();
        assert!(error.contains("only completed recordings"), "{error}");

        // A task that waits for audio stops when its handle is dropped.
        let (engine, _) = RangeEngine::shared(sliding());
        let (tap, audio) = audio_tap();
        let (context, _) = live_context(&engine, audio.at_rate(TARGET_RATE));
        let (handle, task) = live_job(8, context);
        let task = tokio::spawn(task);
        tokio::task::yield_now().await;
        drop(handle);
        tokio::time::timeout(Duration::from_secs(5), task).await.expect("the task ends").unwrap();
        drop(tap);

        // A transcription that is slower than the limit gives no result.
        let (engine, _) = RangeEngine::shared(sliding());
        let (_tap, audio) = audio_tap();
        let (context, _) = live_context(&engine, audio.at_rate(TARGET_RATE));
        let (handle, task) = live_job(9, context);
        tokio::spawn(task);
        let error = handle.finish(Duration::from_millis(50)).await.unwrap_err();
        assert!(error.contains("did not finish"), "{error}");
    }
}
