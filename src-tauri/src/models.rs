use serde::{Deserialize, Serialize};
use chrono::{DateTime, Utc};

fn default_true() -> bool {
    true
}

fn default_open_settings_shortcut() -> String {
    "CommandOrControl+Shift+Comma".into()
}

fn default_llm_cleanup_status() -> LlmCleanupStatus {
    LlmCleanupStatus::Idle
}

fn default_aws_language() -> String {
    "en-US".into()
}

/// Where speech is recognized.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SpeechEngine {
    /// Parakeet Ultra on this Mac.
    #[default]
    Local,
    /// Amazon Transcribe: the audio of each dictation goes to AWS.
    AwsTranscribe,
}

/// Options of the Amazon Transcribe engine. They stay saved while the local
/// engine is selected.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AwsTranscribeSettings {
    /// A profile of `~/.aws/config` or `~/.aws/credentials`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// `None` uses the region of the profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default = "default_aws_language")]
    pub language: String,
    /// The name of a custom vocabulary in the AWS account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vocabulary_name: Option<String>,
}

impl Default for AwsTranscribeSettings {
    fn default() -> Self {
        Self { profile: None, region: None, language: default_aws_language(), vocabulary_name: None }
    }
}

impl AwsTranscribeSettings {
    /// Trims each value. An empty optional value becomes `None`.
    pub fn normalize(&mut self) {
        for value in [&mut self.profile, &mut self.region, &mut self.vocabulary_name] {
            *value = value.take().map(|text| text.trim().to_owned()).filter(|text| !text.is_empty());
        }
        self.language = self.language.trim().to_owned();
    }
}

/// Where AI cleanup runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CleanupEngine {
    /// MiniCPM5 2B in the sidecar on this Mac.
    #[default]
    Local,
    /// Amazon Bedrock: the dictation text that can change goes to AWS.
    AwsBedrock,
}

/// The models that the Amazon Bedrock cleanup engine offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BedrockModel {
    #[default]
    #[serde(rename = "haiku-5.5")]
    Haiku55,
    #[serde(rename = "sonnet-5.5")]
    Sonnet55,
    #[serde(rename = "opus-5.5")]
    Opus55,
    #[serde(rename = "gpt-6.2-sol")]
    Gpt62Sol,
}

/// Options of the Amazon Bedrock cleanup engine. They stay saved while the
/// local engine is selected.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct AwsBedrockSettings {
    /// A profile of `~/.aws/config` or `~/.aws/credentials`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// `None` uses the region of the profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default)]
    pub model: BedrockModel,
}

impl AwsBedrockSettings {
    /// Trims each value. An empty value becomes `None`.
    pub fn normalize(&mut self) {
        for value in [&mut self.profile, &mut self.region] {
            *value = value.take().map(|text| text.trim().to_owned()).filter(|text| !text.is_empty());
        }
    }
}

/// How the cleanup model proposes its edits to the frozen validator.
///
/// `Retype` (default, production behavior): the model outputs the cleaned
/// transcript and the validator diff-checks it against the source bytes.
/// `Replace` (experimental): the model outputs only `OLD|||NEW` edit lines
/// which are applied verbatim to the source; the same validator then guards
/// the reconstructed text. Measured ~4x faster on short windows, lower
/// cleanup quality; fail-closed identically (bad/missing edits ⇒ raw).
fn default_auto() -> String {
    "auto".into()
}

/// Native transcript mode for Cohere Transcribe 2.0 Nano.
/// `Verbatim` keeps speech as spoken; `Clean` strips fillers and stutters inside
/// the speech recognition decoder with zero extra RAM or latency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AsrTranscriptMode {
    #[default]
    Verbatim,
    Clean,
}

impl AsrTranscriptMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Verbatim => "verbatim",
            Self::Clean => "clean",
        }
    }
}

pub const SUPPORTED_LOCAL_LANGUAGES: &[&str] = &[
    "auto", "en", "fr", "de", "es", "it", "pt", "nl", "pl", "el", "ar", "ja", "zh", "vi", "ko",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CleanupMode {
    #[default]
    Retype,
    Replace,
}

/// Outcome of the LLM cleanup step for a single transcription.
///
/// Serialized as an adjacently tagged enum so the frontend can discriminate on
/// `kind` and read the corresponding `detail` payload. See
/// `docs/specs/2026-04-11-llm-cleanup-reliability.md` §4.4.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum LlmCleanupStatus {
    /// Accepted source deletions were applied to the delivered transcript.
    Applied { elapsed_ms: u64 },
    /// Experimental guarded proposal, never used by automatic paste or Copy.
    Suggested { elapsed_ms: u64 },
    /// No edit was selected. Legacy entries also used this for detector skips.
    NoChanges,
    /// No edits passed the candidate/input-limit guards; inference did not run.
    SkippedNoCandidates,
    /// Skipped because input was under 5 words.
    SkippedTooShort,
    /// Skipped because `llm_cleanup_enabled=false` in settings.
    Disabled,
    /// Sidecar could not be started or the model could not be loaded.
    Unavailable { reason: String },
    /// Sidecar responded with an error. Raw text was pasted.
    Failed { reason: String },
    /// Inference completed, but no proposal edits passed source validation.
    Rejected { reason: String },
    /// Cleanup exceeded the outer timeout. The subprocess was killed.
    TimedOut { elapsed_ms: u64 },
    /// Default / no cleanup was attempted this recording.
    #[default]
    Idle,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Transcription {
    pub id: String,
    /// Ordinary output: ASR with vocabulary and explicit dictionary corrections.
    pub text: String,
    pub duration_ms: u64,
    pub created_at: DateTime<Utc>,
    pub word_count: usize,
    #[serde(default)]
    pub cancelled: bool,
    /// A microphone failure means this text covers only the captured prefix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_error: Option<String>,
    /// Original ASR output, retained whenever postprocessing changes the text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_text: Option<String>,
    /// Optional experimental proposal. Review and explicit Copy are required.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup_suggestion: Option<String>,
    /// Whether LLM cleanup was applied to this legacy transcription
    #[serde(default)]
    pub llm_applied: bool,
    /// Detailed cleanup outcome (see `LlmCleanupStatus`). Older entries that
    /// lack this field deserialize as `Idle`.
    #[serde(default = "default_llm_cleanup_status")]
    pub llm_cleanup_status: LlmCleanupStatus,
    /// When this entry was first saved to history. Retention measures age from
    /// here, because a recovered recording keeps its original `created_at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum AppStateEnum {
    Idle,
    Recording,
    Transcribing,
    CleaningUp,
    Pasting,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DictionaryEntry {
    pub heard: String,
    pub replacement: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Settings {
    pub push_to_talk_shortcut: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub push_to_talk_shortcut_alt: Option<String>,
    pub toggle_shortcut: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toggle_shortcut_alt: Option<String>,
    pub cancel_shortcut: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel_shortcut_alt: Option<String>,
    #[serde(default = "default_open_settings_shortcut")]
    pub open_settings_shortcut: String,
    pub show_overlay: bool,
    pub auto_paste: bool,
    pub restore_clipboard: bool,
    #[serde(default = "default_true")]
    pub restore_focus_before_paste: bool,
    pub launch_at_login: bool,
    #[serde(default)]
    pub llm_cleanup_enabled: bool,
    #[serde(default)]
    pub llm_cleanup_mode: CleanupMode,
    #[serde(default)]
    pub dictionary: Vec<DictionaryEntry>,
    #[serde(default)]
    pub vocabulary: Vec<String>,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    /// cpal input device name. `None` follows the system default input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_device: Option<String>,
    /// Play a system sound when recording starts, stops, is cancelled or fails.
    #[serde(default)]
    pub sound_cues: bool,
    /// Transcribe while the user speaks: the overlay shows the words, and
    /// the text is ready sooner after the stop. With AWS Transcribe, the
    /// audio is then sent during the recording.
    #[serde(default = "default_true")]
    pub live_transcript: bool,
    /// Delete history entries older than this many days. `0` keeps them until
    /// the user deletes them.
    #[serde(default)]
    pub history_retention_days: u32,
    /// Delete retained recordings older than this many days. `0` keeps them
    /// until the user deletes them.
    #[serde(default)]
    pub audio_retention_days: u32,
    /// The local model (default) or a cloud service.
    #[serde(default)]
    pub speech_engine: SpeechEngine,
    /// Language hint for local Cohere Transcribe 2.0 Nano (`"auto"` or ISO-639-1 code).
    #[serde(default = "default_auto")]
    pub local_language: String,
    /// Native transcript mode for Cohere Transcribe 2.0 Nano (`verbatim` or `clean`).
    #[serde(default)]
    pub local_transcript_mode: AsrTranscriptMode,
    #[serde(default)]
    pub aws_transcribe: AwsTranscribeSettings,
    /// The local model (default) or a cloud service, for AI cleanup.
    #[serde(default)]
    pub cleanup_engine: CleanupEngine,
    #[serde(default)]
    pub aws_bedrock: AwsBedrockSettings,
}

impl Settings {
    /// Longest retention the settings accept, in days.
    pub const MAX_RETENTION_DAYS: u32 = 3650;

    pub fn normalize(&mut self) -> Result<(), String> {
        if self.vocabulary.iter().any(|term| term.chars().any(char::is_control)) {
            return Err("Vocabulary terms cannot contain control characters".into());
        }
        self.vocabulary.iter_mut().for_each(|term| *term = term.trim().to_owned());
        // An untouched "Add replacement" row is not a replacement. Rows with
        // only one side filled stay so validation can name them.
        for entry in &mut self.dictionary {
            entry.heard = entry.heard.trim().to_owned();
            entry.replacement = entry.replacement.trim().to_owned();
        }
        self.dictionary.retain(|entry| !(entry.heard.is_empty() && entry.replacement.is_empty()));
        self.input_device = self.input_device.take()
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty());
        self.aws_transcribe.normalize();
        self.aws_bedrock.normalize();
        let lang = self.local_language.trim().to_ascii_lowercase();
        self.local_language = if lang.is_empty() { "auto".into() } else { lang };
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.push_to_talk_shortcut.trim().is_empty() {
            return Err("Push-to-talk shortcut cannot be empty".into());
        }
        if self.toggle_shortcut.trim().is_empty() {
            return Err("Toggle shortcut cannot be empty".into());
        }
        if self.cancel_shortcut.trim().is_empty() {
            return Err("Cancel shortcut cannot be empty".into());
        }
        // Parse with the same native shortcut library used for registration.
        // Modifier order/case and aliases such as Ctrl/Control must not bypass
        // conflict detection, including alternates and the Settings shortcut.
        let shortcuts = [
            ("Push-to-talk", Some(self.push_to_talk_shortcut.as_str())),
            ("Alternate push-to-talk", self.push_to_talk_shortcut_alt.as_deref()),
            ("Toggle recording", Some(self.toggle_shortcut.as_str())),
            ("Alternate toggle", self.toggle_shortcut_alt.as_deref()),
            ("Cancel recording", Some(self.cancel_shortcut.as_str())),
            ("Alternate cancel", self.cancel_shortcut_alt.as_deref()),
            ("Open Settings", Some(self.open_settings_shortcut.as_str())),
        ];
        let mut registered = std::collections::HashMap::new();
        for (label, shortcut) in shortcuts {
            let Some(shortcut) = shortcut.filter(|value| !value.trim().is_empty()) else { continue; };
            let parsed = shortcut.parse::<tauri_plugin_global_shortcut::Shortcut>()
                .map_err(|error| format!("{label} shortcut is invalid: {error}"))?;
            if label == "Push-to-talk" || label == "Alternate push-to-talk" {
                crate::hotkeys::manager::ptt_virtual_key(shortcut)?;
            }
            if let Some(previous) = registered.insert(parsed, label) {
                return Err(format!("{label} and {previous} shortcuts cannot be the same"));
            }
        }
        for (label, days) in [
            ("History retention", self.history_retention_days),
            ("Recording retention", self.audio_retention_days),
        ] {
            if days > Self::MAX_RETENTION_DAYS {
                return Err(format!("{label} cannot exceed {} days", Self::MAX_RETENTION_DAYS));
            }
        }
        if let Some(device) = &self.input_device {
            if device.chars().count() > 256 || device.chars().any(char::is_control) {
                return Err("Microphone name is invalid".into());
            }
        }
        if !SUPPORTED_LOCAL_LANGUAGES.contains(&self.local_language.as_str()) {
            return Err(format!("Unsupported local language '{}'", self.local_language));
        }
        crate::dictionary::validate(&self.dictionary)?;
        crate::asr::vocabulary::validate(&self.vocabulary)?;
        crate::asr::aws_transcribe::validate(&self.aws_transcribe)?;
        if self.speech_engine == SpeechEngine::AwsTranscribe && self.aws_transcribe.profile.is_none() {
            return Err("Choose an AWS profile for AWS Transcribe.".into());
        }
        crate::llm::bedrock::validate(&self.aws_bedrock)?;
        if self.llm_cleanup_enabled && self.cleanup_engine == CleanupEngine::AwsBedrock && self.aws_bedrock.profile.is_none() {
            return Err("Choose an AWS profile for AWS Bedrock.".into());
        }
        Ok(())
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            push_to_talk_shortcut: "CommandOrControl+Shift+Space".into(),
            push_to_talk_shortcut_alt: None,
            toggle_shortcut: "CommandOrControl+Shift+D".into(),
            toggle_shortcut_alt: None,
            cancel_shortcut: "Escape".into(),
            cancel_shortcut_alt: None,
            open_settings_shortcut: default_open_settings_shortcut(),
            show_overlay: true,
            auto_paste: true,
            restore_clipboard: true,
            restore_focus_before_paste: true,
            launch_at_login: false,
            llm_cleanup_enabled: false,
            llm_cleanup_mode: CleanupMode::default(),
            dictionary: Vec::new(),
            vocabulary: Vec::new(),
            auto_check_updates: true,
            input_device: None,
            sound_cues: false,
            live_transcript: true,
            history_retention_days: 0,
            audio_retention_days: 0,
            speech_engine: SpeechEngine::default(),
            local_language: default_auto(),
            local_transcript_mode: AsrTranscriptMode::default(),
            aws_transcribe: AwsTranscribeSettings::default(),
            cleanup_engine: CleanupEngine::default(),
            aws_bedrock: AwsBedrockSettings::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmStatus {
    pub enabled: bool,
    pub busy: bool,
    pub available: bool,
    pub unavailable_reason: Option<String>,
    pub downloaded: bool,
    pub downloading: bool,
    #[serde(default)]
    pub preparing: bool,
    #[serde(default)]
    pub setup_error: Option<String>,
    pub loaded: bool,
    pub model_name: String,
    pub model_url: String,
    pub download_size_mb: u64,
    pub model_path: Option<String>,
    /// Most recent cleanup outcome — populated from `AppState.llm_last_status`.
    /// Frontend uses this to display a status badge in the settings panel.
    #[serde(default = "default_llm_cleanup_status")]
    pub last_cleanup_status: LlmCleanupStatus,
    /// The saved cleanup engine. The fields above describe the local model
    /// in both modes.
    #[serde(default)]
    pub engine: CleanupEngine,
    /// Amazon Bedrock only: where the dictation text goes.
    #[serde(default)]
    pub notice: Option<String>,
    /// Amazon Bedrock only: why no request can be made.
    #[serde(default)]
    pub cloud_error: Option<String>,
}

/// A speech model that earlier releases used and that is still on disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviousModel {
    pub name: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelStatus {
    pub initializing: bool,
    pub error: Option<String>,
    pub downloaded: bool,
    pub loaded: bool,
    pub path: Option<String>,
    pub name: String,
    pub size_bytes: Option<u64>,
    /// The cached speech model differs from the files this build was qualified
    /// with. Dictation still works; Settings offers a re-download.
    #[serde(default)]
    pub integrity_warning: Option<String>,
    /// An earlier speech model is serving: the newer one is downloading, or
    /// could not be loaded.
    #[serde(default)]
    pub notice: Option<String>,
    /// The previous speech model is still on disk although the current one
    /// serves. Settings offers to delete it.
    #[serde(default)]
    pub previous_model: Option<PreviousModel>,
    /// The engine that transcribes. With a cloud engine no model is loaded.
    #[serde(default)]
    pub engine: SpeechEngine,
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- Settings::validate() ---

    #[test]
    fn validate_rejects_empty_push_to_talk() {
        let s = Settings { push_to_talk_shortcut: "".into(), ..Default::default() };
        assert!(s.validate().is_err());
    }

    #[test]
    fn validate_rejects_empty_toggle() {
        let s = Settings { toggle_shortcut: "  ".into(), ..Default::default() };
        assert!(s.validate().is_err());
    }

    #[test]
    fn validate_rejects_empty_cancel() {
        let s = Settings { cancel_shortcut: "".into(), ..Default::default() };
        assert!(s.validate().is_err());
    }

    #[test]
    fn legacy_fields_are_ignored_by_the_model() {
        let json = r#"{
            "push_to_talk_shortcut": "Ctrl+Space",
            "toggle_shortcut": "Ctrl+D",
            "cancel_shortcut": "Escape",
            "show_overlay": true,
            "auto_paste": true,
            "restore_clipboard": true,
            "model_path": "/old/model",
            "language": "en",
            "max_history": 42,
            "launch_at_login": false,
            "vocabulary": ["Qwen"]
        }"#;
        let loaded: Settings = serde_json::from_str(json).unwrap();
        assert_eq!(loaded.vocabulary, ["Qwen"]);
        // A legacy history limit must never become a deletion policy.
        assert_eq!(loaded.history_retention_days, 0);
        assert_eq!(loaded.audio_retention_days, 0);
        // Only the top level counts: the AWS options have their own `language`.
        let saved = serde_json::to_value(&loaded).unwrap();
        for legacy in ["model_path", "language", "max_history"] {
            assert!(saved.get(legacy).is_none(), "{legacy} must not be written back");
        }
    }

    #[test]
    fn normalize_trims_dictionary_rows_and_drops_untouched_ones() {
        let mut settings = Settings {
            dictionary: vec![
                DictionaryEntry { heard: String::new(), replacement: "  ".into() },
                DictionaryEntry { heard: " quinn ".into(), replacement: " Qwen".into() },
                DictionaryEntry { heard: "half".into(), replacement: String::new() },
            ],
            input_device: Some("   ".into()),
            ..Default::default()
        };
        settings.normalize().unwrap();
        assert_eq!(settings.dictionary.len(), 2);
        assert_eq!(settings.dictionary[0], DictionaryEntry { heard: "quinn".into(), replacement: "Qwen".into() });
        assert!(settings.input_device.is_none());
        // A half-filled row is the user's mistake to fix, not ours to guess.
        assert!(settings.validate().unwrap_err().contains("Dictionary row 2"));
    }

    #[test]
    fn validate_bounds_retention() {
        let mut settings = Settings { history_retention_days: Settings::MAX_RETENTION_DAYS, ..Default::default() };
        assert!(settings.validate().is_ok());
        settings.audio_retention_days = Settings::MAX_RETENTION_DAYS + 1;
        assert!(settings.validate().unwrap_err().contains("Recording retention"));
    }

    #[test]
    fn validate_rejects_push_to_talk_equals_toggle() {
        let s = Settings {
            push_to_talk_shortcut: "Ctrl+A".into(),
            toggle_shortcut: "Ctrl+A".into(),
            ..Default::default()
        };
        assert!(s.validate().is_err());
    }

    #[test]
    fn validate_rejects_push_to_talk_equals_cancel() {
        let s = Settings {
            push_to_talk_shortcut: "Ctrl+B".into(),
            cancel_shortcut: "Ctrl+B".into(),
            ..Default::default()
        };
        assert!(s.validate().is_err());
    }

    #[test]
    fn validate_rejects_toggle_equals_cancel() {
        let s = Settings {
            toggle_shortcut: "Ctrl+C".into(),
            cancel_shortcut: "Ctrl+C".into(),
            ..Default::default()
        };
        assert!(s.validate().is_err());
    }

    #[test]
    fn validate_rejects_conflicting_alt_shortcuts() {
        let defaults = Settings::default();
        let s = Settings {
            push_to_talk_shortcut_alt: Some(defaults.toggle_shortcut.clone()),
            ..defaults
        };
        assert!(s.validate().is_err());
    }

    #[test]
    fn validate_accepts_valid_defaults() {
        let s = Settings::default();
        assert!(s.validate().is_ok());
    }

    // --- Settings::default() ---

    #[test]
    fn default_settings_values() {
        let s = Settings::default();
        assert_eq!(s.push_to_talk_shortcut, "CommandOrControl+Shift+Space");
        assert_eq!(s.toggle_shortcut, "CommandOrControl+Shift+D");
        assert_eq!(s.cancel_shortcut, "Escape");
        assert_eq!(s.open_settings_shortcut, "CommandOrControl+Shift+Comma");
        assert!(s.push_to_talk_shortcut_alt.is_none());
        assert!(s.toggle_shortcut_alt.is_none());
        assert!(s.cancel_shortcut_alt.is_none());
        assert!(s.show_overlay);
        assert!(s.auto_paste);
        assert!(s.restore_clipboard);
        assert!(s.restore_focus_before_paste);
        assert!(s.input_device.is_none());
        assert!(!s.sound_cues);
        assert!(s.live_transcript);
        assert_eq!(s.history_retention_days, 0);
        assert_eq!(s.audio_retention_days, 0);
        assert!(!s.launch_at_login);
        assert!(!s.llm_cleanup_enabled);
        assert!(s.dictionary.is_empty());
        assert!(s.auto_check_updates);
    }

    // --- Settings serde round-trip ---

    #[test]
    fn settings_serde_round_trip() {
        let original = Settings::default();
        let json = serde_json::to_string(&original).unwrap();
        let deserialized: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(original, deserialized);
    }

    #[test]
    fn settings_serde_round_trip_with_custom_values() {
        let original = Settings {
            push_to_talk_shortcut: "Ctrl+Space".into(),
            push_to_talk_shortcut_alt: Some("Alt+Space".into()),
            history_retention_days: 30,
            input_device: Some("MacBook Pro Microphone".into()),
            llm_cleanup_enabled: true,
            auto_check_updates: false,
            ..Default::default()
        };
        let json = serde_json::to_string(&original).unwrap();
        let deserialized: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(original, deserialized);
    }

    // --- Settings backward compat ---

    #[test]
    fn settings_backward_compat_missing_fields_use_defaults() {
        // Simulate a JSON from an older version that lacks newer fields
        let json = r#"{
            "push_to_talk_shortcut": "Ctrl+Space",
            "toggle_shortcut": "Ctrl+D",
            "cancel_shortcut": "Escape",
            "show_overlay": true,
            "auto_paste": true,
            "restore_clipboard": true,
            "model_path": "",
            "language": "auto",
            "max_history": 200,
            "launch_at_login": false
        }"#;
        let s: Settings = serde_json::from_str(json).unwrap();
        // Fields with serde defaults should be populated
        assert!(s.restore_focus_before_paste); // default_true
        assert!(!s.llm_cleanup_enabled); // default false
        assert!(s.auto_check_updates); // default_true
        assert!(s.live_transcript); // default_true
        assert_eq!(s.open_settings_shortcut, "CommandOrControl+Shift+Comma"); // default_open_settings_shortcut
        assert!(s.push_to_talk_shortcut_alt.is_none());
        assert!(s.toggle_shortcut_alt.is_none());
        assert!(s.cancel_shortcut_alt.is_none());
        // A file of an earlier version selects no engine: the local model is
        // used. Its legacy `language` key is not the AWS language.
        assert_eq!(s.speech_engine, SpeechEngine::Local);
        assert_eq!(s.aws_transcribe, AwsTranscribeSettings::default());
        assert_eq!(s.aws_transcribe.language, "en-US");
    }

    #[test]
    fn the_local_engine_is_the_default_and_the_cloud_engine_needs_a_profile() {
        assert_eq!(Settings::default().speech_engine, SpeechEngine::Local);
        assert_eq!(serde_json::to_value(Settings::default()).unwrap()["speech_engine"], "local");

        let mut cloud = Settings { speech_engine: SpeechEngine::AwsTranscribe, ..Default::default() };
        assert_eq!(cloud.validate().unwrap_err(), "Choose an AWS profile for AWS Transcribe.");
        // Spaces only is no profile.
        cloud.aws_transcribe.profile = Some("   ".into());
        cloud.normalize().unwrap();
        assert_eq!(cloud.validate().unwrap_err(), "Choose an AWS profile for AWS Transcribe.");
        cloud.aws_transcribe.profile = Some("  work ".into());
        cloud.aws_transcribe.vocabulary_name = Some(String::new());
        cloud.normalize().unwrap();
        assert_eq!(cloud.validate(), Ok(()));
        assert_eq!(cloud.aws_transcribe.profile.as_deref(), Some("work"));
        assert_eq!(cloud.aws_transcribe.vocabulary_name, None);

        // The AWS options are examined in local mode too, but no profile is needed.
        let local = Settings { aws_transcribe: AwsTranscribeSettings { region: Some("nowhere-1".into()), ..Default::default() }, ..Default::default() };
        assert!(local.validate().unwrap_err().contains("Region"));
    }

    #[test]
    fn the_speech_engine_and_its_options_survive_a_round_trip() {
        let saved = Settings {
            speech_engine: SpeechEngine::AwsTranscribe,
            aws_transcribe: AwsTranscribeSettings {
                profile: Some("work".into()),
                region: Some("eu-west-1".into()),
                language: "de-DE".into(),
                vocabulary_name: Some("team-words".into()),
            },
            ..Default::default()
        };
        let json = serde_json::to_value(&saved).unwrap();
        assert_eq!(json["speech_engine"], "aws_transcribe");
        assert_eq!(json["aws_transcribe"], serde_json::json!({
            "profile": "work", "region": "eu-west-1", "language": "de-DE", "vocabulary_name": "team-words"
        }));
        assert_eq!(serde_json::from_value::<Settings>(json).unwrap(), saved);
        // Values that are not set are left out, and a missing or null value reads as not set.
        assert_eq!(serde_json::to_value(AwsTranscribeSettings::default()).unwrap(), serde_json::json!({ "language": "en-US" }));
        let partial: AwsTranscribeSettings = serde_json::from_str(r#"{"profile": null, "region": "us-east-2"}"#).unwrap();
        assert_eq!(partial, AwsTranscribeSettings { region: Some("us-east-2".into()), ..Default::default() });
    }

    // --- AppStateEnum serde ---

    #[test]
    fn app_state_enum_serde_round_trip() {
        let states = vec![
            AppStateEnum::Idle,
            AppStateEnum::Recording,
            AppStateEnum::Transcribing,
            AppStateEnum::CleaningUp,
            AppStateEnum::Pasting,
        ];
        for state in states {
            let json = serde_json::to_string(&state).unwrap();
            let deserialized: AppStateEnum = serde_json::from_str(&json).unwrap();
            assert_eq!(state, deserialized);
        }
    }

    #[test]
    fn app_state_enum_serializes_as_string() {
        let json = serde_json::to_string(&AppStateEnum::Recording).unwrap();
        assert_eq!(json, "\"Recording\"");
    }

    // --- Transcription serde ---

    #[test]
    fn transcription_serde_round_trip() {
        let t = Transcription {
            id: "abc-123".into(),
            text: "hello world".into(),
            duration_ms: 1500,
            created_at: Utc::now(),
            word_count: 2,
            cancelled: false,
            capture_error: Some("Microphone disconnected".into()),
            raw_text: Some("hello uh world".into()),
            cleanup_suggestion: None,
            llm_applied: true,
            llm_cleanup_status: LlmCleanupStatus::Applied { elapsed_ms: 1234 },
            saved_at: Some(Utc::now()),
        };
        let json = serde_json::to_string(&t).unwrap();
        let deserialized: Transcription = serde_json::from_str(&json).unwrap();
        assert_eq!(t, deserialized);
    }

    #[test]
    fn transcription_serde_missing_optional_fields() {
        let json = r#"{
            "id": "test-1",
            "text": "hello",
            "duration_ms": 100,
            "created_at": "2024-01-01T00:00:00Z",
            "word_count": 1
        }"#;
        let t: Transcription = serde_json::from_str(json).unwrap();
        assert!(!t.cancelled);
        assert!(t.capture_error.is_none());
        assert!(t.raw_text.is_none());
        assert!(!t.llm_applied);
        assert!(t.cleanup_suggestion.is_none());
        assert_eq!(t.llm_cleanup_status, LlmCleanupStatus::Idle);
    }

    #[test]
    fn transcription_skips_none_raw_text_in_serialization() {
        let t = Transcription {
            id: "test-2".into(),
            text: "hello".into(),
            duration_ms: 100,
            created_at: Utc::now(),
            word_count: 1,
            cancelled: false,
            capture_error: None,
            raw_text: None,
            cleanup_suggestion: None,
            llm_applied: false,
            llm_cleanup_status: LlmCleanupStatus::Idle,
            saved_at: None,
        };
        let json = serde_json::to_string(&t).unwrap();
        assert!(!json.contains("raw_text"));
        assert!(!json.contains("cleanup_suggestion"));
    }

    #[test]
    fn llm_cleanup_status_serializes_applied_with_elapsed() {
        let s = LlmCleanupStatus::Applied { elapsed_ms: 1500 };
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(json, r#"{"kind":"applied","detail":{"elapsed_ms":1500}}"#);
    }

    #[test]
    fn llm_cleanup_status_serializes_unit_variant_as_kind_only() {
        let s = LlmCleanupStatus::SkippedTooShort;
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(json, r#"{"kind":"skipped_too_short"}"#);
    }

    #[test]
    fn llm_cleanup_status_serializes_failed_with_reason() {
        let s = LlmCleanupStatus::Failed { reason: "broken pipe".into() };
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains(r#""kind":"failed""#));
        assert!(json.contains(r#""reason":"broken pipe""#));
    }

    #[test]
    fn llm_cleanup_status_round_trip() {
        let statuses = vec![
            LlmCleanupStatus::Applied { elapsed_ms: 1500 },
            LlmCleanupStatus::Suggested { elapsed_ms: 1500 },
            LlmCleanupStatus::NoChanges,
            LlmCleanupStatus::SkippedNoCandidates,
            LlmCleanupStatus::SkippedTooShort,
            LlmCleanupStatus::Disabled,
            LlmCleanupStatus::Unavailable { reason: "no sidecar".into() },
            LlmCleanupStatus::Failed { reason: "timeout".into() },
            LlmCleanupStatus::TimedOut { elapsed_ms: 300_000 },
            LlmCleanupStatus::Idle,
        ];
        for s in statuses {
            let json = serde_json::to_string(&s).unwrap();
            let deserialized: LlmCleanupStatus = serde_json::from_str(&json).unwrap();
            assert_eq!(s, deserialized);
        }
    }

    #[test]
    fn shortcut_aliases_and_modifier_order_cannot_hide_a_conflict() {
        let mut settings = Settings {
            push_to_talk_shortcut: "Control+Shift+A".into(),
            open_settings_shortcut: "shift+ctrl+KeyA".into(),
            ..Default::default()
        };
        assert!(settings.validate().unwrap_err().contains("Open Settings"));
        settings.open_settings_shortcut.clear();
        settings.toggle_shortcut_alt = Some("NotAnActualKey".into());
        assert!(settings.validate().unwrap_err().contains("Alternate toggle"));
        settings.toggle_shortcut_alt = None;
        assert!(settings.validate().is_ok());
    }

    #[test]
    fn the_local_cleanup_engine_is_the_default_and_bedrock_needs_a_profile_when_cleanup_is_on() {
        let defaults = serde_json::to_value(Settings::default()).unwrap();
        assert_eq!(defaults["cleanup_engine"], "local");
        assert_eq!(defaults["aws_bedrock"], serde_json::json!({ "model": "haiku-5.5" }));
        // A settings file of an earlier version has neither key.
        let mut earlier = defaults.clone();
        earlier.as_object_mut().unwrap().retain(|key, _| key != "cleanup_engine" && key != "aws_bedrock");
        let loaded: Settings = serde_json::from_value(earlier).unwrap();
        assert_eq!((loaded.cleanup_engine, loaded.aws_bedrock), (CleanupEngine::Local, AwsBedrockSettings::default()));

        // Amazon Bedrock without a profile is valid while cleanup is off.
        let mut cloud = Settings { cleanup_engine: CleanupEngine::AwsBedrock, ..Default::default() };
        assert_eq!(cloud.validate(), Ok(()));
        cloud.llm_cleanup_enabled = true;
        assert_eq!(cloud.validate().unwrap_err(), "Choose an AWS profile for AWS Bedrock.");
        // Spaces only is no profile.
        cloud.aws_bedrock.profile = Some("   ".into());
        cloud.normalize().unwrap();
        assert_eq!(cloud.validate().unwrap_err(), "Choose an AWS profile for AWS Bedrock.");
        cloud.aws_bedrock.profile = Some("  work ".into());
        cloud.aws_bedrock.region = Some(String::new());
        cloud.normalize().unwrap();
        assert_eq!(cloud.validate(), Ok(()));
        assert_eq!(cloud.aws_bedrock, AwsBedrockSettings { profile: Some("work".into()), region: None, model: BedrockModel::Haiku55 });

        // The options are examined with the local engine too, but no profile is needed.
        let local = Settings {
            llm_cleanup_enabled: true,
            aws_bedrock: AwsBedrockSettings { region: Some("nowhere-1".into()), ..Default::default() },
            ..Default::default()
        };
        assert!(local.validate().unwrap_err().contains("Region"));
    }

    #[test]
    fn the_cleanup_engine_and_its_options_survive_a_round_trip() {
        for (model, name) in [
            (BedrockModel::Haiku55, "haiku-5.5"),
            (BedrockModel::Sonnet55, "sonnet-5.5"),
            (BedrockModel::Opus55, "opus-5.5"),
            (BedrockModel::Gpt62Sol, "gpt-6.2-sol"),
        ] {
            let saved = Settings {
                cleanup_engine: CleanupEngine::AwsBedrock,
                aws_bedrock: AwsBedrockSettings { profile: Some("work".into()), region: Some("eu-west-1".into()), model },
                ..Default::default()
            };
            let json = serde_json::to_value(&saved).unwrap();
            assert_eq!(json["cleanup_engine"], "aws_bedrock");
            assert_eq!(json["aws_bedrock"], serde_json::json!({ "profile": "work", "region": "eu-west-1", "model": name }));
            assert_eq!(serde_json::from_value::<Settings>(json).unwrap(), saved);
        }
        // A null value reads as not set. A model that this version does not know does not load.
        let partial: AwsBedrockSettings = serde_json::from_str(r#"{"profile": null, "region": "us-east-2"}"#).unwrap();
        assert_eq!(partial, AwsBedrockSettings { region: Some("us-east-2".into()), ..Default::default() });
        assert!(serde_json::from_str::<AwsBedrockSettings>(r#"{"model": "opus-9"}"#).is_err());
    }
}
