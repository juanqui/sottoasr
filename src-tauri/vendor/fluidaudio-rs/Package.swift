// swift-tools-version:5.10
import PackageDescription

let package = Package(
    name: "FluidAudioBridge",
    platforms: [.macOS(.v14)],
    products: [.library(name: "FluidAudioBridge", type: .static, targets: ["FluidAudioBridge"])],
    dependencies: [
        // Pinned to FluidAudio commit merging PR #1234 (Cohere Transcribe 2.0 Nano CoreML).
        .package(url: "https://github.com/FluidInference/FluidAudio.git", revision: "5ce731476a5e815c42635ea79e58bf37642fcb5c")
    ],
    targets: [.target(
        name: "FluidAudioBridge",
        dependencies: [.product(name: "FluidAudio", package: "FluidAudio")],
        path: "swift"
    )]
)
