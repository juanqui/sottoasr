import AVFoundation
import Darwin
import FluidAudio
import Foundation

// Prepared independently so downloads and CoreML compilation never own the
// resident ASR engine. Rust transfers this retained object only when ready.
private final class VocabularyModels {
    let models: CtcModels
    let tokenizer: CtcTokenizer
    let directory: URL

    init(models: CtcModels, tokenizer: CtcTokenizer, directory: URL) {
        self.models = models
        self.tokenizer = tokenizer
        self.directory = directory
    }

    /// Repairs unreadable tokenizer metadata and, when `fetchModels` is set,
    /// fetches missing files at the pinned revision. Present model files are
    /// never replaced, and nothing loads here: Rust verifies the files first.
    static func download(to directory: URL, fetchModels: Bool) throws {
        try requireSdkFolder(directory)
        try waitForAsync {
            _ = try await VocabularyCache.tokenizer(at: directory, allowDownload: true)
            if fetchModels {
                // Download without ModelHub.loadModels' destructive cache-purge
                // fallback. An invalid model surfaces an error and stays on disk.
                try await ModelHub.download(.parakeetCtc110m, to: directory.deletingLastPathComponent(),
                    config: DownloadConfig(timeout: 120, minStallBytes: 256 * 1024, stallWindow: 30))
            }
        }
    }

    /// Loads verified local files. Never downloads.
    static func prepare(at directory: URL) throws -> VocabularyModels {
        try requireSdkFolder(directory)
        return try waitForAsync {
            let tokenizer = try await VocabularyCache.tokenizer(at: directory, allowDownload: false)
            let models = try await CtcModels.loadDirect(from: directory)
            return VocabularyModels(models: models, tokenizer: tokenizer, directory: directory)
        }
    }

    /// ModelHub writes into the parent folder under the repository's folder
    /// name, so any other leaf would verify one folder and download to another.
    private static func requireSdkFolder(_ directory: URL) throws {
        guard directory.lastPathComponent == Repo.parakeetCtc110m.folderName else {
            throw NSError(domain: "SottoASR", code: 5, userInfo: [NSLocalizedDescriptionKey:
                "The vocabulary model folder must be named \(Repo.parakeetCtc110m.folderName)."])
        }
    }
}

/// The live transcription of one recording. It decodes the windows that the
/// batch path decodes for the same audio, one at a time while the audio arrives.
private struct LiveSession {
    /// A decode with another number belongs to an earlier recording, or to
    /// a model that is no longer loaded, and is refused.
    let id: Int
    let language: CohereAsrConfig.Language?
    let mode: CohereAsrConfig.TranscriptMode
    /// Cohere's 35 s sliding window: the token lists of adjacent windows are
    /// merged on their overlap. Otherwise the windows are separate chunks.
    let sliding: Bool
    /// The merged tokens of the windows that are complete.
    var committed: [Int] = []
    /// Previews of the open window. A preview decodes only the newest part
    /// of the window, so its cost does not grow with the window:
    /// `previewBase` holds the merged tokens of the parts before
    /// `previewOffset`, and `previewLast` the tokens of the part from there.
    var previewBase: [Int] = []
    var previewLast: [Int] = []
    var previewOffset = 0
}

/// `nil` selects language detection.
private func cohereLanguage(_ language: String?) -> CohereAsrConfig.Language? {
    guard let raw = language?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
          !raw.isEmpty, raw != "auto"
    else { return nil }
    return CohereAsrConfig.Language(rawValue: raw)
}

private func cohereMode(_ transcriptMode: String?) -> CohereAsrConfig.TranscriptMode {
    transcriptMode?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "clean" ? .clean : .verbatim
}

// Rust exclusively owns this handle and waits for each async operation before
// making another call. Swift actors own all model and decoder work.
private final class AsrBridge {
    var manager: AsrManager?
    var cohereModels: CoherePipeline.LoadedModels?
    private var coherePipeline: CoherePipeline?
    private var live: LiveSession?
    private var liveSessions = 0
    var vocabulary: VocabularyModels? {
        didSet { cachedRescorer = nil }
    }
    private var cachedRescorer: (
        terms: [String],
        directory: URL,
        vocabulary: CustomVocabularyContext,
        spotter: CtcKeywordSpotter,
        rescorer: VocabularyRescorer
    )?

    func unloadVocabulary() {
        vocabulary = nil
        cachedRescorer = nil
    }

    func initialize(at directory: URL) throws {
        try waitForAsync {
            // Release any previously loaded model first so peak RAM stays ~1 model.
            self.manager = nil
            self.cohereModels = nil
            // A live transcription belongs to the model that started it.
            self.live = nil
            switch try await AsrCache.load(at: directory) {
            case .cohere(let models):
                self.unloadVocabulary()
                self.cohereModels = models
                if self.coherePipeline == nil {
                    self.coherePipeline = CoherePipeline()
                }
            case .parakeet(let models):
                let manager = AsrManager()
                try await manager.loadModels(models)
                self.manager = manager
            }
        }
    }

    func transcribe(
        _ path: String,
        terms: [String],
        language: String?,
        transcriptMode: String?
    ) throws -> (String, Double, Double, String) {
        if let cohereModels = self.cohereModels {
            return try waitForAsync {
                let url = URL(fileURLWithPath: path)
                let file = try AVAudioFile(forReading: url)
                let duration = Double(file.length) / file.processingFormat.sampleRate
                let samples = try AudioConverter().resampleAudioFile(url)

                let pipeline = self.coherePipeline ?? CoherePipeline()
                self.coherePipeline = pipeline
                let result = try await pipeline.transcribeLong(
                    audio: samples,
                    models: cohereModels,
                    language: cohereLanguage(language),
                    transcriptMode: cohereMode(transcriptMode)
                )
                return (result.text, duration, result.totalSeconds, "[]")
            }
        }

        guard let manager else {
            throw NSError(domain: "SottoASR", code: 1,
                          userInfo: [NSLocalizedDescriptionKey: "ASR has not been initialized"])
        }
        return try waitForAsync {
            let url = URL(fileURLWithPath: path)
            let file = try AVAudioFile(forReading: url)
            let duration = Double(file.length) / file.processingFormat.sampleRate
            // Never carry predictor state from a previous independent recording.
            var state = try TdtDecoderState()
            let vocabularyModels = terms.isEmpty ? nil : self.vocabulary
            let config = ASRConfig.default
            let estimatedSamples = Int((Double(file.length)
                * (Double(config.sampleRate) / file.processingFormat.sampleRate)).rounded(.up))
            let decoded: [Float]?
            let result: ASRResult
            if vocabularyModels != nil,
               !(config.streamingEnabled && estimatedSamples > config.streamingThreshold) {
                let samples = try AudioConverter().resampleAudioFile(url)
                decoded = samples
                result = try await manager.transcribe(samples, decoderState: &state)
            } else {
                decoded = nil
                result = try await manager.transcribe(url, decoderState: &state)
            }
            var candidates = "[]"
            if let vocabularyModels, let timings = result.tokenTimings, !timings.isEmpty {
                // Auxiliary failures preserve the complete original ASR result.
                // Only candidate evidence crosses FFI; Rust owns the acceptance policy.
                do {
                    let prepared: (CustomVocabularyContext, CtcKeywordSpotter, VocabularyRescorer)?
                    if let cached = self.cachedRescorer,
                       cached.terms == terms,
                       cached.directory == vocabularyModels.directory
                    {
                        prepared = (cached.vocabulary, cached.spotter, cached.rescorer)
                    } else {
                        let models = vocabularyModels.models
                        let tokenizer = vocabularyModels.tokenizer
                        let vocabularyTerms = terms.compactMap { term -> CustomVocabularyTerm? in
                            let ids = tokenizer.encode(term)
                            guard !ids.isEmpty, !ids.contains(0),
                                  term.allSatisfy({ $0.isLetter || $0 == " " }) else { return nil }
                            return CustomVocabularyTerm(text: term, ctcTokenIds: ids)
                        }
                        if vocabularyTerms.isEmpty {
                            self.cachedRescorer = nil
                            prepared = nil
                        } else {
                            let vocabulary = CustomVocabularyContext(terms: vocabularyTerms)
                            let spotter = CtcKeywordSpotter(models: models, blankId: models.vocabulary.count)
                            let rescorer = try await VocabularyRescorer.create(spotter: spotter,
                                vocabulary: vocabulary, config: .init(spotterRescueEnabled: false),
                                ctcModelDirectory: vocabularyModels.directory)
                            self.cachedRescorer = (terms, vocabularyModels.directory, vocabulary, spotter, rescorer)
                            prepared = (vocabulary, spotter, rescorer)
                        }
                    }
                    if let (vocabulary, spotter, rescorer) = prepared {
                        let samples = try decoded ?? AudioConverter().resampleAudioFile(url)
                        let spotted = try await spotter.spotKeywordsWithLogProbs(
                            audioSamples: samples, customVocabulary: vocabulary)
                        let evaluation = rescorer.ctcTokenEvaluateCandidates(transcript: result.text,
                            tokenTimings: timings, logProbs: spotted.logProbs,
                            frameDuration: spotted.frameDuration, cbw: 4.5,
                            marginSeconds: 0.1, minSimilarity: 0.55)
                        let rows: [[String: Any]] = evaluation.candidates.compactMap { candidate in
                            guard let range = candidate.baseTextUTF8Range,
                                  let original = candidate.rawOriginalCTCScore,
                                  let proposed = candidate.rawVocabularyCTCScore,
                                  original.isFinite, proposed.isFinite, candidate.similarity.isFinite
                            else { return nil }
                            return ["term": candidate.canonicalTerm, "start": range.lowerBound,
                                "end": range.upperBound, "similarity": candidate.similarity,
                                "vocabulary_score": proposed, "original_score": original]
                        }
                        candidates = String(data: try JSONSerialization.data(withJSONObject: rows), encoding: .utf8) ?? "[]"
                    }
                } catch {
                    // Never replace or truncate a successful transcript on auxiliary failure.
                    candidates = "[]"
                }
            }
            return (result.text, duration, result.processingTime, candidates)
        }
    }

    /// The text of a whole recording that the caller made 16 kHz mono. The
    /// caller resamples the file as it resamples the audio of a live
    /// transcription, so that both give the model the same samples.
    func transcribe(samples: [Float], language: String?, transcriptMode: String?) throws -> String {
        if let cohereModels = self.cohereModels {
            return try waitForAsync {
                let pipeline = self.coherePipeline ?? CoherePipeline()
                self.coherePipeline = pipeline
                return try await pipeline.transcribeLong(
                    audio: samples,
                    models: cohereModels,
                    language: cohereLanguage(language),
                    transcriptMode: cohereMode(transcriptMode)
                ).text
            }
        }
        guard let manager else {
            throw NSError(domain: "SottoASR", code: 1,
                          userInfo: [NSLocalizedDescriptionKey: "ASR has not been initialized"])
        }
        return try waitForAsync {
            var state = try TdtDecoderState()
            return try await manager.transcribe(samples, decoderState: &state).text
        }
    }

    /// Starts the live transcription of a recording and returns, as JSON, its
    /// session number and how the caller cuts the audio into windows. The
    /// numbers are the ones the batch path uses, so both paths decode the
    /// same windows.
    func liveBegin(language: String?, transcriptMode: String?) throws -> String {
        let rate = CohereAsrConfig.sampleRate
        liveSessions += 1
        var plan: [String: Any]
        if cohereModels != nil {
            let language = cohereLanguage(language)
            let sliding = !(language?.writesWithoutSpaces ?? false)
            live = LiveSession(id: liveSessions, language: language, mode: cohereMode(transcriptMode), sliding: sliding)
            let window = Int(CohereAsrConfig.maxAudioSeconds) * rate
            plan = sliding
                ? ["kind": "sliding", "window": window, "hop": Int(CohereAsrConfig.chunkHopSeconds) * rate]
                : [
                    "kind": "chunks", "single": window,
                    "max": Int(CohereAsrConfig.pauseChunkSeconds * Float(rate)),
                    "search": Int(CohereAsrConfig.pauseSearchSeconds * Float(rate)),
                    "separator": "", "authoritative": true,
                ]
        } else if manager != nil {
            live = LiveSession(id: liveSessions, language: nil, mode: .verbatim, sliding: false)
            // One encoder window of the Parakeet models holds 15 s. The batch
            // path cuts long audio in another way and can apply vocabulary
            // terms, so this text is a preview only.
            let window = 15 * rate
            plan = [
                "kind": "chunks", "single": window, "max": window, "search": 5 * rate,
                "separator": " ", "authoritative": false,
            ]
        } else {
            live = nil
            throw NSError(domain: "SottoASR", code: 1,
                          userInfo: [NSLocalizedDescriptionKey: "ASR has not been initialized"])
        }
        plan["session"] = liveSessions
        return String(decoding: try JSONSerialization.data(withJSONObject: plan), as: UTF8.self)
    }

    /// Decodes audio of the open window of live session `id`: 16 kHz samples
    /// that start `offset` samples after the start of the window.
    ///
    /// `commit` (with `offset` 0 and the complete window) keeps the window
    /// in the transcript. Without it the call is a preview. Previews of a
    /// sliding plan can start inside the window, where an earlier preview
    /// still has a few seconds of the same audio: the token lists are merged
    /// on that overlap, as the windows of the transcript are.
    ///
    /// With a sliding plan the result is the text of the recording so far.
    /// With a chunk plan it is the text of this audio only.
    func liveDecode(session id: Int, samples: [Float], offset: Int, commit: Bool) throws -> String {
        guard let session = live, session.id == id else {
            throw NSError(domain: "SottoASR", code: 4,
                          userInfo: [NSLocalizedDescriptionKey: "This live transcription is no longer in progress"])
        }
        if let cohereModels = self.cohereModels {
            return try waitForAsync {
                let pipeline = self.coherePipeline ?? CoherePipeline()
                self.coherePipeline = pipeline
                let result = try await pipeline.transcribe(
                    audio: samples,
                    models: cohereModels,
                    language: session.language,
                    transcriptMode: session.mode
                )
                guard session.sliding else { return result.text }
                var state = session
                if commit {
                    state.committed = CoherePipeline.mergeTokenStreams(prefix: state.committed, suffix: result.tokenIds)
                    (state.previewBase, state.previewLast, state.previewOffset) = ([], [], 0)
                } else {
                    if offset == 0 {
                        state.previewBase = []
                    } else if offset != state.previewOffset {
                        // The preview moved on: what the last one gave is now
                        // the text before this one.
                        state.previewBase = CoherePipeline.mergeTokenStreams(
                            prefix: state.previewBase, suffix: state.previewLast)
                    }
                    state.previewOffset = offset
                    state.previewLast = result.tokenIds
                }
                self.live = state
                var tokens = state.committed
                if !commit {
                    let open = CoherePipeline.mergeTokenStreams(prefix: state.previewBase, suffix: state.previewLast)
                    tokens = CoherePipeline.mergeTokenStreams(prefix: tokens, suffix: open)
                }
                return CoherePipeline.convertTokensToText(tokens, vocabulary: cohereModels.vocabulary)
            }
        }
        guard let manager else {
            throw NSError(domain: "SottoASR", code: 1,
                          userInfo: [NSLocalizedDescriptionKey: "ASR has not been initialized"])
        }
        return try waitForAsync {
            // Each window is independent: no predictor state is carried over.
            var state = try TdtDecoderState()
            return try await manager.transcribe(samples, decoderState: &state).text
        }
    }
}

// The C entry points must finish before returning to Rust. The semaphore is
// also the synchronization boundary for the operation's Result storage.
private func waitForAsync<T>(_ operation: @escaping () async throws -> T) throws -> T {
    let semaphore = DispatchSemaphore(value: 0)
    var result: Result<T, Error>?
    Task {
        do { result = .success(try await operation()) }
        catch { result = .failure(error) }
        semaphore.signal()
    }
    semaphore.wait()
    return try result!.get()
}

@_cdecl("sotto_asr_create")
public func createBridge() -> UnsafeMutableRawPointer {
    Unmanaged.passRetained(AsrBridge()).toOpaque()
}

@_cdecl("sotto_asr_destroy")
public func destroyBridge(_ handle: UnsafeMutableRawPointer) {
    Unmanaged<AsrBridge>.fromOpaque(handle).release()
}

private func directoryURL(_ path: UnsafePointer<CChar>) -> URL {
    URL(fileURLWithPath: String(cString: path), isDirectory: true)
}

@_cdecl("sotto_asr_download")
public func downloadSpeechModel(
    _ directory: UnsafePointer<CChar>,
    _ error: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>
) -> Int32 {
    do {
        let url = directoryURL(directory)
        try waitForAsync { try await AsrCache.download(to: url) }
        return 0
    } catch let failure {
        error.pointee = strdup(failure.localizedDescription)
        return -1
    }
}

@_cdecl("sotto_asr_initialize")
public func initializeBridge(
    _ handle: UnsafeMutableRawPointer,
    _ directory: UnsafePointer<CChar>,
    _ error: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>
) -> Int32 {
    do {
        try Unmanaged<AsrBridge>.fromOpaque(handle).takeUnretainedValue()
            .initialize(at: directoryURL(directory))
        return 0
    } catch let failure {
        error.pointee = strdup(failure.localizedDescription)
        return -1
    }
}

@_cdecl("sotto_asr_transcribe")
public func transcribeFile(
    _ handle: UnsafeMutableRawPointer,
    _ path: UnsafePointer<CChar>,
    _ terms: UnsafePointer<CChar>,
    _ text: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>,
    _ candidates: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>,
    _ duration: UnsafeMutablePointer<Double>,
    _ processingTime: UnsafeMutablePointer<Double>,
    _ error: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>
) -> Int32 {
    transcribeFileWithOptions(
        handle, path, terms, nil, nil, text, candidates, duration, processingTime, error
    )
}

@_cdecl("sotto_asr_transcribe_with_options")
public func transcribeFileWithOptions(
    _ handle: UnsafeMutableRawPointer,
    _ path: UnsafePointer<CChar>,
    _ terms: UnsafePointer<CChar>,
    _ language: UnsafePointer<CChar>?,
    _ transcriptMode: UnsafePointer<CChar>?,
    _ text: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>,
    _ candidates: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>,
    _ duration: UnsafeMutablePointer<Double>,
    _ processingTime: UnsafeMutablePointer<Double>,
    _ error: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>
) -> Int32 {
    do {
        let decodedTerms = try JSONDecoder().decode([String].self, from: Data(String(cString: terms).utf8))
        let langString = language.map { String(cString: $0) }
        let modeString = transcriptMode.map { String(cString: $0) }
        let result = try Unmanaged<AsrBridge>.fromOpaque(handle).takeUnretainedValue()
            .transcribe(String(cString: path), terms: decodedTerms, language: langString, transcriptMode: modeString)
        guard let copiedText = strdup(result.0) else {
            throw NSError(domain: NSPOSIXErrorDomain, code: Int(ENOMEM))
        }
        guard let copiedCandidates = strdup(result.3) else {
            free(copiedText)
            throw NSError(domain: NSPOSIXErrorDomain, code: Int(ENOMEM))
        }
        text.pointee = copiedText
        candidates.pointee = copiedCandidates
        duration.pointee = result.1
        processingTime.pointee = result.2
        return 0
    } catch let failure {
        error.pointee = strdup(failure.localizedDescription)
        return -1
    }
}

@_cdecl("sotto_asr_transcribe_samples")
public func transcribeSamples(
    _ handle: UnsafeMutableRawPointer,
    _ samples: UnsafePointer<Float>,
    _ count: Int,
    _ language: UnsafePointer<CChar>?,
    _ transcriptMode: UnsafePointer<CChar>?,
    _ text: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>,
    _ error: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>
) -> Int32 {
    do {
        let result = try Unmanaged<AsrBridge>.fromOpaque(handle).takeUnretainedValue().transcribe(
            samples: Array(UnsafeBufferPointer(start: samples, count: count)),
            language: language.map { String(cString: $0) },
            transcriptMode: transcriptMode.map { String(cString: $0) })
        guard let copied = strdup(result) else {
            throw NSError(domain: NSPOSIXErrorDomain, code: Int(ENOMEM))
        }
        text.pointee = copied
        return 0
    } catch let failure {
        error.pointee = strdup(failure.localizedDescription)
        return -1
    }
}

@_cdecl("sotto_asr_live_begin")
public func beginLiveTranscription(
    _ handle: UnsafeMutableRawPointer,
    _ language: UnsafePointer<CChar>?,
    _ transcriptMode: UnsafePointer<CChar>?,
    _ plan: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>,
    _ error: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>
) -> Int32 {
    do {
        let result = try Unmanaged<AsrBridge>.fromOpaque(handle).takeUnretainedValue().liveBegin(
            language: language.map { String(cString: $0) },
            transcriptMode: transcriptMode.map { String(cString: $0) })
        guard let copied = strdup(result) else {
            throw NSError(domain: NSPOSIXErrorDomain, code: Int(ENOMEM))
        }
        plan.pointee = copied
        return 0
    } catch let failure {
        error.pointee = strdup(failure.localizedDescription)
        return -1
    }
}

@_cdecl("sotto_asr_live_decode")
public func decodeLiveWindow(
    _ handle: UnsafeMutableRawPointer,
    _ session: Int,
    _ samples: UnsafePointer<Float>,
    _ count: Int,
    _ offset: Int,
    _ commit: Bool,
    _ text: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>,
    _ error: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>
) -> Int32 {
    do {
        let window = Array(UnsafeBufferPointer(start: samples, count: count))
        let result = try Unmanaged<AsrBridge>.fromOpaque(handle).takeUnretainedValue()
            .liveDecode(session: session, samples: window, offset: offset, commit: commit)
        guard let copied = strdup(result) else {
            throw NSError(domain: NSPOSIXErrorDomain, code: Int(ENOMEM))
        }
        text.pointee = copied
        return 0
    } catch let failure {
        error.pointee = strdup(failure.localizedDescription)
        return -1
    }
}

/// The quietest point of `samples[from..<to]`, where the batch path of the
/// model cuts a chunk. The caller keeps `from <= to <= count`.
@_cdecl("sotto_asr_live_cut")
public func quietestLiveCut(
    _ samples: UnsafePointer<Float>,
    _ count: Int,
    _ from: Int,
    _ to: Int
) -> Int {
    CoherePipeline.quietestWindowStart(
        Array(UnsafeBufferPointer(start: samples, count: count)),
        from: from, to: to, windowSamples: CohereAsrConfig.pauseEnergyWindowSamples)
}

@_cdecl("sotto_vocabulary_download")
public func downloadVocabulary(
    _ directory: UnsafePointer<CChar>,
    _ fetchModels: Bool,
    _ error: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>
) -> Int32 {
    do {
        try VocabularyModels.download(to: directoryURL(directory), fetchModels: fetchModels)
        return 0
    } catch let failure {
        error.pointee = strdup(failure.localizedDescription)
        return -1
    }
}

@_cdecl("sotto_vocabulary_prepare")
public func prepareVocabulary(_ directory: UnsafePointer<CChar>,
    _ error: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>) -> UnsafeMutableRawPointer? {
    do {
        return Unmanaged.passRetained(try VocabularyModels.prepare(at: directoryURL(directory))).toOpaque()
    } catch let failure {
        error.pointee = strdup(failure.localizedDescription)
        return nil
    }
}

@_cdecl("sotto_vocabulary_destroy")
public func destroyVocabulary(_ handle: UnsafeMutableRawPointer) {
    Unmanaged<VocabularyModels>.fromOpaque(handle).release()
}

@_cdecl("sotto_asr_attach_vocabulary")
public func attachVocabulary(_ handle: UnsafeMutableRawPointer, _ vocabulary: UnsafeMutableRawPointer) {
    Unmanaged<AsrBridge>.fromOpaque(handle).takeUnretainedValue().vocabulary =
        Unmanaged<VocabularyModels>.fromOpaque(vocabulary).takeRetainedValue()
}

@_cdecl("sotto_asr_unload_vocabulary")
public func unloadVocabulary(_ handle: UnsafeMutableRawPointer) {
    Unmanaged<AsrBridge>.fromOpaque(handle).takeUnretainedValue().unloadVocabulary()
}

@_cdecl("sotto_asr_free_string")
public func freeString(_ value: UnsafeMutablePointer<CChar>?) {
    free(value)
}
