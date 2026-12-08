import FluidAudio
import Foundation

@main struct AsrCacheProbe {
    static func require(_ value: @autoclosure () throws -> Bool, _ message: String) throws {
        guard try value() else {
            throw NSError(domain: "AsrCacheProbe", code: 1,
                userInfo: [NSLocalizedDescriptionKey: message])
        }
    }

    /// The load must fail, and with the expected reason when one is given.
    static func expectFailure(_ directory: URL, containing text: String? = nil) async throws {
        do { _ = try await AsrCache.load(at: directory) }
        catch {
            if let text {
                try require(error.localizedDescription.contains(text),
                    "Expected a failure containing '\(text)', got: \(error.localizedDescription)")
            }
            return
        }
        throw NSError(domain: "AsrCacheProbe", code: 2,
            userInfo: [NSLocalizedDescriptionKey: "Expected cache load to fail"])
    }

    static func expectThrows(_ message: String, _ operation: () async throws -> Void) async throws {
        do { try await operation() }
        catch { return }
        throw NSError(domain: "AsrCacheProbe", code: 3,
            userInfo: [NSLocalizedDescriptionKey: message])
    }

    static func main() async throws {
        // This is an isolated executable, so the global offline flag cannot
        // race the application's independent vocabulary download.
        ModelHub.offlineMode = true
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("sotto-asr-cache-test-\(UUID().uuidString)")
        let directory = root.appendingPathComponent(AsrCache.current.folderName)
        let previous = root.appendingPathComponent(AsrCache.previous.folderName)
        let legacy = root.appendingPathComponent(AsrCache.legacy.folderName)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let sentinelPath = directory.appendingPathComponent("existing-model-sentinel")
        let sentinel = Data("existing-cache-must-survive".utf8)
        try sentinel.write(to: sentinelPath)

        // Loading never downloads: missing artifacts fail and nothing is deleted.
        try await expectFailure(directory, containing: "missing")
        try require(Data(contentsOf: sentinelPath) == sentinel, "Incomplete cache was deleted")
        // Downloading is a separate step. Offline it fails and keeps the cache.
        try await expectThrows("Offline download succeeded") { try await AsrCache.download(to: directory) }
        try require(Data(contentsOf: sentinelPath) == sentinel, "Failed download deleted cache")
        // The folder names the model. Previous/legacy models load from their own
        // folders but are never downloaded; any other folder is refused.
        try await expectFailure(previous, containing: "missing")
        try await expectFailure(legacy, containing: "missing")
        try await expectFailure(root.appendingPathComponent("other-folder"), containing: "must be named")
        try await expectThrows("Downloaded into the previous model's folder") {
            try await AsrCache.download(to: previous)
        }
        try require(!FileManager.default.fileExists(atPath: previous.path), "A refused download created a folder")

        // Downloads read the pinned commits, never the mutable main branch.
        for repo in [AsrCache.current, Repo.parakeetCtc110m] {
            let url = try ModelRegistry.resolveModel(repo.remotePath, "config.json").absoluteString
            try require(!url.contains("/resolve/main/"), "\(repo.remotePath) downloads from main")
            try require(repo.revision == "main", "The SDK now pins \(repo.remotePath); review the cache before adopting it")
        }
        try require(ModelRegistry.resolveModel(Repo.vad.remotePath, "config.json").absoluteString
            .contains("/resolve/main/"), "Unpinned repositories no longer resolve main")

        let names = [
            ModelNames.CohereTranscribe.encoderCompiledFile,
            ModelNames.CohereTranscribe.decoderCacheExternalV3CompiledFile,
        ]
        for name in names {
            try FileManager.default.createDirectory(at: directory.appendingPathComponent(name), withIntermediateDirectories: false)
        }
        let vocabularyPath = directory.appendingPathComponent(ModelNames.CohereTranscribe.vocab)
        let validVocabulary = Data(#"{"0":"<unk>"}"#.utf8)
        try validVocabulary.write(to: vocabularyPath)
        // All names exist, but CoreML must reject the empty compiled bundle
        // without deleting any cached artifact, even while online.
        ModelHub.offlineMode = false
        try await expectFailure(directory)
        try require(Data(contentsOf: sentinelPath) == sentinel, "CoreML failure deleted cache")
        for name in names {
            try require(FileManager.default.fileExists(atPath: directory.appendingPathComponent(name).path), "CoreML failure deleted a model")
        }
        try require(Data(contentsOf: vocabularyPath) == validVocabulary, "CoreML failure modified vocabulary")

        let invalidVocabulary = Data(#"{bad-json"#.utf8)
        try invalidVocabulary.write(to: vocabularyPath)
        try await expectFailure(directory)
        try require(Data(contentsOf: vocabularyPath) == invalidVocabulary, "Malformed vocabulary was overwritten")
        try require(Data(contentsOf: sentinelPath) == sentinel, "Malformed vocabulary deleted cache")
        print("ASR cache: all cache failure cases and revision checks passed; existing artifacts preserved")
    }
}
