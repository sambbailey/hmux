// swift-tools-version:5.10
// hmux-voice: the dictation sidecar bundled with hmux on macOS. Speaks the
// JSONL protocol in src-tauri/src/voice/protocol.rs on stdin/stdout.
import PackageDescription

let package = Package(
    name: "hmux-voice",
    platforms: [.macOS(.v13)],
    targets: [
        .executableTarget(name: "hmux-voice", path: "Sources/hmux-voice")
    ]
)
