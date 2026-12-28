// hmux-voice: mic capture + on-device speech recognition for hmux dictation.
//
// Protocol (one JSON object per line; see src-tauri/src/voice/protocol.rs):
//   in:  {"cmd":"start","lang":"en-US"} | {"cmd":"stop"} | {"cmd":"cancel"}
//   out: {"t":"text","settled":"…","volatile":"…"}  whole session so far
//        {"t":"level","rms":0.0-1.0}                ~20 Hz while recording
//        {"t":"error","code":"denied|unsupported|engine","msg":"…"}
//        {"t":"ended"}                              after stop/cancel/error
// After stop, the last text line before "ended" has volatile == "".

import AVFoundation
import Foundation
import Speech

// MARK: - Output

let outQueue = DispatchQueue(label: "hmux-voice.out")

func emit(_ obj: [String: Any]) {
    outQueue.async {
        guard let data = try? JSONSerialization.data(withJSONObject: obj),
              let line = String(data: data, encoding: .utf8) else { return }
        FileHandle.standardOutput.write((line + "\n").data(using: .utf8)!)
    }
}

func log(_ s: String) {
    FileHandle.standardError.write(("hmux-voice: " + s + "\n").data(using: .utf8)!)
}

// MARK: - Recognisers

/// One recognition session fed with mic buffers.
protocol Recognizer: AnyObject {
    /// Called with (settled, volatile) whenever the text changes.
    var onText: ((String, String) -> Void)? { get set }
    func feed(_ buffer: AVAudioPCMBuffer)
    /// Ends input and waits for the last results.
    func finish() async
    func cancel()
}

func joinText(_ a: String, _ b: String) -> String {
    let a = a.trimmingCharacters(in: .whitespaces), b = b.trimmingCharacters(in: .whitespaces)
    if a.isEmpty { return b }
    if b.isEmpty { return a }
    return a + " " + b
}

/// macOS 26+: SpeechAnalyzer + SpeechTranscriber (volatile + finalized results).
@available(macOS 26.0, *)
final class AnalyzerRecognizer: Recognizer {
    var onText: ((String, String) -> Void)?
    private let transcriber: SpeechTranscriber
    private let analyzer: SpeechAnalyzer
    private let input: AsyncStream<AnalyzerInput>.Continuation
    private let stream: AsyncStream<AnalyzerInput>
    private let format: AVAudioFormat?
    private var converter: AVAudioConverter?
    private var resultsTask: Task<Void, Never>?
    private var settled = ""
    private var volatile = ""

    static func make(locale: Locale) async throws -> AnalyzerRecognizer {
        guard let loc = await SpeechTranscriber.supportedLocale(equivalentTo: locale) else {
            throw VoiceError.unsupported("no speech model for \(locale.identifier)")
        }
        let t = SpeechTranscriber(locale: loc, transcriptionOptions: [], reportingOptions: [.volatileResults, .fastResults], attributeOptions: [])
        // The model is a system asset shared by all apps; install it if missing.
        if let req = try await AssetInventory.assetInstallationRequest(supporting: [t]) {
            try await req.downloadAndInstall()
        }
        let fmt = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [t])
        return try await AnalyzerRecognizer(transcriber: t, format: fmt)
    }

    private init(transcriber: SpeechTranscriber, format: AVAudioFormat?) async throws {
        self.transcriber = transcriber
        self.format = format
        analyzer = SpeechAnalyzer(modules: [transcriber])
        (stream, input) = AsyncStream<AnalyzerInput>.makeStream()
        resultsTask = Task { [weak self] in
            do {
                for try await r in transcriber.results {
                    guard let self else { return }
                    let text = String(r.text.characters)
                    if r.isFinal {
                        self.settled = joinText(self.settled, text)
                        self.volatile = ""
                    } else {
                        self.volatile = text.trimmingCharacters(in: .whitespaces)
                    }
                    self.onText?(self.settled, self.volatile)
                }
            } catch {
                log("results: \(error)")
            }
        }
        try await analyzer.start(inputSequence: stream)
    }

    func feed(_ buffer: AVAudioPCMBuffer) {
        guard let out = convert(buffer) else { return }
        input.yield(AnalyzerInput(buffer: out))
    }

    private func convert(_ buffer: AVAudioPCMBuffer) -> AVAudioPCMBuffer? {
        guard let format, buffer.format != format else { return buffer }
        if converter == nil || converter?.inputFormat != buffer.format {
            converter = AVAudioConverter(from: buffer.format, to: format)
        }
        guard let converter else { return nil }
        let ratio = format.sampleRate / buffer.format.sampleRate
        let cap = AVAudioFrameCount(Double(buffer.frameLength) * ratio + 16)
        guard let out = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: cap) else { return nil }
        var fed = false
        var err: NSError?
        converter.convert(to: out, error: &err) { _, status in
            if fed { status.pointee = .noDataNow; return nil }
            fed = true
            status.pointee = .haveData
            return buffer
        }
        return err == nil ? out : nil
    }

    func finish() async {
        input.finish()
        do { try await analyzer.finalizeAndFinishThroughEndOfInput() } catch { log("finalize: \(error)") }
        await resultsTask?.value
        if !volatile.isEmpty {
            settled = joinText(settled, volatile)
            volatile = ""
        }
        onText?(settled, "")
    }

    func cancel() {
        input.finish()
        resultsTask?.cancel()
        Task { await analyzer.cancelAndFinishNow() }
    }
}

/// Older macOS: SFSpeechRecognizer, on-device only.
final class LegacyRecognizer: Recognizer {
    var onText: ((String, String) -> Void)?
    private let request = SFSpeechAudioBufferRecognitionRequest()
    private var task: SFSpeechRecognitionTask?
    private var text = ""
    private var done: CheckedContinuation<Void, Never>?
    private var finished = false

    init(locale: Locale) throws {
        guard let r = SFSpeechRecognizer(locale: locale) ?? SFSpeechRecognizer(locale: Locale(identifier: "en-US")),
              r.supportsOnDeviceRecognition else {
            throw VoiceError.unsupported("on-device recognition unavailable")
        }
        request.shouldReportPartialResults = true
        request.requiresOnDeviceRecognition = true
        task = r.recognitionTask(with: request) { [weak self] result, error in
            guard let self else { return }
            if let result {
                self.text = result.bestTranscription.formattedString
                if !result.isFinal { self.onText?("", self.text) }
            }
            if error != nil || result?.isFinal == true { self.complete() }
        }
    }

    private func complete() {
        guard !finished else { return }
        finished = true
        done?.resume()
        done = nil
    }

    func feed(_ buffer: AVAudioPCMBuffer) { request.append(buffer) }

    func finish() async {
        request.endAudio()
        if !finished {
            await withCheckedContinuation { c in
                if finished { c.resume() } else { done = c }
            }
        }
        onText?(text.trimmingCharacters(in: .whitespaces), "")
    }

    func cancel() {
        task?.cancel()
        complete()
    }
}

enum VoiceError: Error {
    case denied(String)
    case unsupported(String)
}

// MARK: - Session

@MainActor
final class Session {
    private let engine = AVAudioEngine()
    private var recognizer: Recognizer?
    private var running = false

    nonisolated init() {}

    /// Bumped by every start and end: a start still awaiting permission or a
    /// model when its session was stopped (or replaced) must not open the mic.
    private var gen = 0

    func start(lang: String) async {
        // A session still running is one the app gave up on: drop it silently.
        if running { teardown() }
        gen += 1
        let my = gen
        running = true
        do {
            try await requestMic()
            guard my == gen else { return }
            let rec = try await makeRecognizer(lang: lang)
            guard my == gen else { rec.cancel(); return }
            rec.onText = { settled, volatile in
                emit(["t": "text", "settled": settled, "volatile": volatile])
            }
            recognizer = rec
            try startAudio(feeding: rec)
        } catch VoiceError.denied(let m) {
            if my == gen { fail("denied", m) }
        } catch VoiceError.unsupported(let m) {
            if my == gen { fail("unsupported", m) }
        } catch {
            if my == gen { fail("engine", "\(error)") }
        }
    }

    private func teardown() {
        stopAudio()
        recognizer?.onText = nil
        recognizer?.cancel()
        recognizer = nil
        running = false
    }

    func stop() async {
        guard running else { return }
        stopAudio()
        await recognizer?.finish()
        end()
    }

    func cancel() {
        guard running else { return }
        stopAudio()
        recognizer?.onText = nil
        recognizer?.cancel()
        end()
    }

    private func fail(_ code: String, _ msg: String) {
        stopAudio()
        recognizer?.cancel()
        emit(["t": "error", "code": code, "msg": msg])
        end()
    }

    private func end() {
        recognizer = nil
        running = false
        gen += 1
        emit(["t": "ended"])
    }

    private func requestMic() async throws {
        switch AVCaptureDevice.authorizationStatus(for: .audio) {
        case .authorized: return
        case .notDetermined:
            if await AVCaptureDevice.requestAccess(for: .audio) { return }
        default: break
        }
        throw VoiceError.denied("microphone access denied")
    }

    private func makeRecognizer(lang: String) async throws -> Recognizer {
        let locale = Locale(identifier: lang)
        if #available(macOS 26.0, *) {
            do {
                return try await AnalyzerRecognizer.make(locale: locale)
            } catch VoiceError.unsupported where lang != "en-US" {
                return try await AnalyzerRecognizer.make(locale: Locale(identifier: "en-US"))
            }
        }
        let status: SFSpeechRecognizerAuthorizationStatus = await withCheckedContinuation { c in
            SFSpeechRecognizer.requestAuthorization { c.resume(returning: $0) }
        }
        guard status == .authorized else { throw VoiceError.denied("speech recognition denied") }
        return try LegacyRecognizer(locale: locale)
    }

    private func startAudio(feeding rec: Recognizer) throws {
        let node = engine.inputNode
        let fmt = node.outputFormat(forBus: 0)
        node.removeTap(onBus: 0)
        node.installTap(onBus: 0, bufferSize: 1024, format: fmt) { buffer, _ in
            rec.feed(buffer)
            Session.reportLevel(buffer)
        }
        engine.prepare()
        try engine.start()
    }

    private func stopAudio() {
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
    }

    nonisolated(unsafe) private static var lastLevelAt = Date.distantPast

    /// RMS of the first channel, scaled to 0–1, at most 20 times a second.
    nonisolated private static func reportLevel(_ buffer: AVAudioPCMBuffer) {
        let now = Date()
        guard now.timeIntervalSince(lastLevelAt) >= 0.05, let ch = buffer.floatChannelData?[0] else { return }
        lastLevelAt = now
        let n = Int(buffer.frameLength)
        guard n > 0 else { return }
        var sum: Float = 0
        for i in 0..<n { sum += ch[i] * ch[i] }
        let rms = (sum / Float(n)).squareRoot()
        emit(["t": "level", "rms": min(1, Double(rms) * 8)])
    }
}

// MARK: - Main

let session = Session()

Thread.detachNewThread {
    while let line = readLine() {
        guard let data = line.data(using: .utf8),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let cmd = obj["cmd"] as? String else { continue }
        let lang = (obj["lang"] as? String) ?? "en-US"
        Task { @MainActor in
            switch cmd {
            case "start": await session.start(lang: lang)
            case "stop": await session.stop()
            case "cancel": session.cancel()
            default: break
            }
        }
    }
    // stdin closed: the app quit.
    exit(0)
}

dispatchMain()
