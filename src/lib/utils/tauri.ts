import { invoke } from "@tauri-apps/api/core";

// ---- Types matching Rust models ----

/**
 * Outcome of the LLM cleanup step for a single transcription.
 * Matches the Rust `LlmCleanupStatus` enum with `#[serde(tag="kind", content="detail")]`.
 */
export type LlmCleanupStatus =
	| { kind: "applied"; detail: { elapsed_ms: number } }
	| { kind: "suggested"; detail: { elapsed_ms: number } }
	| { kind: "no_changes" }
	| { kind: "skipped_no_candidates" }
	| { kind: "skipped_too_short" }
	| { kind: "disabled" }
	| { kind: "unavailable"; detail: { reason: string } }
	| { kind: "failed"; detail: { reason: string } }
	| { kind: "rejected"; detail: { reason: string } }
	| { kind: "timed_out"; detail: { elapsed_ms: number } }
	| { kind: "idle" };

export interface Transcription {
	id: string;
	text: string;
	duration_ms: number;
	created_at: string;
	word_count: number;
	cancelled?: boolean;
	capture_error?: string | null;
	raw_text?: string;
	llm_applied?: boolean;
	cleanup_suggestion?: string | null;
	llm_cleanup_status?: LlmCleanupStatus;
	/** When the entry was first saved to history; absent on entries from older builds. */
	saved_at?: string | null;
}

/** Native eviction acknowledgements are present only after a durable save. */
export type TranscriptionEvent = Transcription & { removed_ids?: string[] };

export type AppStateEnum =
	| "Idle"
	| "Recording"
	| "Transcribing"
	| "CleaningUp"
	| "Pasting";

export interface OverlaySnapshot {
	revision: number;
	generation: number;
	state: AppStateEnum;
	started_at_ms: number | null;
	/** True while a stopped dictation waits for the speech model to load. */
	loading_model: boolean;
	/** True: the live caption goes below the pill. False: above it. */
	caption_below: boolean;
	error: { event: string; payload: DictationError } | null;
}

/**
 * Payload of the `live-transcript` event. The caption shows `stable + volatile`.
 * `stable` no longer changes, but only its recent tail is sent, so it can begin mid-sentence.
 * The next event can rewrite `volatile`.
 */
export interface LiveTranscriptUpdate {
	generation: number;
	stable: string;
	volatile: string;
}

export function getOverlaySnapshot(): Promise<OverlaySnapshot> {
	return invoke("get_overlay_snapshot");
}

export interface DictionaryEntry {
	heard: string;
	replacement: string;
}

export type SpeechEngine = 'local' | 'aws_transcribe';

export type AsrTranscriptMode = 'verbatim' | 'clean';

export const LOCAL_ASR_LANGUAGES: ReadonlyArray<{ code: string; label: string }> = [
	{ code: 'auto', label: 'Auto-detect' },
	{ code: 'en', label: 'English' },
	{ code: 'es', label: 'Spanish' },
	{ code: 'fr', label: 'French' },
	{ code: 'de', label: 'German' },
	{ code: 'it', label: 'Italian' },
	{ code: 'pt', label: 'Portuguese' },
	{ code: 'nl', label: 'Dutch' },
	{ code: 'pl', label: 'Polish' },
	{ code: 'el', label: 'Greek' },
	{ code: 'ar', label: 'Arabic' },
	{ code: 'ja', label: 'Japanese' },
	{ code: 'zh', label: 'Chinese' },
	{ code: 'vi', label: 'Vietnamese' },
	{ code: 'ko', label: 'Korean' },
];

/** Options of the AWS Transcribe engine. The backend omits the optional keys that have no value. */
export interface AwsTranscribeSettings {
	/** Profile name in ~/.aws/config or ~/.aws/credentials. */
	profile?: string | null;
	/** Null or absent: the Region of the profile. */
	region?: string | null;
	/** AWS language code, such as `en-US`. */
	language: string;
	/** Name of a custom vocabulary in the AWS account. */
	vocabulary_name?: string | null;
}

export type CleanupEngine = 'local' | 'aws_bedrock';

/** Setting names of the Amazon Bedrock cleanup models. */
export type BedrockModel = 'haiku-5.5' | 'sonnet-5.5' | 'opus-5.5' | 'gpt-6.2-sol';

/** Options of the AWS Bedrock cleanup engine. The backend omits the optional keys that have no value. */
export interface AwsBedrockSettings {
	/** Profile name in ~/.aws/config or ~/.aws/credentials. */
	profile?: string | null;
	/** Null or absent: the Region of the profile. */
	region?: string | null;
	model: BedrockModel;
}

export interface Settings {
	push_to_talk_shortcut: string;
	push_to_talk_shortcut_alt?: string | null;
	toggle_shortcut: string;
	toggle_shortcut_alt?: string | null;
	cancel_shortcut: string;
	cancel_shortcut_alt?: string | null;
	open_settings_shortcut: string;
	show_overlay: boolean;
	auto_paste: boolean;
	restore_clipboard: boolean;
	restore_focus_before_paste: boolean;
	launch_at_login: boolean;
	llm_cleanup_enabled: boolean;
	llm_cleanup_mode: 'retype' | 'replace';
	dictionary: DictionaryEntry[];
	vocabulary: string[];
	auto_check_updates: boolean;
	/** cpal input device name; null or absent follows the system default. */
	input_device?: string | null;
	sound_cues: boolean;
	/** Transcribe while the user speaks: a caption in the overlay, and a sooner paste. */
	live_transcript: boolean;
	/** Days to keep history; 0 keeps entries until the user deletes them. */
	history_retention_days: number;
	/** Days to keep retained recordings; 0 keeps them until the user deletes them. */
	audio_retention_days: number;
	speech_engine: SpeechEngine;
	local_language: string;
	local_transcript_mode: AsrTranscriptMode;
	aws_transcribe: AwsTranscribeSettings;
	cleanup_engine: CleanupEngine;
	aws_bedrock: AwsBedrockSettings;
}

/** A speech model that earlier releases used and that is still on disk. */
export interface PreviousModel {
	name: string;
	size_bytes: number;
}

export interface ModelStatus {
	engine?: SpeechEngine;
	initializing?: boolean;
	error?: string | null;
	downloaded: boolean;
	loaded: boolean;
	path: string | null;
	name: string;
	size_bytes: number | null;
	/** Set when the cached speech model differs from the files this build was qualified with. */
	integrity_warning?: string | null;
	/** Set while an earlier speech model serves: the newer one is downloading, or could not be loaded. */
	notice?: string | null;
	/** Set while the previous speech model is on disk and no longer serves. Settings offers to delete it. */
	previous_model?: PreviousModel | null;
}

// ---- Recording commands ----

export function startRecording(): Promise<void> {
	return invoke("start_recording");
}

export function stopRecording(): Promise<void> {
	return invoke("stop_recording");
}

export function cancelRecording(): Promise<void> {
	return invoke("cancel_recording");
}

// ---- Transcription commands ----

export function getTranscriptions(): Promise<Transcription[]> {
	return invoke("get_transcriptions");
}

export function deleteTranscription(id: string): Promise<void> {
	return invoke("delete_transcription", { id });
}

export function clearTranscriptions(): Promise<string[]> {
	return invoke("clear_transcriptions");
}

export function exportTranscriptionsCsvFile(): Promise<string> {
	return invoke("export_transcriptions_csv_file");
}

/** Show a CSV export in Finder. Accepts only a path this app exported to Downloads. */
export function revealCsvExport(path: string): Promise<void> {
	return invoke("reveal_csv_export", { path });
}

// ---- Settings commands ----

export function getSettings(): Promise<Settings> {
	return invoke("get_settings");
}

export interface UpdateSettingsResult {
	settings: Settings;
	warnings: string[];
}

export function updateSettings(newSettings: Settings): Promise<UpdateSettingsResult> {
	return invoke("update_settings", { newSettings });
}

/** Why saved settings could not be read; null when they loaded normally. */
export function getSettingsLoadError(): Promise<string | null> {
	return invoke("get_settings_load_error");
}

/** Back up the unreadable settings file and start again from defaults. */
export function resetSettings(): Promise<Settings> {
	return invoke("reset_settings");
}

export interface InputDevice {
	name: string;
	is_default: boolean;
}

export function listInputDevices(): Promise<InputDevice[]> {
	return invoke("list_input_devices");
}

/** Payload of `model-download-progress` and `llm-download-progress`. */
export interface DownloadProgress {
	downloaded_bytes: number;
	total_bytes: number;
}

/** Payload of `hotkey-busy`: a start was requested while a dictation is still being processed. */
export interface HotkeyBusy {
	state: AppStateEnum;
}

export interface VocabularyStatus {
	supported: boolean;
	downloaded: boolean;
	loaded: boolean;
	preparing: boolean;
	download_size_mb: number;
	error: string | null;
}

export function getVocabularyStatus(): Promise<VocabularyStatus> {
	return invoke("get_vocabulary_status");
}

export function prepareVocabularyModel(): Promise<VocabularyStatus> {
	return invoke("prepare_vocabulary_model");
}

export function openUrl(url: string): Promise<void> {
	return invoke("open_url", { url });
}

export interface DictationError {
	error: string;
	generation?: number;
	audio_path?: string;
	clipboard_available?: boolean;
}

// ---- Permission types and commands ----

export interface PermissionStatus {
	/** "authorized", "denied", "not_determined", or "restricted" */
	microphone: string;
	/** AXIsProcessTrusted() result */
	accessibility_api: boolean;
	/** Functional test result (AXUIElement query) */
	accessibility_functional: boolean;
	/** True if API says trusted but functional test fails (needs app restart) */
	needs_restart: boolean;
}

export function requestAccessibilityPermission(): Promise<void> {
	return invoke("request_accessibility_permission");
}

export function requestMicrophonePermission(): Promise<boolean> {
	return invoke("request_microphone_permission");
}

export function checkAllPermissions(): Promise<PermissionStatus> {
	return invoke("check_all_permissions");
}

export function openAccessibilitySettings(): Promise<void> {
	return invoke("open_accessibility_settings");
}

export function openMicrophoneSettings(): Promise<void> {
	return invoke("open_microphone_settings");
}

// ---- Setup / onboarding commands ----

export interface AsrBackendInfo {
	backend: string;
	model_available: boolean;
}

export interface SetupResult {
	backend: string;
	microphone_permission: boolean;
	accessibility_permission: boolean;
	asr_ready: boolean;
	model_available: boolean;
	/** The speech engine's own error text when `asr_ready` is false. */
	error: string | null;
}

export function getAsrBackend(): Promise<AsrBackendInfo> {
	return invoke("get_asr_backend");
}

export function getModelStatus(): Promise<ModelStatus> {
	return invoke("get_model_status");
}

export function initAsr(): Promise<void> {
	return invoke("init_asr");
}

export function downloadModel(): Promise<void> {
	return invoke("download_model");
}

/** Replace speech-model files that fail verification. Downloads up to about 630 MB. */
export function redownloadSpeechModel(): Promise<void> {
	return invoke("redownload_speech_model");
}

/** Delete the previous speech model's folders. Resolves to the bytes freed. */
export function deletePreviousSpeechModel(): Promise<number> {
	return invoke("delete_previous_speech_model");
}

export function completeSetup(): Promise<SetupResult> {
	return invoke("complete_setup");
}

// ---- AWS Transcribe commands ----

export interface AwsProfile {
	name: string;
	region: string | null;
}

export interface AwsRegion {
	code: string;
	name: string;
}

export interface AwsTranscribeOptions {
	profiles: AwsProfile[];
	/** Why the AWS files could not be read; null when they were read or are absent. */
	profiles_error: string | null;
	regions: AwsRegion[];
	/** AWS language codes, such as `en-US`. */
	languages: string[];
}

export interface AwsTranscribeTest {
	region: string;
	seconds: number;
}

export function getAwsTranscribeOptions(): Promise<AwsTranscribeOptions> {
	return invoke("get_aws_transcribe_options");
}

/** Send one second of silence with these options. Rejects with a sentence for the user. */
export function testAwsTranscribe(options: AwsTranscribeSettings): Promise<AwsTranscribeTest> {
	return invoke("test_aws_transcribe", { options });
}

// ---- LLM transcript cleanup commands ----

export interface LlmStatus {
	enabled?: boolean;
	busy?: boolean;
	available: boolean;
	unavailable_reason: string | null;
	downloaded: boolean;
	downloading: boolean;
	loaded: boolean;
	preparing: boolean;
	setup_error: string | null;
	model_name: string;
	model_url: string;
	download_size_mb: number;
	model_path: string | null;
	last_cleanup_status: LlmCleanupStatus;
	/** The saved cleanup engine. The other fields describe the local model in both modes. */
	engine?: CleanupEngine;
	/** AWS Bedrock only: where SottoASR sends the text, with which profile and model. */
	notice?: string | null;
	/** AWS Bedrock only: why no request can be made. */
	cloud_error?: string | null;
}

export function getLlmStatus(): Promise<LlmStatus> {
	return invoke("get_llm_status");
}

export function prepareLlmModel(): Promise<LlmStatus> {
	return invoke("prepare_llm_model");
}

/** Rebuild the cleanup runtime after a broken-verdict failure. */
export function repairLlmRuntime(): Promise<LlmStatus> {
	return invoke("repair_llm_runtime");
}

export function deleteLlmModel(): Promise<void> {
	return invoke("delete_llm_model");
}

// ---- AWS Bedrock cleanup commands ----

/** The inference profile of one model in one Region. */
export interface BedrockRoute {
	model: BedrockModel;
	/** Such as `us.anthropic.claude-haiku-5-5`. */
	inference_profile: string;
	/** A sentence that says where AWS processes the text. */
	processed_in: string;
}

export interface BedrockRegion extends AwsRegion {
	routes: BedrockRoute[];
}

export interface BedrockModelOption {
	id: BedrockModel;
	/** Display name, such as "Claude Haiku 5.5". */
	name: string;
}

export interface BedrockCleanupOptions {
	profiles: AwsProfile[];
	/** Why the AWS files could not be read; null when they were read or are absent. */
	profiles_error: string | null;
	regions: BedrockRegion[];
	models: BedrockModelOption[];
}

export interface BedrockCleanupTest {
	region: string;
	/** Display name of the model. */
	model: string;
	inference_profile: string;
	seconds: number;
}

export function getBedrockCleanupOptions(): Promise<BedrockCleanupOptions> {
	return invoke("get_bedrock_cleanup_options");
}

/** Send one fixed sentence with these options. Rejects with a sentence for the user. */
export function testBedrockCleanup(options: AwsBedrockSettings): Promise<BedrockCleanupTest> {
	return invoke("test_bedrock_cleanup", { options });
}

// ---- App update commands ----

export interface UpdateStatus {
	update_available: boolean;
	version: string | null;
	release_notes: string | null;
	downloading: boolean;
	restart_pending: boolean;
}

export interface UpdateDownloadProgress {
	downloaded_bytes: number;
	total_bytes: number | null;
	/** 0.0 – 1.0 (or 0.0 if total is unknown). */
	progress: number;
}

export function checkAppUpdate(): Promise<string | null> {
	return invoke("check_app_update");
}

export function performAppUpdate(): Promise<string> {
	return invoke("perform_app_update");
}

export function getUpdateStatus(): Promise<UpdateStatus> {
	return invoke("get_update_status");
}

// ---- Recovery commands ----

/**
 * A recorded WAV that survived an exit before its transcript was saved.
 * Matches the Rust `RecoveryRecording` model.
 */
export interface RecoveryRecording {
	id: string;
	/** Full path to the durable audio file. The UI shows it verbatim. */
	audio_path: string;
	created_at: string;
	/** Null when the WAV header did not report a decodable duration. */
	duration_ms: number | null;
	size_bytes: number;
	/** A saved failure note for this recording, if one exists. */
	error: string | null;
}

export function getRecoverableRecordings(): Promise<RecoveryRecording[]> {
	return invoke("get_recoverable_recordings");
}

export function recoverRecording(id: string): Promise<Transcription> {
	return invoke("recover_recording", { id });
}

export function revealRecoveryRecording(id: string): Promise<void> {
	return invoke("reveal_recovery_recording", { id });
}

/** Delete a pending recording's audio. This cannot be undone. */
export function deleteRecoveryRecording(id: string): Promise<void> {
	return invoke("delete_recovery_recording", { id });
}

/**
 * Wording for an unclean exit that left no recoverable audio.
 * Null when the last session ended cleanly.
 */
export function getRecoveryNotice(): Promise<string | null> {
	return invoke("get_recovery_notice");
}

// ---- App, overlay and key-capture commands ----

/** Restart the app. Rejects while a dictation is in flight. */
export function restartApp(): Promise<void> {
	return invoke("restart_app");
}

export function startKeyCapture(): Promise<void> {
	return invoke("start_key_capture");
}

export function stopKeyCapture(): Promise<void> {
	return invoke("stop_key_capture");
}

export function overlayStartDrag(): Promise<void> {
	return invoke("overlay_start_drag");
}

export function dismissOverlayError(revision: number): Promise<void> {
	return invoke("dismiss_overlay_error", { revision });
}

/** Show a retained recording in Finder. Accepts only paths inside the app's recording directories. */
export function revealRecordingAudio(path: string): Promise<void> {
	return invoke("reveal_recording_audio", { path });
}

export function openTranscriptionHistory(): Promise<void> {
	return invoke("open_transcription_history");
}
