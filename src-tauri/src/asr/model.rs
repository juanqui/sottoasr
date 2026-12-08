use crate::models::ModelStatus;

#[cfg(any(feature = "asr-fluidaudio", feature = "asr-parakeet"))]
use std::path::PathBuf;

#[cfg(feature = "asr-fluidaudio")]
use super::integrity;

#[cfg(feature = "asr-fluidaudio")]
const NO_DATA_DIRECTORY: &str = "Could not find your Application Support folder.";

/// Which models failed their last verification; shown in Settings.
#[cfg(feature = "asr-fluidaudio")]
struct Mismatches {
    speech: bool,
    vocabulary: bool,
}

#[cfg(feature = "asr-fluidaudio")]
static MISMATCHES: std::sync::Mutex<Mismatches> =
    std::sync::Mutex::new(Mismatches { speech: false, vocabulary: false });

/// A speech model the bridge can load.
#[cfg(feature = "asr-fluidaudio")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SpeechModel {
    /// The model this build downloads: Cohere Transcribe 2.0 Nano (CoreML q8).
    Current,
    /// The previous default (v0.12–v0.14): Parakeet Ultra. Never downloaded
    /// again; deleted only when the user asks.
    Previous,
    /// The earlier default (pre-v0.12): Parakeet TDT v3. Never downloaded
    /// again; deleted only when the user asks.
    Legacy,
}

#[cfg(feature = "asr-fluidaudio")]
impl SpeechModel {
    fn manifest(self) -> &'static integrity::Manifest {
        match self {
            Self::Current => integrity::speech(),
            Self::Previous => integrity::previous_speech(),
            Self::Legacy => integrity::legacy_speech(),
        }
    }

    /// The SDK's cache folder: `Repo.folderName`, which differs from the
    /// remote repository slug. The older `parakeet-tdt-0.6b-v3-coreml` folder
    /// is not a cache of this SDK and is never read.
    fn directory(self) -> Option<PathBuf> {
        dirs::data_dir().map(|dir| dir.join("FluidAudio/Models").join(&self.manifest().directory))
    }

    fn name(self) -> &'static str {
        match self {
            Self::Current => "Cohere Transcribe 2.0 Nano",
            Self::Previous => "Parakeet Ultra",
            Self::Legacy => "Parakeet TDT v3",
        }
    }

    fn supports_vocabulary(self) -> bool {
        !matches!(self, Self::Current)
    }
}

/// The model preparation chose. The engine reads it when it loads, and
/// Settings when it describes the model.
#[cfg(feature = "asr-fluidaudio")]
#[derive(Debug, PartialEq, Eq)]
struct Selection {
    model: SpeechModel,
    /// The previous model serves only until the current one is on disk.
    upgrade_pending: bool,
    /// Why the previous model serves although the current one is on disk.
    load_failure: Option<String>,
    /// Whether the current model's files differed from the manifest when the
    /// background upgrade verified them; applied when the engine switches.
    upgraded_mismatch: bool,
}

#[cfg(feature = "asr-fluidaudio")]
static SELECTION: std::sync::Mutex<Selection> = std::sync::Mutex::new(Selection {
    model: SpeechModel::Current,
    upgrade_pending: false,
    load_failure: None,
    upgraded_mismatch: false,
});

#[cfg(feature = "asr-fluidaudio")]
fn selection() -> std::sync::MutexGuard<'static, Selection> {
    SELECTION.lock().unwrap_or_else(|error| error.into_inner())
}

/// Every dictation with vocabulary terms reads the vocabulary folder (the SDK
/// loads `tokenizer.json` from disk for each rescoring). Code that moves,
/// deletes or downloads files there holds this exclusively; dictation only
/// tries it and skips the vocabulary boost meanwhile.
#[cfg(feature = "asr-fluidaudio")]
pub(crate) static VOCABULARY_FILES: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// What a confirmed re-download replaced.
#[cfg_attr(not(feature = "asr-fluidaudio"), allow(dead_code))]
pub struct Replacement {
    pub speech: bool,
    pub vocabulary: bool,
    /// The vocabulary model could not be replaced; the speech result stands.
    pub vocabulary_error: Option<String>,
}

/// Payload of `model-download-progress`.
#[cfg(any(feature = "asr-fluidaudio", feature = "asr-parakeet"))]
#[derive(Clone, serde::Serialize)]
pub struct DownloadProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
}

/// The folder and the name of the speech model the engine loads.
#[cfg(feature = "asr-fluidaudio")]
pub(crate) fn selected_speech_model() -> Option<(PathBuf, &'static str)> {
    let model = selection().model;
    Some((model.directory()?, model.name()))
}

/// Whether the currently selected local speech model supports Parakeet's
/// CTC 110M audio-assisted vocabulary model.
pub fn selected_model_supports_vocabulary() -> bool {
    #[cfg(feature = "asr-fluidaudio")]
    { selection().model.supports_vocabulary() }

    #[cfg(not(feature = "asr-fluidaudio"))]
    { false }
}

#[cfg(feature = "asr-fluidaudio")]
pub(crate) fn vocabulary_model_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|dir| dir.join("FluidAudio/Models").join(&integrity::vocabulary().directory))
}

/// The folder in which earlier app versions kept the previous speech model.
/// Nothing reads it.
#[cfg(feature = "asr-fluidaudio")]
const OLDER_PREVIOUS_DIRECTORY: &str = "parakeet-tdt-0.6b-v3-coreml";

/// All unused previous Parakeet model folders that can be removed once Cohere
/// Transcribe 2.0 Nano is active and verified: Parakeet Ultra, Parakeet TDT v3,
/// the legacy `-coreml` folder, and Parakeet's CTC vocabulary model.
#[cfg(feature = "asr-fluidaudio")]
fn previous_model_directories() -> Option<[PathBuf; 4]> {
    let models = dirs::data_dir()?.join("FluidAudio/Models");
    Some([
        models.join(&integrity::previous_speech().directory),
        models.join(&integrity::legacy_speech().directory),
        models.join(OLDER_PREVIOUS_DIRECTORY),
        models.join(&integrity::vocabulary().directory),
    ])
}

#[cfg(feature = "asr-fluidaudio")]
fn describe_previous_models(directories: &[PathBuf; 4]) -> Option<crate::models::PreviousModel> {
    let labels = [
        ("Parakeet Ultra", on_disk(&directories[0])),
        ("Parakeet TDT v3", on_disk(&directories[1])),
        ("Parakeet TDT v3", on_disk(&directories[2])),
        ("Parakeet vocabulary model", on_disk(&directories[3])),
    ];
    let mut total_bytes: u64 = 0;
    let mut present_names: Vec<&str> = Vec::new();
    for (label, found) in labels {
        if let Some((_, bytes)) = found {
            total_bytes += bytes;
            if !present_names.contains(&label) {
                present_names.push(label);
            }
        }
    }
    if present_names.is_empty() {
        return None;
    }
    let name = if present_names.len() == 1 {
        present_names[0].to_string()
    } else {
        present_names.join(" & ")
    };
    Some(crate::models::PreviousModel { name, size_bytes: total_bytes })
}

/// What is at `path`: whether it is a real folder, and the bytes of its
/// files. Symbolic links are not followed. `None` when nothing is there.
#[cfg(feature = "asr-fluidaudio")]
fn on_disk(path: &std::path::Path) -> Option<(bool, u64)> {
    let metadata = std::fs::symlink_metadata(path).ok()?;
    if !metadata.is_dir() {
        return Some((false, metadata.len()));
    }
    let mut bytes = 0;
    let mut folders = vec![path.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            match entry.metadata() {
                Ok(metadata) if metadata.is_dir() => folders.push(entry.path()),
                Ok(metadata) => bytes += metadata.len(),
                Err(_) => {}
            }
        }
    }
    Some((true, bytes))
}

/// Bytes in the folders that exist, or `None` when none does.
#[cfg(all(test, feature = "asr-fluidaudio"))]
fn bytes_in(directories: &[PathBuf]) -> Option<u64> {
    directories.iter().filter_map(|directory| on_disk(directory)).map(|(_, bytes)| bytes).reduce(|total, bytes| total + bytes)
}

/// What Settings offers to delete: any unused previous Parakeet models still
/// on disk although Cohere Transcribe 2.0 Nano is active and verified.
#[cfg(feature = "asr-fluidaudio")]
fn previous_model_leftover() -> Option<crate::models::PreviousModel> {
    if selection().model != SpeechModel::Current
        || MISMATCHES.lock().unwrap_or_else(|error| error.into_inner()).speech
    {
        return None;
    }
    describe_previous_models(&previous_model_directories()?)
}

/// User-confirmed deletion of the previous speech model folders. Returns
/// the bytes freed. The caller holds the preparation claim, so nothing
/// selects a previous model meanwhile.
pub fn delete_previous_speech_model() -> Result<u64, String> {
    #[cfg(feature = "asr-fluidaudio")]
    {
        let current = SpeechModel::Current.directory().ok_or(NO_DATA_DIRECTORY)?;
        let previous = previous_model_directories().ok_or(NO_DATA_DIRECTORY)?;
        // Copied out: status reads and the engine must not wait for this lock
        // while files are hashed and deleted.
        let selected = selection().model;
        let _vocab_guard = VOCABULARY_FILES.write().unwrap_or_else(|error| error.into_inner());
        let freed = delete_previous(selected, (integrity::speech(), &current), &previous,
            &fluidaudio_rs::sha256_file)?;
        set_vocabulary_mismatch(false);
        log::info!("Deleted previous speech models: {freed} bytes freed");
        Ok(freed)
    }

    #[cfg(not(feature = "asr-fluidaudio"))]
    { Err("Only the CoreML speech model has a previous model.".into()) }
}

/// Deletes `previous` unless that model is selected, or the current model's
/// files do not pass the check a start runs. After a clean check the next
/// start loads the current model and never needs the previous one.
#[cfg(feature = "asr-fluidaudio")]
fn delete_previous(
    selected: SpeechModel,
    current: (&integrity::Manifest, &std::path::Path),
    previous: &[PathBuf],
    hash: &integrity::Hasher<'_>,
) -> Result<u64, String> {
    let (current_name, previous_name) = (SpeechModel::Current.name(), SpeechModel::Previous.name());
    if selected != SpeechModel::Current {
        return Err(format!("{previous_name} is in use, so SottoASR cannot delete it."));
    }
    if loadable(current, hash) != Some(false) {
        return Err(format!("{current_name} did not pass its file check, so {previous_name} stays as the fallback. Re-download the speech model first."));
    }
    let mut freed = 0;
    for directory in previous {
        let Some((is_folder, bytes)) = on_disk(directory) else { continue };
        // A link is removed, never the folder it points to.
        let removed = if is_folder { std::fs::remove_dir_all(directory) } else { std::fs::remove_file(directory) };
        removed.map_err(|error| format!("Could not delete {}: {error}", directory.display()))?;
        freed += bytes;
    }
    Ok(freed)
}

/// Which speech model loads, and whether its files differ from the manifest.
#[cfg(feature = "asr-fluidaudio")]
#[derive(Debug, PartialEq, Eq)]
struct Choice {
    model: SpeechModel,
    upgrade_pending: bool,
    mismatch: bool,
}

/// Chooses the speech model to load. The current model wins when its files
/// can load. An installation that has only the previous model keeps it, so an
/// update never stops dictation or opens onboarding while the current model
/// downloads; that follows in the background. Only an installation with
/// neither downloads here.
#[cfg(feature = "asr-fluidaudio")]
fn choose(
    current: (&integrity::Manifest, &std::path::Path),
    fallbacks: &[(SpeechModel, &integrity::Manifest, &std::path::Path)],
    download: impl FnOnce() -> Result<(), String>,
    hash: &integrity::Hasher<'_>,
) -> Result<Choice, String> {
    if let Some(mismatch) = loadable(current, hash) {
        return Ok(Choice { model: SpeechModel::Current, upgrade_pending: false, mismatch });
    }
    for (model, manifest, directory) in fallbacks {
        if let Some(mismatch) = loadable((manifest, directory), hash) {
            return Ok(Choice { model: *model, upgrade_pending: true, mismatch });
        }
    }
    let report = current.0.prepare(current.1, download, hash)?;
    require_loadable(&report)?;
    Ok(Choice { model: SpeechModel::Current, upgrade_pending: false, mismatch: report.has_mismatch() })
}

/// Checks a model's files without downloading or deleting any. `Some` when
/// they can load, with whether a file that was already in use differs.
#[cfg(feature = "asr-fluidaudio")]
fn loadable(model: (&integrity::Manifest, &std::path::Path), hash: &integrity::Hasher<'_>) -> Option<bool> {
    match model.0.check(model.1, hash) {
        Ok(report) => (!report.blocks_loading()).then(|| report.has_mismatch()),
        Err(error) => {
            log::warn!("Could not check {}: {error}", model.1.display());
            None
        }
    }
}

#[cfg(feature = "asr-fluidaudio")]
fn require_loadable(report: &integrity::Report) -> Result<(), String> {
    if !report.blocks_loading() {
        return Ok(());
    }
    Err(if report.missing.is_empty() {
        "The downloaded speech model failed verification, so it was not loaded. Try again to download it again."
    } else {
        "The speech model download is incomplete. Check your internet connection and try again."
    }.into())
}

#[cfg(feature = "asr-fluidaudio")]
fn select(choice: Choice) {
    log::info!("Speech model: {}{}", choice.model.name(),
        if choice.upgrade_pending { "; the current model follows in the background" } else { "" });
    *selection() = Selection {
        model: choice.model,
        upgrade_pending: choice.upgrade_pending,
        load_failure: None,
        upgraded_mismatch: false,
    };
    set_speech_mismatch(choice.mismatch);
}

/// Chooses the speech model to load and verifies it against the manifest.
/// Downloads, at the pinned revision, only when no speech model is on disk.
/// Never takes the engine lock; loading follows.
pub fn prepare_speech_model() -> Result<(), String> {
    #[cfg(feature = "asr-fluidaudio")]
    {
        let current = SpeechModel::Current.directory().ok_or(NO_DATA_DIRECTORY)?;
        let previous = SpeechModel::Previous.directory().ok_or(NO_DATA_DIRECTORY)?;
        let legacy = SpeechModel::Legacy.directory().ok_or(NO_DATA_DIRECTORY)?;
        let fallbacks = [
            (SpeechModel::Previous, integrity::previous_speech(), previous.as_path()),
            (SpeechModel::Legacy, integrity::legacy_speech(), legacy.as_path()),
        ];
        select(choose(
            (integrity::speech(), &current),
            &fallbacks,
            || download_speech_model(&current),
            &fluidaudio_rs::sha256_file,
        )?);
        Ok(())
    }

    #[cfg(not(feature = "asr-fluidaudio"))]
    { Ok(()) }
}

/// Whether the previous speech model serves only because the current one is
/// not on disk yet.
pub fn upgrade_pending() -> bool {
    #[cfg(feature = "asr-fluidaudio")]
    { selection().upgrade_pending }

    #[cfg(not(feature = "asr-fluidaudio"))]
    { false }
}

/// Downloads and verifies the current speech model while the previous one
/// serves dictation. The selection stays as it is until
/// `use_current_speech_model`, so Settings names the model that is loaded.
pub fn prepare_current_speech_model() -> Result<(), String> {
    #[cfg(feature = "asr-fluidaudio")]
    {
        let directory = SpeechModel::Current.directory().ok_or(NO_DATA_DIRECTORY)?;
        let report = integrity::speech().prepare(&directory, || download_speech_model(&directory),
            &fluidaudio_rs::sha256_file)?;
        require_loadable(&report)?;
        selection().upgraded_mismatch = report.has_mismatch();
        Ok(())
    }

    #[cfg(not(feature = "asr-fluidaudio"))]
    { Ok(()) }
}

/// Makes the current speech model the one the engine loads next.
pub fn use_current_speech_model() {
    #[cfg(feature = "asr-fluidaudio")]
    {
        let mismatch = selection().upgraded_mismatch;
        select(Choice { model: SpeechModel::Current, upgrade_pending: false, mismatch });
    }
}

/// After the current speech model failed to load: selects the previous one
/// when its files can load, so a model that verifies but does not load never
/// stops dictation. Returns whether the engine should load again.
pub fn fall_back_to_previous_speech_model(error: &str) -> bool {
    #[cfg(feature = "asr-fluidaudio")]
    {
        let Some(previous) = SpeechModel::Previous.directory() else { return false };
        let Some(legacy) = SpeechModel::Legacy.directory() else { return false };
        let fallbacks = [
            (SpeechModel::Previous, integrity::previous_speech(), previous.as_path()),
            (SpeechModel::Legacy, integrity::legacy_speech(), legacy.as_path()),
        ];
        let mut selection = selection();
        let Some(mismatch) = fall_back(&mut selection, &fallbacks, &fluidaudio_rs::sha256_file, error) else {
            return false;
        };
        let fallback_name = selection.model.name();
        drop(selection);
        log::warn!("{} could not be loaded ({error}); using {fallback_name}",
            SpeechModel::Current.name());
        set_speech_mismatch(mismatch);
        true
    }

    #[cfg(not(feature = "asr-fluidaudio"))]
    {
        let _ = error;
        false
    }
}

/// `Some` when the selection moved to a fallback model, with whether that
/// model's files differ from the manifest.
#[cfg(feature = "asr-fluidaudio")]
fn fall_back(
    selection: &mut Selection,
    fallbacks: &[(SpeechModel, &integrity::Manifest, &std::path::Path)],
    hash: &integrity::Hasher<'_>,
    error: &str,
) -> Option<bool> {
    if selection.model != SpeechModel::Current {
        return None;
    }
    for (model, manifest, directory) in fallbacks {
        if let Some(mismatch) = loadable((manifest, directory), hash) {
            *selection = Selection {
                model: *model,
                upgrade_pending: false,
                load_failure: Some(error.to_owned()),
                upgraded_mismatch: false,
            };
            return Some(mismatch);
        }
    }
    None
}

/// What Settings says about the speech model beyond its name. `upgrading` is
/// true while the current model downloads behind a previous one.
pub fn speech_notice(upgrading: bool) -> Option<String> {
    #[cfg(feature = "asr-fluidaudio")]
    {
        let selection = selection();
        let (current, active) = (SpeechModel::Current.name(), selection.model.name());
        if let Some(error) = &selection.load_failure {
            return Some(format!("{current} could not be loaded, so SottoASR is using {active}. ({error})"));
        }
        if !selection.upgrade_pending {
            return None;
        }
        let megabytes = integrity::speech().total_bytes() / 1_000_000;
        Some(if upgrading {
            format!("{current} is downloading in the background ({megabytes} MB). SottoASR switches to it automatically.")
        } else {
            format!("{current} ({megabytes} MB) is not in use yet. SottoASR switches to it at its next start and uses {active} until then.")
        })
    }

    #[cfg(not(feature = "asr-fluidaudio"))]
    {
        let _ = upgrading;
        None
    }
}

/// User-confirmed re-download of the model files that fail the manifest: the
/// speech model, then the vocabulary model if the user prepared it. Never
/// takes the engine lock; the caller reloads what was replaced.
pub fn replace_failing_models() -> Result<Replacement, String> {
    #[cfg(feature = "asr-fluidaudio")]
    {
        let speech_directory = SpeechModel::Current.directory().ok_or(NO_DATA_DIRECTORY)?;
        let speech = integrity::speech().replace_failing(&speech_directory, "speech model",
            || download_speech_model(&speech_directory), &fluidaudio_rs::sha256_file)?;
        if speech {
            // The caller reloads the engine, which now loads the verified current model.
            select(Choice { model: SpeechModel::Current, upgrade_pending: false, mismatch: false });
        } else if selection().model == SpeechModel::Current {
            set_speech_mismatch(false);
        }

        let vocabulary_directory = vocabulary_model_dir().ok_or(NO_DATA_DIRECTORY)?;
        let manifest = integrity::vocabulary();
        let (vocabulary, vocabulary_error) = if manifest.is_present(&vocabulary_directory) {
            // Waits for a dictation that is reading the folder, then keeps
            // later dictations off it until the files are back or replaced.
            let _files = VOCABULARY_FILES.write().unwrap_or_else(|error| error.into_inner());
            let replaced = manifest.replace_failing(&vocabulary_directory, "vocabulary model", || {
                fluidaudio_rs::download_vocabulary_model(&vocabulary_directory, true).map_err(|error| {
                    format!("Could not download the vocabulary model ({error}). Check your internet connection and try again.")
                })
            }, &fluidaudio_rs::sha256_file);
            match replaced {
                Ok(replaced) => {
                    set_vocabulary_mismatch(false);
                    (replaced, None)
                }
                Err(error) => (false, Some(error)),
            }
        } else {
            (false, None)
        };
        Ok(Replacement { speech, vocabulary, vocabulary_error })
    }

    #[cfg(not(feature = "asr-fluidaudio"))]
    { Err("Re-download is available only for the CoreML speech model.".into()) }
}

/// Manifest bytes of the current speech model present in its cache, for
/// download progress.
#[cfg(feature = "asr-fluidaudio")]
pub fn speech_download_progress() -> Option<DownloadProgress> {
    let manifest = integrity::speech();
    let directory = SpeechModel::Current.directory()?;
    Some(DownloadProgress {
        downloaded_bytes: manifest.downloaded_bytes(&directory),
        total_bytes: manifest.total_bytes(),
    })
}

#[cfg(feature = "asr-fluidaudio")]
fn download_speech_model(directory: &std::path::Path) -> Result<(), String> {
    fluidaudio_rs::download_speech_model(directory).map_err(|error| {
        format!("Could not download the speech model ({error}). Check your internet connection and try again.")
    })
}

#[cfg(feature = "asr-fluidaudio")]
fn set_speech_mismatch(mismatch: bool) {
    MISMATCHES.lock().unwrap_or_else(|error| error.into_inner()).speech = mismatch;
}

#[cfg(feature = "asr-fluidaudio")]
pub(crate) fn set_vocabulary_mismatch(mismatch: bool) {
    MISMATCHES.lock().unwrap_or_else(|error| error.into_inner()).vocabulary = mismatch;
}

/// One message for both models, so Settings shows a single re-download offer.
#[cfg(feature = "asr-fluidaudio")]
fn integrity_warning() -> Option<String> {
    let mismatches = MISMATCHES.lock().unwrap_or_else(|error| error.into_inner());
    let models = match (mismatches.speech, mismatches.vocabulary) {
        (true, true) => "speech and vocabulary model",
        (true, false) => "speech model",
        (false, true) => "vocabulary model",
        (false, false) => return None,
    };
    Some(format!("Some {models} files differ from the verified release. Re-download the model files to replace them."))
}

#[cfg(feature = "asr-fluidaudio")]
fn cohere_artifacts_available(directory: &std::path::Path) -> bool {
    ["cohere_encoder.mlmodelc", "cohere_decoder_cache_external_v3.mlmodelc"]
        .iter()
        .all(|name| directory.join(name).is_dir())
        && directory.join("vocab.json").metadata()
            .is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0)
}

#[cfg(feature = "asr-fluidaudio")]
fn parakeet_artifacts_available(directory: &std::path::Path) -> bool {
    // Match AsrModels.modelsExist for both Parakeet models: they share these names.
    // Actual CoreML loading remains the authority for model validity.
    ["Preprocessor.mlmodelc", "Encoder.mlmodelc", "Decoder.mlmodelc", "JointDecisionv3.mlmodelc"]
        .iter()
        .all(|name| directory.join(name).is_dir())
        && directory.join("parakeet_vocab.json").metadata()
            .is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0)
}

/// Get the current ASR backend name at compile time.
pub fn backend_name() -> &'static str {
    #[cfg(feature = "asr-fluidaudio")]
    { "FluidAudio (CoreML/ANE)" }

    #[cfg(all(feature = "asr-parakeet", not(feature = "asr-fluidaudio")))]
    { "parakeet-rs (ONNX/CPU)" }

    #[cfg(not(any(feature = "asr-fluidaudio", feature = "asr-parakeet")))]
    { "none" }
}

/// The speech model Settings describes and whether its files are on disk:
/// the selected one, or before a preparation chose, whichever is present.
#[cfg(feature = "asr-fluidaudio")]
fn shown_speech_model(selected: SpeechModel, available: impl Fn(SpeechModel) -> bool) -> (SpeechModel, bool) {
    [selected, SpeechModel::Current, SpeechModel::Previous, SpeechModel::Legacy].into_iter()
        .find(|model| available(*model))
        .map_or((selected, false), |model| (model, true))
}

#[cfg(feature = "asr-fluidaudio")]
fn speech_model_on_disk(model: SpeechModel) -> bool {
    model.directory().is_some_and(|directory| match model {
        SpeechModel::Current => cohere_artifacts_available(&directory),
        SpeechModel::Previous | SpeechModel::Legacy => parakeet_artifacts_available(&directory),
    })
}

/// Check if models are available for the current backend. For FluidAudio
/// the previous speech model counts: an update must not open onboarding.
pub fn is_model_available() -> bool {
    #[cfg(feature = "asr-fluidaudio")]
    {
        shown_speech_model(selection().model, speech_model_on_disk).1
    }

    #[cfg(all(feature = "asr-parakeet", not(feature = "asr-fluidaudio")))]
    {
        is_parakeet_model_downloaded()
    }

    #[cfg(not(any(feature = "asr-fluidaudio", feature = "asr-parakeet")))]
    { false }
}

/// Get model status for the current backend.
pub fn get_model_status() -> ModelStatus {
    #[cfg(feature = "asr-fluidaudio")]
    {
        let selected = selection().model;
        let (model, available) = shown_speech_model(selected, speech_model_on_disk);
        ModelStatus {
            downloaded: available,
            loaded: false,
            initializing: false,
            error: None,
            path: model.directory().filter(|_| available).map(|dir| dir.to_string_lossy().into_owned()),
            name: format!("{} (CoreML)", model.name()),
            size_bytes: None, // FluidAudio manages this
            integrity_warning: integrity_warning(),
            notice: None,
            previous_model: previous_model_leftover(),
            engine: crate::models::SpeechEngine::Local,
        }
    }

    #[cfg(all(feature = "asr-parakeet", not(feature = "asr-fluidaudio")))]
    {
        get_parakeet_model_status()
    }

    #[cfg(not(any(feature = "asr-fluidaudio", feature = "asr-parakeet")))]
    {
        ModelStatus {
            downloaded: false,
            loaded: false,
            initializing: false,
            error: None,
            path: None,
            name: "none".to_string(),
            size_bytes: None,
            integrity_warning: None,
            notice: None,
            previous_model: None,
            engine: crate::models::SpeechEngine::Local,
        }
    }
}

#[cfg(all(test, feature = "asr-fluidaudio"))]
mod tests {
    use super::*;

    fn populate_parakeet(directory: &std::path::Path) {
        for name in ["Preprocessor.mlmodelc", "Encoder.mlmodelc", "Decoder.mlmodelc", "JointDecisionv3.mlmodelc"] {
            std::fs::create_dir_all(directory.join(name)).unwrap();
        }
        std::fs::write(directory.join("parakeet_vocab.json"), b"{\"0\":\"test\"}").unwrap();
    }

    fn populate_cohere(directory: &std::path::Path) {
        for name in ["cohere_encoder.mlmodelc", "cohere_decoder_cache_external_v3.mlmodelc"] {
            std::fs::create_dir_all(directory.join(name)).unwrap();
        }
        std::fs::write(directory.join("vocab.json"), b"{\"0\":\"<unk>\"}").unwrap();
    }

    #[test]
    fn readiness_uses_the_sdk_folders_and_preserves_legacy_artifacts() {
        let temporary = tempfile::tempdir().unwrap();
        let legacy = temporary.path().join("parakeet-tdt-0.6b-v3-coreml");
        let previous = temporary.path().join("parakeet-ultra");
        let current = temporary.path().join("cohere-transcribe-2.0-nano/q8");
        populate_parakeet(&legacy);
        assert!(!cohere_artifacts_available(&current));
        assert!(!parakeet_artifacts_available(&previous));
        populate_parakeet(&previous);
        populate_cohere(&current);
        assert!(cohere_artifacts_available(&current));
        assert!(parakeet_artifacts_available(&previous));
        assert!(parakeet_artifacts_available(&legacy));
        assert!(SpeechModel::Current.directory().unwrap().ends_with("cohere-transcribe-2.0-nano/q8"));
        assert_eq!(SpeechModel::Previous.directory().unwrap().file_name().unwrap(), "parakeet-ultra");
        assert_eq!(SpeechModel::Legacy.directory().unwrap().file_name().unwrap(), "parakeet-tdt-0.6b-v3");
    }

    const GOOD: &str = "good";
    const FILE: &str = "Encoder.mlmodelc/weights/weight.bin";

    /// A one-file manifest whose "hash" is the file's text.
    fn manifest(name: &str) -> integrity::Manifest {
        integrity::Manifest {
            repository: format!("test/{name}"),
            revision: "0".repeat(40),
            directory: name.into(),
            files: vec![integrity::ModelFile { path: FILE.into(), size: GOOD.len() as u64, sha256: GOOD.into() }],
        }
    }

    fn text(path: &std::path::Path) -> Result<String, String> {
        std::fs::read_to_string(path).map_err(|error| error.to_string())
    }

    fn put(directory: &std::path::Path, contents: &str) {
        let path = directory.join(FILE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    fn never() -> Result<(), String> {
        panic!("nothing may download while a speech model is on disk")
    }

    #[test]
    fn an_update_keeps_the_previous_or_legacy_model_and_downloads_nothing() {
        let root = tempfile::tempdir().unwrap();
        let (current, previous, legacy) = (
            root.path().join("current"),
            root.path().join("previous"),
            root.path().join("legacy"),
        );
        let (m_cur, m_prev, m_leg) = (manifest("current"), manifest("previous"), manifest("legacy"));
        let fallbacks = [
            (SpeechModel::Previous, &m_prev, previous.as_path()),
            (SpeechModel::Legacy, &m_leg, legacy.as_path()),
        ];

        // Legacy-only user keeps serving Legacy while Current upgrades in background
        put(&legacy, GOOD);
        let choice = choose((&m_cur, &current), &fallbacks, never, &text).unwrap();
        assert_eq!(choice, Choice { model: SpeechModel::Legacy, upgrade_pending: true, mismatch: false });
        assert!(!current.exists(), "choosing must not create the current model's folder");

        // Previous (Parakeet Ultra) wins over Legacy
        put(&previous, GOOD);
        let choice = choose((&m_cur, &current), &fallbacks, never, &text).unwrap();
        assert_eq!(choice, Choice { model: SpeechModel::Previous, upgrade_pending: true, mismatch: false });

        // Once the current model (Cohere 2.0 Nano) is on disk it wins, and nothing is pending.
        put(&current, GOOD);
        let choice = choose((&m_cur, &current), &fallbacks, never, &text).unwrap();
        assert_eq!(choice, Choice { model: SpeechModel::Current, upgrade_pending: false, mismatch: false });
    }

    #[test]
    fn a_new_installation_downloads_the_current_model() {
        let root = tempfile::tempdir().unwrap();
        let (current, previous) = (root.path().join("current"), root.path().join("previous"));
        let (m_cur, m_prev) = (manifest("current"), manifest("previous"));
        let fallbacks = [(SpeechModel::Previous, &m_prev, previous.as_path())];
        let choice = choose((&m_cur, &current), &fallbacks,
            || { put(&current, GOOD); Ok(()) }, &text).unwrap();
        assert_eq!(choice, Choice { model: SpeechModel::Current, upgrade_pending: false, mismatch: false });

        let offline = root.path().join("offline");
        let error = choose((&m_cur, &offline), &fallbacks,
            || Err("No connection.".into()), &text).unwrap_err();
        assert_eq!(error, "No connection.");
    }

    #[test]
    fn a_rejected_download_of_the_current_model_leaves_the_previous_one_serving() {
        let root = tempfile::tempdir().unwrap();
        let (current, previous) = (root.path().join("current"), root.path().join("previous"));
        let (m_cur, m_prev) = (manifest("current"), manifest("previous"));
        let fallbacks = [(SpeechModel::Previous, &m_prev, previous.as_path())];
        put(&previous, GOOD);
        // A download that wrote a wrong file: fresh, so it must never load.
        let report = m_cur.prepare(&current, || { put(&current, "evil"); Ok(()) }, &text).unwrap();
        assert!(report.blocks_loading());
        let choice = choose((&m_cur, &current), &fallbacks, never, &text).unwrap();
        assert_eq!(choice, Choice { model: SpeechModel::Previous, upgrade_pending: true, mismatch: false });
    }

    #[test]
    fn a_failed_load_falls_back_only_from_the_current_model_to_a_loadable_previous_one() {
        let root = tempfile::tempdir().unwrap();
        let previous = root.path().join("previous");
        let legacy = root.path().join("legacy");
        let (m_prev, m_leg) = (manifest("previous"), manifest("legacy"));
        let fallbacks = [
            (SpeechModel::Previous, &m_prev, previous.as_path()),
            (SpeechModel::Legacy, &m_leg, legacy.as_path()),
        ];
        let selected = |model| Selection { model, upgrade_pending: false, load_failure: None, upgraded_mismatch: false };

        let mut selection = selected(SpeechModel::Current);
        assert_eq!(fall_back(&mut selection, &fallbacks, &text, "CoreML error"), None);
        assert_eq!(selection, selected(SpeechModel::Current), "no fallback model on disk");

        put(&legacy, GOOD);
        assert_eq!(fall_back(&mut selection, &fallbacks, &text, "CoreML error"), Some(false));
        assert_eq!(selection.model, SpeechModel::Legacy);
        assert!(!selection.upgrade_pending);
        assert_eq!(selection.load_failure.as_deref(), Some("CoreML error"));

        assert_eq!(fall_back(&mut selection, &fallbacks, &text, "again"), None,
            "fallback models have no further fallback");

        // When Previous is also present, it takes precedence over Legacy
        let mut selection = selected(SpeechModel::Current);
        put(&previous, GOOD);
        assert_eq!(fall_back(&mut selection, &fallbacks, &text, "CoreML error"), Some(false));
        assert_eq!(selection.model, SpeechModel::Previous);
    }

    #[test]
    fn an_installation_with_only_the_previous_model_counts_as_downloaded() {
        let only_previous = |model| model == SpeechModel::Previous;
        let only_legacy = |model| model == SpeechModel::Legacy;
        assert_eq!(shown_speech_model(SpeechModel::Current, only_previous), (SpeechModel::Previous, true));
        assert_eq!(shown_speech_model(SpeechModel::Current, only_legacy), (SpeechModel::Legacy, true));
        assert_eq!(shown_speech_model(SpeechModel::Current, |_| true), (SpeechModel::Current, true));
        assert_eq!(shown_speech_model(SpeechModel::Previous, |_| true), (SpeechModel::Previous, true));
        assert_eq!(shown_speech_model(SpeechModel::Current, |_| false), (SpeechModel::Current, false));
    }

    #[test]
    fn partial_cache_is_not_reported_as_downloaded() {
        let temporary = tempfile::tempdir().unwrap();
        assert!(!parakeet_artifacts_available(temporary.path()));
        populate_parakeet(temporary.path());
        std::fs::write(temporary.path().join("parakeet_vocab.json"), b"").unwrap();
        assert!(!parakeet_artifacts_available(temporary.path()));
        std::fs::write(temporary.path().join("parakeet_vocab.json"), b"{}").unwrap();
        std::fs::remove_dir(temporary.path().join("JointDecisionv3.mlmodelc")).unwrap();
        assert!(!parakeet_artifacts_available(temporary.path()));

        let cohere = tempfile::tempdir().unwrap();
        assert!(!cohere_artifacts_available(cohere.path()));
        populate_cohere(cohere.path());
        assert!(cohere_artifacts_available(cohere.path()));
        std::fs::write(cohere.path().join("vocab.json"), b"").unwrap();
        assert!(!cohere_artifacts_available(cohere.path()));
    }

    #[test]
    fn only_the_previous_models_folders_are_named_for_deletion() {
        let previous = previous_model_directories().unwrap();
        let names: Vec<_> = previous.iter().map(|directory| directory.file_name().unwrap().to_str().unwrap()).collect();
        assert_eq!(names, ["parakeet-ultra", "parakeet-tdt-0.6b-v3", "parakeet-tdt-0.6b-v3-coreml", "parakeet-ctc-110m-coreml"]);
        let current = SpeechModel::Current.directory().unwrap();
        let models_root = current.parent().unwrap().parent().unwrap();
        for directory in &previous {
            assert_ne!(*directory, current);
            assert_eq!(directory.parent(), Some(models_root));
        }
    }

    #[test]
    fn deleting_the_previous_model_frees_its_folders_and_nothing_else() {
        let root = tempfile::tempdir().unwrap();
        let (current, vocabulary) = (root.path().join("current"), root.path().join("vocabulary"));
        let (shared, elsewhere) = (root.path().join("shared"), root.path().join("elsewhere"));
        let previous = [root.path().join("previous"), root.path().join("older")];
        put(&current, GOOD);
        put(&vocabulary, GOOD);
        put(&shared, GOOD);
        put(&elsewhere, GOOD);
        put(&previous[0], "12345");
        std::fs::write(previous[0].join("config.json"), "1234567").unwrap();
        // Links are removed, never followed: one inside a folder, one in place of a folder.
        std::os::unix::fs::symlink(&shared, previous[0].join("link")).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &previous[1]).unwrap();
        let links = [previous[0].join("link"), previous[1].clone()].iter()
            .map(|link| std::fs::symlink_metadata(link).unwrap().len()).sum::<u64>();

        assert_eq!(bytes_in(&previous), Some(12 + links));
        let delete = || delete_previous(SpeechModel::Current, (&manifest("current"), &current), &previous, &text);
        assert_eq!(delete(), Ok(12 + links));
        assert!(previous.iter().all(|directory| std::fs::symlink_metadata(directory).is_err()));
        for kept in [&current, &vocabulary, &shared, &elsewhere] {
            assert_eq!(text(&kept.join(FILE)).unwrap(), GOOD, "{}", kept.display());
        }
        assert_eq!(bytes_in(&previous), None, "nothing is left to offer");
        assert_eq!(delete(), Ok(0));
    }

    #[test]
    fn the_previous_model_stays_while_it_serves_or_the_current_one_is_doubtful() {
        let root = tempfile::tempdir().unwrap();
        let current = root.path().join("current");
        let previous = [root.path().join("previous")];
        put(&previous[0], GOOD);
        let delete = |selected| delete_previous(selected, (&manifest("current"), &current), &previous, &text);

        // No file of the current model is on disk.
        assert!(delete(SpeechModel::Current).unwrap_err().contains("file check"));
        // A file that was in use differs from the manifest: it loads, with a warning.
        put(&current, "evil");
        assert_eq!(loadable((&manifest("current"), &current), &text), Some(true));
        assert!(delete(SpeechModel::Current).unwrap_err().contains("file check"));
        // The previous model serves: before the switch, or after a fallback.
        let verified = root.path().join("verified");
        put(&verified, GOOD);
        let error = delete_previous(SpeechModel::Previous, (&manifest("current"), &verified), &previous, &text).unwrap_err();
        assert!(error.contains("is in use"), "{error}");

        assert_eq!(text(&previous[0].join(FILE)).unwrap(), GOOD, "nothing was deleted");
    }
}

// ─── parakeet-rs model management (only compiled with asr-parakeet) ───

#[cfg(feature = "asr-parakeet")]
const PARAKEET_MODEL_NAME: &str = "parakeet-tdt-0.6b-v3";

/// Pinned commit of `istupakov/parakeet-tdt-0.6b-v3-onnx` (resolved 2026-11-19).
/// Downloads read this commit, never the mutable `main` branch.
#[cfg(feature = "asr-parakeet")]
const HF_BASE_URL: &str =
    "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/8f23f0c03c8761650bdb5b40aaf3e40d2c15f1ce";

/// The files parakeet-rs loads, with their size and SHA-256 at the pinned
/// commit: the Git LFS object IDs for the models, and the hash of `vocab.txt`
/// whose Git blob ID matches the commit's tree.
#[cfg(feature = "asr-parakeet")]
const PARAKEET_MODEL_FILES: &[(&str, u64, &str)] = &[
    ("encoder-model.int8.onnx", 652_183_999, "6139d2fa7e1b086097b277c7149725edbab89cc7c7ae64b23c741be4055aff09"),
    ("decoder_joint-model.int8.onnx", 18_202_004, "eea7483ee3d1a30375daedc8ed83e3960c91b098812127a0d99d1c8977667a70"),
    ("vocab.txt", 93_939, "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d"),
];

#[cfg(feature = "asr-parakeet")]
pub fn get_model_dir() -> Result<PathBuf, String> {
    let data_dir = dirs::data_dir()
        .ok_or("Could not determine data directory")?;
    Ok(data_dir.join("com.sottoasr.app").join("models").join(PARAKEET_MODEL_NAME))
}

#[cfg(feature = "asr-parakeet")]
fn is_parakeet_model_downloaded() -> bool {
    let model_dir = match get_model_dir() {
        Ok(dir) => dir,
        Err(_) => return false,
    };
    PARAKEET_MODEL_FILES.iter().all(|(filename, _, _)| {
        let path = model_dir.join(filename);
        path.exists() && path.metadata().map(|m| m.len() > 0).unwrap_or(false)
    })
}

#[cfg(feature = "asr-parakeet")]
fn get_parakeet_model_status() -> ModelStatus {
    let model_dir = get_model_dir().unwrap_or_default();
    let downloaded = is_parakeet_model_downloaded();
    ModelStatus {
        downloaded,
        loaded: false,
        initializing: false,
        error: None,
        path: if downloaded { Some(model_dir.to_string_lossy().to_string()) } else { None },
        name: format!("{} (ONNX INT8)", PARAKEET_MODEL_NAME),
        size_bytes: if downloaded {
            Some(PARAKEET_MODEL_FILES.iter().map(|(f, _, _)| {
                model_dir.join(f).metadata().map(|m| m.len()).unwrap_or(0)
            }).sum())
        } else {
            None
        },
        integrity_warning: None,
        notice: None,
        previous_model: None,
        engine: crate::models::SpeechEngine::Local,
    }
}

#[cfg(feature = "asr-parakeet")]
pub async fn download_parakeet_model(app: tauri::AppHandle) -> Result<(), String> {
    use futures_util::StreamExt;
    use tauri::Emitter;

    let model_dir = get_model_dir()?;
    std::fs::create_dir_all(&model_dir)
        .map_err(|e| format!("Failed to create model directory: {}", e))?;

    let total_bytes: u64 = PARAKEET_MODEL_FILES.iter().map(|(_, size, _)| size).sum();
    let mut cumulative: u64 = 0;

    app.emit("model-download-started", serde_json::json!({
        "total_bytes": total_bytes,
        "file_count": PARAKEET_MODEL_FILES.len(),
    })).map_err(|e| e.to_string())?;

    let client = reqwest::Client::builder()
        .user_agent("SottoASR/0.1.0")
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .map_err(|e| format!("HTTP client error: {}", e))?;

    for &(filename, expected_size, sha256) in PARAKEET_MODEL_FILES {
        let file_path = model_dir.join(filename);

        // Skip if already downloaded
        if file_path.exists() && file_path.metadata().map(|m| m.len() == expected_size).unwrap_or(false) {
            log::info!("Skipping {} — already downloaded", filename);
            cumulative += expected_size;
            continue;
        }

        let url = format!("{}/{}", HF_BASE_URL, filename);
        log::info!("Downloading {} from {}", filename, url);

        let response = client.get(&url).send().await
            .map_err(|e| format!("Download failed for {}: {}", filename, e))?;

        if !response.status().is_success() {
            return Err(format!("HTTP {} for {}", response.status(), filename));
        }

        let temp_path = file_path.with_extension("download");
        let mut file = tokio::fs::File::create(&temp_path).await
            .map_err(|e| format!("Failed to create {}: {}", filename, e))?;

        let mut stream = response.bytes_stream();
        let mut file_dl: u64 = 0;
        let mut last_emit = std::time::Instant::now();

        use tokio::io::AsyncWriteExt;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| format!("Stream error: {}", e))?;
            file.write_all(&chunk).await.map_err(|e| format!("Write error: {}", e))?;
            file_dl += chunk.len() as u64;

            if last_emit.elapsed() >= std::time::Duration::from_millis(500) {
                app.emit("model-download-progress", DownloadProgress {
                    downloaded_bytes: cumulative + file_dl,
                    total_bytes,
                }).map_err(|e| e.to_string())?;
                last_emit = std::time::Instant::now();
            }
        }

        file.flush().await.map_err(|e| e.to_string())?;
        drop(file);

        tokio::task::spawn_blocking(move || accept_download(&temp_path, &file_path, filename, expected_size, sha256))
            .await
            .map_err(|e| format!("Could not check {}: {}", filename, e))??;
        cumulative += file_dl;
        log::info!("Downloaded {} ({} bytes)", filename, file_dl);
    }

    app.emit("model-download-complete", ()).map_err(|e| e.to_string())?;
    log::info!("All parakeet-rs model files downloaded to {:?}", model_dir);
    Ok(())
}

/// Accepts a finished download only if it is the pinned file. A short or
/// altered file is removed and reported, so the next attempt starts over.
#[cfg(feature = "asr-parakeet")]
fn accept_download(
    staging: &std::path::Path,
    destination: &std::path::Path,
    name: &str,
    size: u64,
    sha256: &str,
) -> Result<(), String> {
    let checked = std::fs::metadata(staging).map_err(|e| e.to_string()).and_then(|metadata| {
        // The size check reports a truncated download without hashing it.
        if metadata.len() != size {
            return Err(format!("The download of {name} is incomplete ({} of {size} bytes).", metadata.len()));
        }
        if sha256_file(staging)? != sha256 {
            return Err(format!("The download of {name} does not match the pinned model release."));
        }
        Ok(())
    });
    if let Err(error) = checked {
        let _ = std::fs::remove_file(staging);
        return Err(format!("{error} The partial file was removed; try the download again."));
    }
    std::fs::rename(staging, destination).map_err(|e| format!("Could not save {name}: {e}"))
}

#[cfg(feature = "asr-parakeet")]
fn sha256_file(path: &std::path::Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let unreadable = |error: std::io::Error| format!("Could not check {}: {error}", path.display());
    let mut file = std::fs::File::open(path).map_err(unreadable)?;
    let mut hasher = Sha256::new();
    // Streams the file through the hasher in fixed-size chunks.
    std::io::copy(&mut file, &mut hasher).map_err(unreadable)?;
    Ok(hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(all(test, feature = "asr-parakeet"))]
mod parakeet_tests {
    use super::*;

    // SHA-256 of b"pinned model bytes".
    const PINNED_SHA256: &str = "7826512858078d3d070641414fc406bd3d4f82b60d83968427eb3e5dd7d1377e";

    #[test]
    fn download_with_the_wrong_hash_is_rejected_and_removed() {
        let directory = tempfile::tempdir().unwrap();
        let staging = directory.path().join("vocab.download");
        let destination = directory.path().join("vocab.txt");

        // Same length as the pinned bytes, so only the digest rejects it.
        std::fs::write(&staging, b"pinned model BYTES").unwrap();
        let error = accept_download(&staging, &destination, "vocab.txt", 18, PINNED_SHA256).unwrap_err();
        assert!(error.contains("does not match"), "{error}");
        assert!(!staging.exists() && !destination.exists());

        std::fs::write(&staging, b"pinned").unwrap();
        let error = accept_download(&staging, &destination, "vocab.txt", 18, PINNED_SHA256).unwrap_err();
        assert!(error.contains("incomplete"), "{error}");
        assert!(!staging.exists() && !destination.exists());

        std::fs::write(&staging, b"pinned model bytes").unwrap();
        accept_download(&staging, &destination, "vocab.txt", 18, PINNED_SHA256).unwrap();
        assert!(!staging.exists());
        assert_eq!(std::fs::read(&destination).unwrap(), b"pinned model bytes");
    }

    #[test]
    fn downloads_read_the_pinned_commit() {
        assert!(HF_BASE_URL.ends_with("/resolve/8f23f0c03c8761650bdb5b40aaf3e40d2c15f1ce"));
        assert!(PARAKEET_MODEL_FILES.iter().all(|(_, size, sha256)| *size > 0 && sha256.len() == 64));
    }
}
