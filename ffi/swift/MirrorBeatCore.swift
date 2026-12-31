import Foundation
import MirrorBeatCore

public enum MirrorBeatCoreError: Error, LocalizedError, Sendable {
    case invalidInput(String)
    case internalError(String)

    public var errorDescription: String? {
        switch self {
        case .invalidInput(let message), .internalError(let message):
            return message
        }
    }
}

public struct BeatAnalysis: Sendable, Equatable {
    public let bpm: Double
    public let duration: Double
    public let beats: [Double]
}

public struct PlanSpan: Sendable, Equatable {
    public let start: Double
    public let end: Double

    public init(start: Double, end: Double) {
        self.start = start
        self.end = end
    }
}

public struct SchedulePlan: Sendable, Equatable {
    public let spans: [PlanSpan]
    public let notice: String?
}

public enum SamplingMode: UInt8, Sendable, Equatable {
    case original = 0
    case area = 1
    case lanczos4 = 2
}

public struct SubjectCircle: Sendable, Equatable {
    public let x: Double
    public let y: Double
    public let radius: Double

    public init(x: Double, y: Double, radius: Double) {
        self.x = x
        self.y = y
        self.radius = radius
    }
}

public struct SubjectPlacement: Sendable, Equatable {
    public let width: UInt32
    public let height: UInt32
    public let x: Int64
    public let y: Int64
    public let sampling: SamplingMode
}

public struct DetectedSubject: Sendable, Equatable {
    public let circle: SubjectCircle
    public let confidence: Double

    public init(circle: SubjectCircle, confidence: Double) {
        self.circle = circle
        self.confidence = confidence
    }
}

public enum MirrorBeatEngine {
    /// 與 Rust 核心一致的拍點偵測取樣率（單聲道 f32）。
    public static let sampleRate: Double = 22_050

    public static var version: String {
        guard let pointer = mb_core_version() else { return "unknown" }
        return String(cString: pointer)
    }

    /// 分析方法的版本與儲存時不同，就應重新分析拍點。
    public static var beatsVersion: UInt32 { mb_beats_version() }

    public static func analyzeBeats(
        samples: [Float],
        bpmOverride: Double? = nil
    ) throws -> BeatAnalysis {
        var raw = MbBeatsResult()
        defer { mb_free_beats_result(&raw) }

        let status = samples.withUnsafeBufferPointer { buffer in
            mb_analyze_beats(
                buffer.baseAddress,
                buffer.count,
                bpmOverride != nil,
                bpmOverride ?? 0,
                &raw
            )
        }
        try throwIfFailed(status: status, errorPointer: raw.error)

        let beats: [Double]
        if let pointer = raw.beats, raw.len > 0 {
            beats = Array(UnsafeBufferPointer(start: pointer, count: raw.len))
        } else {
            beats = []
        }
        return BeatAnalysis(bpm: raw.bpm, duration: raw.duration, beats: beats)
    }

    public static func planBeats(
        duration: Double,
        photos: Int,
        beatsPerPhoto: UInt32,
        holds: [UInt32] = [],
        fillAudio: Bool = false,
        beats: [Double],
        offset: Int = 0,
        fit: Bool = false
    ) throws -> SchedulePlan {
        var raw = MbPlanResult()
        defer { mb_free_plan_result(&raw) }

        let status = holds.withUnsafeBufferPointer { holdsBuffer in
            beats.withUnsafeBufferPointer { beatsBuffer in
                mb_plan_beats(
                    duration,
                    photos,
                    beatsPerPhoto,
                    holdsBuffer.baseAddress,
                    holdsBuffer.count,
                    fillAudio,
                    beatsBuffer.baseAddress,
                    beatsBuffer.count,
                    offset,
                    fit,
                    &raw
                )
            }
        }
        return try decodePlan(status: status, raw: raw)
    }

    public static func planUniform(
        duration: Double,
        photos: Int,
        beatsPerPhoto: UInt32,
        holds: [UInt32] = [],
        fillAudio: Bool = false,
        bpm: Double? = nil,
        step: Double? = nil,
        offsetSeconds: Double = 0
    ) throws -> SchedulePlan {
        var raw = MbPlanResult()
        defer { mb_free_plan_result(&raw) }

        let status = holds.withUnsafeBufferPointer { holdsBuffer in
            mb_plan_uniform(
                duration,
                photos,
                beatsPerPhoto,
                holdsBuffer.baseAddress,
                holdsBuffer.count,
                fillAudio,
                bpm != nil,
                bpm ?? 0,
                step != nil,
                step ?? 0,
                offsetSeconds,
                &raw
            )
        }
        return try decodePlan(status: status, raw: raw)
    }

    public static func computePlacement(
        sourceWidth: UInt32,
        sourceHeight: UInt32,
        canvasWidth: UInt32,
        canvasHeight: UInt32,
        subject: SubjectCircle,
        target: SubjectCircle? = nil
    ) throws -> SubjectPlacement {
        var raw = MbPlacementResult()
        defer { mb_free_placement_result(&raw) }

        let status = mb_compute_placement(
            sourceWidth,
            sourceHeight,
            canvasWidth,
            canvasHeight,
            subject.x,
            subject.y,
            subject.radius,
            target != nil,
            target?.x ?? 0,
            target?.y ?? 0,
            target?.radius ?? 0,
            &raw
        )
        try throwIfFailed(status: status, errorPointer: raw.error)
        return SubjectPlacement(
            width: raw.width,
            height: raw.height,
            x: raw.x,
            y: raw.y,
            sampling: SamplingMode(rawValue: raw.sampling) ?? .original
        )
    }

    public static func detectCircle(
        rgba: [UInt8],
        width: UInt32,
        height: UInt32
    ) throws -> DetectedSubject? {
        try rgba.withUnsafeBufferPointer { buffer in
            try detectCircle(rgba: buffer, width: width, height: height)
        }
    }

    public static func detectCircle(
        rgba: Data,
        width: UInt32,
        height: UInt32
    ) throws -> DetectedSubject? {
        try rgba.withUnsafeBytes { rawBuffer in
            let bytes = rawBuffer.bindMemory(to: UInt8.self)
            return try detectCircle(rgba: bytes, width: width, height: height)
        }
    }

    public static func detectCircle(
        rgba: UnsafeBufferPointer<UInt8>,
        width: UInt32,
        height: UInt32
    ) throws -> DetectedSubject? {
        var raw = MbDetectResult()
        defer { mb_free_detect_result(&raw) }

        let status = mb_detect_circle(
            rgba.baseAddress,
            rgba.count,
            width,
            height,
            &raw
        )
        try throwIfFailed(status: status, errorPointer: raw.error)
        guard raw.found else { return nil }
        return DetectedSubject(
            circle: SubjectCircle(x: raw.x, y: raw.y, radius: raw.radius),
            confidence: raw.confidence
        )
    }

    private static func decodePlan(status: Int32, raw: MbPlanResult) throws -> SchedulePlan {
        try throwIfFailed(status: status, errorPointer: raw.error)
        let spans: [PlanSpan]
        if let pointer = raw.spans, raw.len > 0 {
            spans = UnsafeBufferPointer(start: pointer, count: raw.len).map {
                PlanSpan(start: $0.start, end: $0.end)
            }
        } else {
            spans = []
        }
        let notice = raw.notice.map { String(cString: $0) }
        return SchedulePlan(spans: spans, notice: notice)
    }

    private static func throwIfFailed(
        status: Int32,
        errorPointer: UnsafePointer<CChar>?
    ) throws {
        guard status != MB_OK else { return }
        let message = errorPointer.map { String(cString: $0) } ?? "未知錯誤 (\(status))"
        if status == MB_ERR_PANIC {
            throw MirrorBeatCoreError.internalError(message)
        }
        throw MirrorBeatCoreError.invalidInput(message)
    }
}
