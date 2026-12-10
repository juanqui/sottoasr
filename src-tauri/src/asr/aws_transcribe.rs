//! Amazon Transcribe as a speech engine: the optional cloud mode.
//!
//! The engine holds no model. Each dictation is one `StartStreamTranscription`
//! request: 16 kHz PCM in 100 ms events, and the final results joined to the
//! text. A live transcription sends the audio while it is recorded and shows
//! the partial results (`live`). Without one, or when it fails, the recorded
//! WAV is read in pieces and sent after the stop. The AWS SDK resolves the
//! credentials of the selected profile and signs the request; SottoASR
//! stores no credential. The measurements behind each choice are in
//! docs/specs/2026-11-20-aws-transcribe-cloud-mode.md.

use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::{Duration, Instant};

use aws_config::retry::RetryConfig;
use aws_sdk_transcribestreaming::error::{ProvideErrorMetadata, SdkError};
use aws_sdk_transcribestreaming::primitives::Blob;
use aws_sdk_transcribestreaming::types::error::AudioStreamError;
use aws_sdk_transcribestreaming::types::{AudioEvent, AudioStream, LanguageCode, MediaEncoding, TranscriptResultStream};
use aws_sdk_transcribestreaming::Client;

use super::engine::{AsrEngine, AsrResult};
use super::live::{Caption, LiveContext, LiveTask, LiveTranscript, LiveUpdate};
use crate::audio::recovery::TappedAudio;
use crate::audio::resample::{Resampler16k, TARGET_RATE};
use crate::audio::wav::TRAILING_SILENCE_MS;
use crate::aws::profiles::{self as aws_profiles, AwsProfile};
use crate::aws::{self, Cause};
use crate::models::AwsTranscribeSettings;

pub const BACKEND_NAME: &str = "AWS Transcribe";

/// The Regions with an Amazon Transcribe streaming endpoint
/// (docs.aws.amazon.com/general/latest/gr/transcribe.html, 2026-11-20).
pub const REGIONS: [(&str, &str); 20] = [
    ("us-east-1", "US East (N. Virginia)"),
    ("us-east-2", "US East (Ohio)"),
    ("us-west-2", "US West (Oregon)"),
    ("af-south-1", "Africa (Cape Town)"),
    ("ap-northeast-1", "Asia Pacific (Tokyo)"),
    ("ap-northeast-2", "Asia Pacific (Seoul)"),
    ("ap-south-1", "Asia Pacific (Mumbai)"),
    ("ap-southeast-1", "Asia Pacific (Singapore)"),
    ("ap-southeast-2", "Asia Pacific (Sydney)"),
    ("ap-southeast-5", "Asia Pacific (Malaysia)"),
    ("ap-southeast-7", "Asia Pacific (Thailand)"),
    ("ca-central-1", "Canada (Central)"),
    ("eu-central-1", "Europe (Frankfurt)"),
    ("eu-central-2", "Europe (Zurich)"),
    ("eu-west-1", "Europe (Ireland)"),
    ("eu-west-2", "Europe (London)"),
    ("mx-central-1", "Mexico (Central)"),
    ("sa-east-1", "South America (São Paulo)"),
    ("us-gov-east-1", "AWS GovCloud (US-East)"),
    ("us-gov-west-1", "AWS GovCloud (US-West)"),
];

/// 100 ms of 16 kHz audio per event: inside the 50 to 200 ms that AWS
/// recommends. 50 ms events changed a word in the measurements.
const EVENT_SAMPLES: usize = 1_600;

/// Events of a live request that wait for the service: 0.8 s of audio.
/// When the service takes them more slowly than the microphone delivers,
/// the audio waits in the tap, which has its own limit.
const LIVE_EVENT_QUEUE: usize = 8;

/// The language codes that the streaming API of this SDK version accepts.
pub fn languages() -> &'static [&'static str] {
    LanguageCode::values()
}

/// The format rules of the AWS options. They do not depend on the engine
/// that is selected, and they need no file or network.
pub fn validate(settings: &AwsTranscribeSettings) -> Result<(), String> {
    if let Some(profile) = &settings.profile {
        if profile.chars().count() > 128 || profile.chars().any(char::is_control) {
            return Err("The AWS profile name is not valid.".into());
        }
    }
    if let Some(region) = &settings.region {
        if !REGIONS.iter().any(|(code, _)| code == region) {
            return Err("Choose a Region where Amazon Transcribe streaming is available.".into());
        }
    }
    if !languages().contains(&settings.language.as_str()) {
        return Err("Choose a language that Amazon Transcribe streaming supports.".into());
    }
    if let Some(name) = &settings.vocabulary_name {
        let allowed = |character: char| character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-');
        if name.is_empty() || name.len() > 200 || !name.chars().all(allowed) {
            return Err("The custom vocabulary name can have letters, digits, dots, hyphens and underscores only.".into());
        }
    }
    Ok(())
}

/// Where a request goes and what it asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Target {
    profile: String,
    region: String,
    language: String,
    vocabulary_name: Option<String>,
}

/// The selected profile must be in the AWS files. The Region is the one of
/// the settings, else the one of the profile.
fn resolve(settings: &AwsTranscribeSettings, profiles: &[AwsProfile]) -> Result<Target, String> {
    let (profile, region) = aws::resolve(settings.profile.as_deref(), settings.region.as_deref(), profiles, BACKEND_NAME)?;
    Ok(Target { profile, region, language: settings.language.clone(), vocabulary_name: settings.vocabulary_name.clone() })
}

/// What Settings says about the cloud engine: the Region and the profile in
/// use, or why no request can be made.
pub fn describe(settings: &AwsTranscribeSettings, profiles: &[AwsProfile]) -> Result<String, String> {
    let target = resolve(settings, profiles)?;
    Ok(format!("SottoASR sends each dictation to Amazon Transcribe in {} with the AWS profile {}.", target.region, target.profile))
}

/// The audio of one request.
enum Input {
    File(PathBuf),
    Samples { samples: Arc<Vec<f32>>, rate: u32 },
}

/// The next block of mono samples at the source rate. Empty at the end.
type ReadBlock = Box<dyn FnMut() -> Result<Vec<f32>, String> + Send>;

/// 16 kHz mono 16-bit PCM, made in pieces while the service accepts data, so
/// that a long recording is never in memory as a whole.
struct PcmSource {
    read: ReadBlock,
    resampler: Resampler16k,
    /// 16 kHz samples that are not sent yet.
    ready: Vec<f32>,
    finished: bool,
    duration_secs: f64,
}

impl Input {
    fn open(&self) -> Result<PcmSource, String> {
        let (read, rate, duration_secs): (ReadBlock, u32, f64) = match self {
            Input::File(path) => {
                let mut recording = crate::audio::wav::MonoWav::open(path)?;
                let (rate, duration_secs) = (recording.sample_rate, recording.duration_secs);
                (Box::new(move || recording.next_block()), rate, duration_secs)
            }
            Input::Samples { samples, rate } => {
                let (samples, rate) = (Arc::clone(samples), *rate);
                if rate == 0 {
                    return Err("The audio has no sample rate.".into());
                }
                let duration_secs = samples.len() as f64 / rate as f64;
                let block = (rate as usize / 10).max(1);
                let mut position = 0;
                let read = move || -> Result<Vec<f32>, String> {
                    let end = (position + block).min(samples.len());
                    let piece = samples[position..end].to_vec();
                    position = end;
                    Ok(piece)
                };
                (Box::new(read), rate, duration_secs)
            }
        };
        Ok(PcmSource {
            read,
            resampler: Resampler16k::new(rate)?,
            ready: Vec::with_capacity(2 * EVENT_SAMPLES),
            finished: false,
            duration_secs,
        })
    }
}

impl PcmSource {
    /// The next event of at most 100 ms, as little-endian 16-bit samples.
    /// `None` after the last one.
    fn next_event(&mut self) -> Result<Option<Vec<u8>>, String> {
        while self.ready.len() < EVENT_SAMPLES && !self.finished {
            let block = (self.read)()?;
            if block.is_empty() {
                self.resampler.finish(&mut self.ready)?;
                self.finished = true;
            } else {
                self.resampler.push(&block, &mut self.ready)?;
            }
        }
        Ok(pcm_event(&mut self.ready))
    }
}

/// Takes the next event of at most 100 ms from `ready`, as little-endian
/// 16-bit samples. `None` when nothing is ready.
fn pcm_event(ready: &mut Vec<f32>) -> Option<Vec<u8>> {
    if ready.is_empty() {
        return None;
    }
    let count = ready.len().min(EVENT_SAMPLES);
    Some(ready.drain(..count)
        .flat_map(|sample| ((sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16).to_le_bytes())
        .collect())
}

fn audio_event(bytes: Vec<u8>) -> Result<AudioStream, AudioStreamError> {
    Ok(AudioStream::AudioEvent(AudioEvent::builder().audio_chunk(Blob::new(bytes)).build()))
}

/// The audio events of a request for a recording. The SDK polls this only
/// while the service accepts data, so the file is read at the speed of the
/// service. A read error ends the audio and is left in `read_error`.
fn audio_events(
    source: PcmSource,
    read_error: Arc<Mutex<Option<String>>>,
) -> impl futures_util::Stream<Item = Result<AudioStream, AudioStreamError>> + Send + Sync + 'static {
    // The SDK requires `Sync`. Only this closure uses the source.
    let mut source = Mutex::new(source);
    futures_util::stream::poll_fn(move |_| {
        let source = source.get_mut().unwrap_or_else(|error| error.into_inner());
        Poll::Ready(match source.next_event() {
            Ok(Some(bytes)) => Some(audio_event(bytes)),
            Ok(None) => None,
            Err(error) => {
                *read_error.lock().unwrap_or_else(|error| error.into_inner()) = Some(error);
                None
            }
        })
    })
}

/// Reads the recording in progress from `audio` and sends it to `events` as
/// 16 kHz PCM, 100 ms at a time, while it arrives. After the last chunk it
/// sends the silence that a stopped recording gets in its file, so the
/// service hears what it hears from the file. Returns the capture-rate
/// samples that it sent.
async fn pump_live_audio(mut audio: TappedAudio, events: tokio::sync::mpsc::Sender<Vec<u8>>) -> Result<usize, String> {
    let mut resampler = Resampler16k::new(audio.sample_rate)?;
    let mut ready = Vec::with_capacity(2 * EVENT_SAMPLES);
    let mut source_samples = 0;
    let mut ended = false;
    loop {
        while ready.len() < EVENT_SAMPLES && !ended {
            match audio.recv().await {
                Some(chunk) => {
                    source_samples += chunk.len();
                    resampler.push(&chunk, &mut ready)?;
                }
                None if audio.truncated() => return Err("it fell behind the microphone".into()),
                None => {
                    let silence = audio.sample_rate as u64 * TRAILING_SILENCE_MS as u64 / 1000;
                    resampler.push(&vec![0.0; silence as usize], &mut ready)?;
                    resampler.finish(&mut ready)?;
                    ended = true;
                }
            }
        }
        let Some(event) = pcm_event(&mut ready) else { return Ok(source_samples) };
        if events.send(event).await.is_err() {
            return Err("Amazon Transcribe ended the request before the recording ended".into());
        }
    }
}

/// The text of a request while its results arrive.
#[derive(Default)]
struct Transcript {
    /// The final results so far.
    parts: Vec<String>,
    /// The newest result that can still change.
    partial: String,
}

impl Transcript {
    /// Takes the results of one event. A final result joins the text; a
    /// partial result replaces the one before it.
    fn take(&mut self, results: Vec<aws_sdk_transcribestreaming::types::Result>) {
        for result in results {
            let partial = result.is_partial;
            let text = result.alternatives.unwrap_or_default().into_iter().next()
                .and_then(|alternative| alternative.transcript)
                .map(|text| text.trim().to_owned())
                .filter(|text| !text.is_empty());
            if partial {
                self.partial = text.unwrap_or_default();
            } else {
                self.parts.extend(text);
                self.partial.clear();
            }
        }
    }

    /// The text so far, the final results and then the partial one, and
    /// the length of the part that is final.
    fn text(&self, separator: &str) -> (String, usize) {
        let mut text = self.parts.join(separator);
        if !text.is_empty() && !self.partial.is_empty() {
            text.push_str(separator);
        }
        let settled = text.len();
        text.push_str(&self.partial);
        (text, settled)
    }
}

/// Why a request gave no text, as a sentence for the user.
struct Failed {
    text: String,
    /// A connection problem before any result: the same request can go again.
    retry: bool,
}

/// One request: sends `audio` and joins the final results. `on_results`
/// sees the text after each event with results.
async fn receive(
    client: &Client,
    target: &Target,
    audio: impl futures_util::Stream<Item = Result<AudioStream, AudioStreamError>> + Send + Sync + 'static,
    mut on_results: impl FnMut(&Transcript),
) -> Result<String, Failed> {
    let mut call = client.start_stream_transcription()
        .language_code(LanguageCode::from(target.language.as_str()))
        .media_sample_rate_hertz(TARGET_RATE as i32)
        .media_encoding(MediaEncoding::Pcm)
        .audio_stream(audio.into());
    if let Some(name) = &target.vocabulary_name {
        call = call.vocabulary_name(name);
    }
    let mut output = call.send().await.map_err(|error| failed(&error, target, true))?;
    let mut transcript = Transcript::default();
    loop {
        match output.transcript_result_stream.recv().await {
            Ok(Some(TranscriptResultStream::TranscriptEvent(event))) => {
                let results = event.transcript.and_then(|transcript| transcript.results).unwrap_or_default();
                if !results.is_empty() {
                    transcript.take(results);
                    on_results(&transcript);
                }
            }
            Ok(Some(_)) => {}
            Ok(None) => return Ok(transcript.parts.join(separator(&target.language))),
            Err(error) => return Err(failed(&error, target, false)),
        }
    }
}

/// The request for a recording that is complete.
async fn request(client: &Client, target: &Target, source: PcmSource) -> Result<String, Failed> {
    let read_error = Arc::new(Mutex::new(None));
    let received = receive(client, target, audio_events(source, Arc::clone(&read_error)), |_| {}).await;
    // A recording that could not be read ends the audio early. That is the
    // cause to report, whatever the service then answered.
    if let Some(error) = read_error.lock().unwrap_or_else(|error| error.into_inner()).take() {
        return Err(Failed { text: error, retry: false });
    }
    received
}

/// The audio of a live request: the events that the pump made. After
/// `abandoned` is set, the audio ends at once, without the events that
/// still wait: the SDK sends the audio from a task of its own, which
/// continues after the request was given up.
fn live_audio(
    mut events: tokio::sync::mpsc::Receiver<Vec<u8>>,
    abandoned: Arc<AtomicBool>,
) -> impl futures_util::Stream<Item = Result<AudioStream, AudioStreamError>> + Send + Sync + 'static {
    futures_util::stream::poll_fn(move |context| {
        if abandoned.load(Ordering::Acquire) {
            return Poll::Ready(None);
        }
        events.poll_recv(context).map(|event| event.map(audio_event))
    })
}

/// Sets its flag when it is dropped.
struct SetOnDrop(Arc<AtomicBool>);

impl Drop for SetOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// The request for a recording in progress: the service receives the audio
/// while it is recorded, and `on_update` receives the text so far. Fails
/// without a second request when the connection or the service fails: the
/// audio that was sent is gone, and the pipeline sends the file after the stop.
/// When the caller drops this future (a cancel), no more audio is sent.
async fn live_request(
    session: &Session,
    audio: TappedAudio,
    on_update: Box<dyn Fn(LiveUpdate) + Send + Sync>,
) -> Result<LiveTranscript, String> {
    let (events, receiver) = tokio::sync::mpsc::channel(LIVE_EVENT_QUEUE);
    let separator = separator(&session.target.language);
    let abandoned = Arc::new(AtomicBool::new(false));
    let stream = live_audio(receiver, Arc::clone(&abandoned));
    let _abandon = SetOnDrop(abandoned);
    // The final results are stable, and so are the words of the partial
    // result that the result before it also had.
    let mut caption = Caption::default();
    let received = async {
        let show = |transcript: &Transcript| {
            let (text, settled) = transcript.text(separator);
            on_update(caption.update(&text, settled));
        };
        receive(&session.client, &session.target, stream, show).await.map_err(|failure| failure.text)
    };
    // The first failure ends both: no audio goes to a request that failed,
    // and no request stays open for audio that stopped.
    let (source_samples, text) = tokio::try_join!(pump_live_audio(audio, events), received)?;
    on_update(LiveUpdate { stable: text.clone(), volatile: String::new() });
    Ok(LiveTranscript { text, source_samples, authoritative: true })
}

/// Japanese and Chinese have no space between the parts of a text.
fn separator(language: &str) -> &'static str {
    if language.starts_with("ja") || language.starts_with("zh") { "" } else { " " }
}

/// 30 s plus half the audio, for one request. It ends before the deadline of
/// the pipeline (60 s plus half the audio), so a request that hangs returns
/// its own error and releases the engine. The service needs about a quarter
/// of the audio duration.
fn time_limit(duration_secs: f64) -> Duration {
    Duration::from_secs(30) + Duration::from_secs_f64(duration_secs.max(0.0) / 2.0)
}

fn failed<E, R>(error: &SdkError<E, R>, target: &Target, at_start: bool) -> Failed
where
    E: ProvideErrorMetadata + std::error::Error + 'static,
    R: std::fmt::Debug + 'static,
{
    let (text, retry) = match aws::cause(error) {
        Cause::Service { code, message } => (service_text(code.as_deref(), message.as_deref(), target), false),
        Cause::Credentials(cause) => (aws::credentials_text(&cause, &target.profile), false),
        Cause::Connection => {
            log::warn!("AWS Transcribe request failed: {}", aws::causes(error));
            (format!("Could not connect to Amazon Transcribe in {}. Examine your internet connection.", target.region), at_start)
        }
        Cause::Other(cause) => {
            log::warn!("AWS Transcribe request failed: {}", aws::causes(error));
            (format!("Amazon Transcribe had an error: {}", aws::shortened(&cause)), false)
        }
    };
    Failed { text, retry }
}

fn service_text(code: Option<&str>, message: Option<&str>, target: &Target) -> String {
    let detail = aws::shortened(message.or(code).unwrap_or("no detail"));
    let code = code.unwrap_or_default();
    if let Some(text) = aws::rejected_credentials_text(code, &target.profile) {
        return text;
    }
    match code {
        "AccessDeniedException" | "AccessDenied" => format!(
            "AWS profile \"{}\" cannot use Amazon Transcribe. It needs the permission transcribe:StartStreamTranscription.",
            target.profile
        ),
        "NotAuthorizedException" => format!("Amazon Transcribe is not available to this account in {}.", target.region),
        "BadRequestException" => format!("Amazon Transcribe did not accept the request: {detail}"),
        "LimitExceededException" | "ThrottlingException" | "TooManyRequestsException" => {
            "Amazon Transcribe has too many requests for this account. Try again in a moment.".into()
        }
        _ => format!("Amazon Transcribe had an error: {detail}"),
    }
}

/// The client for one target. An audio stream cannot be sent again by the
/// SDK, so its retries are off; `transcribe` sends the request again.
async fn client(target: &Target) -> Client {
    Client::new(&aws::sdk_config(&target.profile, &target.region, RetryConfig::disabled()).await)
}

struct Session {
    target: Target,
    /// Kept after each request that succeeds: it caches the credentials
    /// until they expire and keeps the connection.
    client: Client,
}

/// The session leaves `kept` for a request and returns only after a
/// success. After a failure, the next request reads the AWS files again:
/// the user can sign in or repair them and try again.
async fn open_session(kept: &Mutex<Option<Session>>, settings: &AwsTranscribeSettings) -> Result<Session, String> {
    let session = kept.lock().unwrap_or_else(|error| error.into_inner()).take();
    match session {
        Some(session) => Ok(session),
        None => {
            let target = resolve(settings, &aws_profiles::list().await?)?;
            let client = client(&target).await;
            Ok(Session { target, client })
        }
    }
}

/// The cloud speech engine. It never holds a model.
pub struct TranscribeEngine {
    settings: AwsTranscribeSettings,
    /// Shared with a live transcription, which runs without the engine lock.
    session: Arc<Mutex<Option<Session>>>,
}

impl TranscribeEngine {
    pub fn new(settings: AwsTranscribeSettings) -> Self {
        Self { settings, session: Arc::default() }
    }

    async fn transcribe(&mut self, input: Input) -> Result<AsrResult, String> {
        let started = Instant::now();
        let session = open_session(&self.session, &self.settings).await?;
        let mut retried = false;
        let (text, duration_secs) = loop {
            let source = input.open()?;
            let duration_secs = source.duration_secs;
            let attempt = request(&session.client, &session.target, source);
            match tokio::time::timeout(time_limit(duration_secs), attempt).await {
                Ok(Ok(text)) => break (text, duration_secs),
                Ok(Err(failure)) if failure.retry && !retried => {
                    retried = true;
                    log::warn!("AWS Transcribe: no connection; sending the request once more");
                }
                Ok(Err(failure)) => return Err(failure.text),
                Err(_) => return Err("Amazon Transcribe did not answer in time.".into()),
            }
        };
        let processing_time_secs = started.elapsed().as_secs_f64();
        log::info!(
            "AWS Transcribe: {duration_secs:.1}s of audio in {processing_time_secs:.1}s ({}, profile {})",
            session.target.region, session.target.profile
        );
        *self.session.lock().unwrap_or_else(|error| error.into_inner()) = Some(session);
        Ok(AsrResult {
            text,
            unboosted_text: None,
            duration_secs,
            processing_time_secs,
            rtfx: if processing_time_secs > 0.0 { (duration_secs / processing_time_secs) as f32 } else { 0.0 },
        })
    }
}

/// The engine is called on a blocking worker (`with_engine`), where the
/// handle of the application runtime can drive the request.
fn block_on<T>(request: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    tokio::runtime::Handle::try_current()
        .map_err(|_| "AWS Transcribe needs the application runtime.".to_owned())?
        .block_on(request)
}

impl AsrEngine for TranscribeEngine {
    /// Nothing to load, and no request: the first dictation makes the client.
    fn init(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn is_ready(&self) -> bool {
        true
    }

    fn transcribe_file(&mut self, path: &str) -> Result<AsrResult, String> {
        block_on(self.transcribe(Input::File(path.into())))
    }

    fn transcribe_samples(&mut self, samples: &[f32], sample_rate: u32) -> Result<AsrResult, String> {
        block_on(self.transcribe(Input::Samples { samples: Arc::new(samples.to_vec()), rate: sample_rate }))
    }

    fn is_model_available(&self) -> bool {
        true
    }

    fn backend_name(&self) -> &'static str {
        BACKEND_NAME
    }

    /// One request for the recording in progress. The audio leaves this Mac
    /// while the user speaks.
    fn live(&mut self, context: LiveContext) -> Option<LiveTask> {
        let settings = self.settings.clone();
        let kept = Arc::clone(&self.session);
        Some(Box::pin(async move {
            let LiveContext { audio, on_update, .. } = context;
            let session = open_session(&kept, &settings).await?;
            let started = Instant::now();
            let transcript = live_request(&session, audio, on_update).await?;
            log::info!(
                "AWS Transcribe: live request of {:.1}s ({}, profile {})",
                started.elapsed().as_secs_f64(), session.target.region, session.target.profile
            );
            *kept.lock().unwrap_or_else(|error| error.into_inner()) = Some(session);
            Ok(transcript)
        }))
    }
}

/// The result of a connection test.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ConnectionTest {
    pub region: String,
    pub seconds: f64,
}

/// Sends one second of silence with these options through a new client. The
/// service then accepted the credentials, the permission, the Region, the
/// language and the custom vocabulary. Silence gives no text.
pub async fn test_connection(settings: &AwsTranscribeSettings) -> Result<ConnectionTest, String> {
    let mut settings = settings.clone();
    settings.normalize();
    validate(&settings)?;
    let mut engine = TranscribeEngine::new(settings);
    let silence = Input::Samples { samples: Arc::new(vec![0.0; TARGET_RATE as usize]), rate: TARGET_RATE };
    let result = engine.transcribe(silence).await?;
    let session = engine.session.lock().unwrap_or_else(|error| error.into_inner()).take();
    let region = session.map(|session| session.target.region).unwrap_or_default();
    Ok(ConnectionTest { region, seconds: result.processing_time_secs })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(profile: Option<&str>, region: Option<&str>) -> AwsTranscribeSettings {
        AwsTranscribeSettings {
            profile: profile.map(str::to_owned),
            region: region.map(str::to_owned),
            ..Default::default()
        }
    }

    fn target() -> Target {
        Target { profile: "work".into(), region: "eu-west-1".into(), language: "en-US".into(), vocabulary_name: None }
    }

    #[test]
    fn the_format_rules_accept_the_defaults_and_name_each_bad_value() {
        assert_eq!(validate(&AwsTranscribeSettings::default()), Ok(()));
        assert_eq!(validate(&settings(Some("work"), Some("us-west-2"))), Ok(()));
        let message = |settings: &AwsTranscribeSettings| validate(settings).unwrap_err();
        assert!(message(&settings(Some("bad\nname"), None)).contains("profile name"));
        assert!(message(&settings(Some(&"p".repeat(129)), None)).contains("profile name"));
        // A Region that exists but has no streaming endpoint.
        assert!(message(&settings(None, Some("eu-north-1"))).contains("Region"));
        let language = AwsTranscribeSettings { language: "xx-YY".into(), ..Default::default() };
        assert!(message(&language).contains("language"));
        for name in ["with space", "slash/name", ""] {
            let vocabulary = AwsTranscribeSettings { vocabulary_name: Some(name.into()), ..Default::default() };
            assert!(message(&vocabulary).contains("custom vocabulary"), "{name:?}");
        }
        let vocabulary = AwsTranscribeSettings { vocabulary_name: Some("team.words_2-b".into()), ..Default::default() };
        assert_eq!(validate(&vocabulary), Ok(()));
        assert!(languages().contains(&"en-US") && languages().len() > 50);
    }

    #[test]
    fn the_region_of_the_settings_wins_and_the_profile_must_exist() {
        let profiles = [
            AwsProfile { name: "work".into(), region: Some("eu-west-1".into()) },
            AwsProfile { name: "bare".into(), region: None },
        ];
        assert_eq!(resolve(&settings(Some("work"), None), &profiles).unwrap().region, "eu-west-1");
        assert_eq!(resolve(&settings(Some("work"), Some("us-east-2")), &profiles).unwrap().region, "us-east-2");
        assert_eq!(resolve(&settings(Some("bare"), Some("us-east-2")), &profiles).unwrap().region, "us-east-2");
        assert!(resolve(&settings(Some("bare"), None), &profiles).unwrap_err().contains("has no Region"));
        assert!(resolve(&settings(Some("gone"), Some("us-east-2")), &profiles).unwrap_err().contains("was not found"));
        assert!(resolve(&settings(None, Some("us-east-2")), &profiles).unwrap_err().contains("Choose an AWS profile"));
    }

    /// Every event of a source, and the count of 16-bit samples in them.
    fn all_events(input: &Input) -> (Vec<Vec<u8>>, usize) {
        let mut source = input.open().unwrap();
        let mut events = Vec::new();
        while let Some(event) = source.next_event().unwrap() {
            events.push(event);
        }
        assert!(source.next_event().unwrap().is_none(), "the end stays the end");
        let samples = events.iter().map(|event| event.len() / 2).sum();
        (events, samples)
    }

    fn write_wav(path: &std::path::Path, spec: hound::WavSpec, frames: usize) {
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        for index in 0..frames * spec.channels as usize {
            let value = ((index % 200) as f32 / 100.0 - 1.0) * 0.5;
            match spec.sample_format {
                hound::SampleFormat::Float => writer.write_sample(value).unwrap(),
                hound::SampleFormat::Int => writer.write_sample((value * f32::from(i16::MAX)) as i16).unwrap(),
            }
        }
        writer.finalize().unwrap();
    }

    #[test]
    fn a_recording_becomes_100_ms_events_of_16_khz_16_bit_mono() {
        let directory = tempfile::tempdir().unwrap();
        // The format of a SottoASR recording: mono 32-bit float at the device rate.
        let recording = directory.path().join("recording.wav");
        let float = hound::WavSpec { channels: 1, sample_rate: 48_000, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
        write_wav(&recording, float, 48_000 + 4_800 / 2);
        let input = Input::File(recording);
        assert!((input.open().unwrap().duration_secs - 1.05).abs() < 1e-9);
        let (events, samples) = all_events(&input);
        assert_eq!(samples, 16_800, "1.05 s at 16 kHz");
        assert_eq!(events.len(), 11);
        assert!(events[..10].iter().all(|event| event.len() == 2 * EVENT_SAMPLES));
        assert_eq!(events[10].len(), 2 * 800);

        // Another program's file: 16-bit stereo at 44.1 kHz.
        let stereo = directory.path().join("stereo.wav");
        let int = hound::WavSpec { channels: 2, sample_rate: 44_100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        write_wav(&stereo, int, 44_100);
        assert_eq!(all_events(&Input::File(stereo)).1, 16_000);

        assert!(Input::File(directory.path().join("missing.wav")).open().err().unwrap().contains("Could not read the recording"));
    }

    #[test]
    fn samples_in_memory_keep_their_values_and_silence_stays_silence() {
        let tone: Vec<f32> = (0..16_000).map(|index| if index % 2 == 0 { 0.5 } else { -0.5 }).collect();
        let (events, samples) = all_events(&Input::Samples { samples: Arc::new(tone), rate: TARGET_RATE });
        assert_eq!(samples, 16_000);
        assert_eq!(&events[0][..4], &[0xFF, 0x3F, 0x01, 0xC0], "0.5 and -0.5 as little-endian 16-bit");

        // The audio of a connection test.
        let (events, samples) = all_events(&Input::Samples { samples: Arc::new(vec![0.0; TARGET_RATE as usize]), rate: TARGET_RATE });
        assert_eq!(samples, 16_000);
        assert!(events.iter().flatten().all(|byte| *byte == 0));

        let (events, samples) = all_events(&Input::Samples { samples: Arc::new(Vec::new()), rate: 48_000 });
        assert!(events.is_empty() && samples == 0);
    }

    #[test]
    fn each_service_error_has_its_own_sentence() {
        let target = target();
        let text = |code: &str, message: &str| service_text(Some(code), Some(message), &target);
        assert_eq!(
            text("AccessDeniedException", "User: arn:aws:sts::1:assumed-role/x is not authorized to perform: transcribe:StartStreamTranscription"),
            "AWS profile \"work\" cannot use Amazon Transcribe. It needs the permission transcribe:StartStreamTranscription."
        );
        for code in ["UnrecognizedClientException", "ExpiredTokenException", "InvalidSignatureException"] {
            assert_eq!(text(code, "The security token included in the request is invalid"),
                "The credentials of AWS profile \"work\" are not valid or are expired. Sign in again.");
        }
        assert_eq!(text("NotAuthorizedException", "Your account isn't authorized to call this operation."),
            "Amazon Transcribe is not available to this account in eu-west-1.");
        assert_eq!(text("BadRequestException", "The specified vocabulary doesn't exist. Check the name and try your request again."),
            "Amazon Transcribe did not accept the request: The specified vocabulary doesn't exist. Check the name and try your request again.");
        assert!(text("LimitExceededException", "Too many").contains("too many requests"));
        assert_eq!(text("InternalFailureException", "boom"), "Amazon Transcribe had an error: boom");
        assert_eq!(service_text(None, None, &target), "Amazon Transcribe had an error: no detail");
        // The list of every valid language is longer than a message can be.
        let long = text("BadRequestException", &"x".repeat(2_000));
        assert!(long.chars().count() < 360 && long.ends_with('…'), "{}", long.chars().count());
    }

    #[test]
    fn an_sdk_error_becomes_the_sentence_of_its_cause() {
        use aws_credential_types::provider::error::CredentialsError;
        use aws_sdk_transcribestreaming::error::{ConnectorError, ErrorMetadata};
        use aws_sdk_transcribestreaming::operation::start_stream_transcription::StartStreamTranscriptionError;
        type Error = SdkError<StartStreamTranscriptionError, ()>;
        let target = target();

        let metadata = ErrorMetadata::builder().code("AccessDeniedException").message("User is not authorized").build();
        let denied = failed(&Error::service_error(StartStreamTranscriptionError::generic(metadata), ()), &target, true);
        assert!(denied.text.contains("transcribe:StartStreamTranscription"), "{}", denied.text);
        assert!(!denied.retry);

        // A credential provider error is inside a dispatch failure. It is
        // not a connection problem, and a second request cannot repair it.
        let provider = CredentialsError::provider_error("external process exited with code exit status: 1. Stderr: sign in first");
        let credentials = failed(&Error::dispatch_failure(ConnectorError::other(provider.into(), None)), &target, true);
        assert_eq!(
            credentials.text,
            "Could not get credentials for AWS profile \"work\": external process exited with code exit status: 1. Stderr: sign in first."
        );
        assert!(!credentials.retry);

        let refused = || Error::dispatch_failure(ConnectorError::io("connection refused".into()));
        let at_start = failed(&refused(), &target, true);
        assert_eq!(at_start.text, "Could not connect to Amazon Transcribe in eu-west-1. Examine your internet connection.");
        assert!(at_start.retry, "no result arrived yet: the request can go again");
        assert!(!failed(&refused(), &target, false).retry, "results arrived: no second request");

        let timeout = failed(&Error::timeout_error("the connection took too long"), &target, true);
        assert!(timeout.text.starts_with("Could not connect to Amazon Transcribe") && timeout.retry);
    }

    #[test]
    fn results_join_with_a_space_except_in_japanese_and_chinese() {
        assert_eq!(separator("en-US"), " ");
        assert_eq!(separator("de-CH"), " ");
        assert_eq!(separator("ja-JP"), "");
        assert_eq!(separator("zh-TW"), "");
    }

    fn result(text: &str, partial: bool) -> aws_sdk_transcribestreaming::types::Result {
        use aws_sdk_transcribestreaming::types::Alternative;
        aws_sdk_transcribestreaming::types::Result::builder()
            .is_partial(partial)
            .alternatives(Alternative::builder().transcript(text).build())
            .build()
    }

    #[test]
    fn final_results_and_the_words_that_two_partial_results_share_are_stable() {
        let mut transcript = Transcript::default();
        let mut caption = Caption::default();
        let mut shown = |transcript: &Transcript, separator: &str| {
            let (text, settled) = transcript.text(separator);
            let update = caption.update(&text, settled);
            (update.stable, update.volatile)
        };
        transcript.take(vec![result("the morn", true)]);
        assert_eq!(shown(&transcript, " "), ("".into(), "the morn".into()));
        transcript.take(vec![result("the morning train", true)]);
        assert_eq!(shown(&transcript, " "), ("the ".into(), "morning train".into()));
        // The final result changes a letter of the partial one: it is stable at once.
        transcript.take(vec![result(" The morning train left. ", false)]);
        assert_eq!(shown(&transcript, " "), ("The morning train left.".into(), "".into()));
        // One event can end a result and start the next one.
        transcript.take(vec![result("Please send", false), result("the rev", true)]);
        assert_eq!(shown(&transcript, " "), ("The morning train left. Please send ".into(), "the rev".into()));
        transcript.take(vec![result("the revised budget", true)]);
        assert_eq!(shown(&transcript, " "), ("The morning train left. Please send the ".into(), "revised budget".into()));
        // A result without text changes nothing but ends the partial one.
        transcript.take(vec![result("", false)]);
        assert_eq!(transcript.parts, ["The morning train left.", "Please send"]);
        assert_eq!(transcript.text(""), ("The morning train left.Please send".into(), 34));
    }

    /// Every event that the pump sends for `chunks` of a recording, and its result.
    async fn pumped(rate: u32, chunks: Vec<Vec<f32>>) -> (Vec<u8>, Vec<usize>, Result<usize, String>) {
        let (tap, outlet) = crate::audio::recovery::audio_tap();
        let (events, mut receiver) = tokio::sync::mpsc::channel(LIVE_EVENT_QUEUE);
        let pump = tokio::spawn(pump_live_audio(outlet.at_rate(rate), events));
        let feed = tokio::spawn(async move {
            for chunk in chunks {
                if !tap.send(chunk, rate) {
                    break;
                }
                tokio::task::yield_now().await;
            }
        });
        let (mut bytes, mut sizes) = (Vec::new(), Vec::new());
        while let Some(event) = receiver.recv().await {
            sizes.push(event.len());
            bytes.extend(event);
        }
        feed.await.unwrap();
        (bytes, sizes, pump.await.unwrap())
    }

    #[tokio::test]
    async fn a_live_recording_is_sent_as_the_events_of_its_file() {
        // 1.05 s at 48 kHz, in buffers of a size that fits no block of the resampler.
        let recorded: Vec<f32> = (0..50_400).map(|index| ((index % 200) as f32 / 100.0 - 1.0) * 0.5).collect();
        let chunks = recorded.chunks(441).map(<[f32]>::to_vec).collect();
        let (bytes, sizes, sent) = pumped(48_000, chunks).await;
        assert_eq!(sent, Ok(50_400), "the count is in capture-rate samples");
        assert_eq!(bytes.len() / 2, 16_800 + 12_000, "1.05 s and the 0.75 s of a stopped recording at 16 kHz");
        assert!(sizes[..sizes.len() - 1].iter().all(|size| *size == 2 * EVENT_SAMPLES), "100 ms events: {sizes:?}");

        // The file of this recording has the same samples and the stop padding.
        let mut file = recorded;
        file.extend(std::iter::repeat_n(0.0, 36_000));
        let (events, _) = all_events(&Input::Samples { samples: Arc::new(file), rate: 48_000 });
        assert_eq!(bytes, events.concat(), "the service receives the audio of the file");
    }

    #[tokio::test]
    async fn a_live_recording_that_fell_behind_or_lost_its_request_is_an_error() {
        // More than the tap holds: the writer stops the feed.
        let (_, _, sent) = pumped(16_000, vec![vec![0.1; 16_000], vec![0.1; 160_001]]).await;
        assert!(sent.unwrap_err().contains("fell behind"));

        // The request ended: nothing takes the events.
        let (tap, outlet) = crate::audio::recovery::audio_tap();
        let (events, receiver) = tokio::sync::mpsc::channel(LIVE_EVENT_QUEUE);
        drop(receiver);
        assert!(tap.send(vec![0.1; 16_000], 16_000));
        let error = pump_live_audio(outlet.at_rate(16_000), events).await.unwrap_err();
        assert!(error.contains("ended the request"), "{error}");
    }

    #[tokio::test]
    async fn a_live_request_that_was_given_up_sends_no_event_that_still_waits() {
        use futures_util::StreamExt;
        let (events, receiver) = tokio::sync::mpsc::channel(LIVE_EVENT_QUEUE);
        let abandoned = Arc::new(AtomicBool::new(false));
        let mut audio = std::pin::pin!(live_audio(receiver, Arc::clone(&abandoned)));
        for _ in 0..3 {
            events.send(vec![0_u8; 2 * EVENT_SAMPLES]).await.unwrap();
        }
        assert!(audio.next().await.is_some(), "an event goes out while the request is in progress");
        drop(SetOnDrop(abandoned));
        assert!(audio.next().await.is_none(), "two events waited; the audio ends without them");

        // Without that, the audio ends after the last event of the pump.
        let (events, receiver) = tokio::sync::mpsc::channel(LIVE_EVENT_QUEUE);
        let mut audio = std::pin::pin!(live_audio(receiver, Arc::default()));
        events.send(vec![0_u8; 4]).await.unwrap();
        drop(events);
        assert!(audio.next().await.is_some());
        assert!(audio.next().await.is_none());
    }

    #[tokio::test]
    async fn the_engine_starts_a_live_request_that_fails_without_an_aws_profile() {
        let mut engine = TranscribeEngine::new(settings(None, Some("us-west-2")));
        let (_tap, outlet) = crate::audio::recovery::audio_tap();
        let task = engine.live(LiveContext {
            engine: Arc::new(tokio::sync::Mutex::new(Box::new(TranscribeEngine::new(settings(None, None))))),
            audio: outlet.at_rate(48_000),
            language: "auto".into(),
            transcript_mode: Default::default(),
            on_update: Box::new(|_| {}),
        }).expect("the cloud engine transcribes live");
        // No request is made: the profile is checked first.
        assert!(task.await.unwrap_err().contains("Choose an AWS profile"));
    }

    #[test]
    fn the_request_ends_before_the_deadline_of_the_pipeline() {
        assert_eq!(time_limit(0.0), Duration::from_secs(30));
        // The longest recording: 20 minutes.
        assert_eq!(time_limit(1_200.0), Duration::from_secs(630));
        assert!(time_limit(1_200.0) < Duration::from_secs(60) + Duration::from_secs(600));
    }

    #[test]
    fn the_engine_needs_no_model_and_reports_a_missing_runtime() {
        let mut engine = TranscribeEngine::new(settings(Some("work"), Some("us-west-2")));
        assert_eq!(engine.init(), Ok(()));
        assert_eq!(engine.reload(), Ok(()));
        assert!(engine.is_ready() && engine.is_model_available());
        assert_eq!(engine.backend_name(), "AWS Transcribe");
        // Outside the application runtime nothing can be sent.
        assert!(engine.transcribe_file("/nonexistent.wav").unwrap_err().contains("runtime"));
    }
}
