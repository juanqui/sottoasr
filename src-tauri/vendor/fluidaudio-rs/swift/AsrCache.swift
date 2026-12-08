import CoreML
import FluidAudio
import Foundation

/// Pinned speech model cache without ModelHub's purge-and-redownload load
/// recovery. Downloading and loading are separate steps: the application
/// verifies the files between them, outside the resident engine. CoreML
/// failures preserve every existing artifact and surface to Settings.
enum AsrCache {
    /// The model the application downloads: Cohere Transcribe 2.0 Nano (CoreML q8).
    static let current = Repo.cohereTranscribe2NanoCoreml
    /// The previous default model (v0.12–v0.14): Parakeet Ultra. Never
    /// downloaded again; kept serving until `current` is downloaded and verified.
    static let previous = Repo.parakeetUltra
    /// The earlier default model (pre-v0.12): Parakeet TDT v3. Never
    /// downloaded again; kept serving until `current` is downloaded and verified.
    static let legacy = Repo.parakeetV3

    enum LoadedModel {
        case cohere(CoherePipeline.LoadedModels)
        case parakeet(AsrModels)
    }

    static func isCurrentFolder(_ directory: URL) -> Bool {
        directory.standardizedFileURL.path.hasSuffix("/" + current.folderName)
    }

    static func cohereModelsExist(at directory: URL) -> Bool {
        let fm = FileManager.default
        var isDir: ObjCBool = false

        let encoder = directory.appendingPathComponent(ModelNames.CohereTranscribe.encoderCompiledFile)
        guard fm.fileExists(atPath: encoder.path, isDirectory: &isDir), isDir.boolValue else {
            return false
        }

        isDir = false
        let decoder = directory.appendingPathComponent(ModelNames.CohereTranscribe.decoderCacheExternalV3CompiledFile)
        guard fm.fileExists(atPath: decoder.path, isDirectory: &isDir), isDir.boolValue else {
            return false
        }

        let vocab = directory.appendingPathComponent(ModelNames.CohereTranscribe.vocab)
        guard let attrs = try? fm.attributesOfItem(atPath: vocab.path),
              (attrs[.type] as? FileAttributeType) == .typeRegular,
              let size = attrs[.size] as? NSNumber,
              size.intValue > 0
        else {
            return false
        }
        return true
    }

    /// Fetches missing artifacts of `current` at the pinned revision. Present
    /// files are never replaced, and nothing is loaded or deleted.
    static func download(to directory: URL) async throws {
        // ModelHub writes into the base directory under `current.folderName`
        // ("cohere-transcribe-2.0-nano/q8"), so any other path would verify
        // one folder and download to another.
        guard isCurrentFolder(directory) else {
            throw NSError(domain: "SottoASR", code: 5, userInfo: [NSLocalizedDescriptionKey:
                "The speech model folder must be named \(current.folderName)."])
        }
        let components = current.folderName.split(separator: "/").count
        var base = directory.standardizedFileURL
        for _ in 0..<components {
            base = base.deletingLastPathComponent()
        }
        try await ModelHub.download(current, to: base)
    }

    /// Loads verified local files. Never downloads. The folder path selects
    /// the speech model.
    static func load(at directory: URL) async throws -> LoadedModel {
        if isCurrentFolder(directory) {
            guard cohereModelsExist(at: directory) else {
                throw NSError(domain: "SottoASR", code: 4, userInfo: [NSLocalizedDescriptionKey:
                    "The speech model files are missing. Existing model files were preserved."])
            }
            // Both encoder and decoder stay pinned to `.cpuAndNeuralEngine`
            // (never `.all`, which materializes INT8 weights on GPU).
            let models = try await CoherePipeline.loadModels(
                encoderDir: directory,
                decoderDir: directory,
                vocabDir: directory,
                model: .transcribe2Nano,
                decoderVariant: .v3,
                encoderComputeUnits: .cpuAndNeuralEngine,
                decoderComputeUnits: .cpuAndNeuralEngine
            )
            return .cohere(models)
        }

        let version: AsrModelVersion
        switch directory.lastPathComponent {
        case previous.folderName:
            version = .ultra
        case legacy.folderName:
            version = .v3
        default:
            throw NSError(domain: "SottoASR", code: 5, userInfo: [NSLocalizedDescriptionKey:
                "The speech model folder must be named \(current.folderName), \(previous.folderName), or \(legacy.folderName)."])
        }

        guard AsrModels.modelsExist(at: directory, version: version, encoderPrecision: .int8) else {
            throw NSError(domain: "SottoASR", code: 4, userInfo: [NSLocalizedDescriptionKey:
                "The speech model files are missing. Existing model files were preserved."])
        }
        // The SDK's local loader: CPU preprocessor; CPU/ANE encoder, decoder and
        // joint. Reads bundles directly through CoreML with no cache recovery.
        return .parakeet(try AsrModels.loadLocal(from: directory, version: version))
    }
}
