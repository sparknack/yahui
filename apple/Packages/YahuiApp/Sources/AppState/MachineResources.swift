import Foundation
import Observation

/// The optional source snapshot. Snake-case keys belong to the wire protocol.
public struct MachineResourceSample: Decodable, Equatable, Sendable {
    public let sampledAtUnixMs: UInt64
    public let sampleAgeMs: UInt64
    public let cpuPercent: Double?
    public let cpuCount: UInt32?
    public let memoryUsedBytes: UInt64?
    public let memoryTotalBytes: UInt64?

    enum CodingKeys: String, CodingKey {
        case sampledAtUnixMs = "sampled_at_unix_ms", sampleAgeMs = "sample_age_ms"
        case cpuPercent = "cpu_percent", cpuCount = "cpu_count"
        case memoryUsedBytes = "memory_used_bytes", memoryTotalBytes = "memory_total_bytes"
    }
    public var cpu: Double? {
        cpuPercent.flatMap { $0.isFinite && (0...100).contains($0) ? $0 : nil }
    }
    public var memoryPercent: Double? {
        guard let used = memoryUsedBytes, let total = memoryTotalBytes, total > 0, used <= total else { return nil }
        return Double(used) / Double(total) * 100
    }
    public var details: String {
        let cpuText = cpu.map { String(format: "%.0f%%", $0) } ?? L10n.t("resources.measuring")
        let cores = cpuCount.map { L10n.t("resources.cores", String($0)) } ?? ""
        let memory: String
        if memoryPercent != nil, let used = memoryUsedBytes, let total = memoryTotalBytes {
            memory = String(format: "%.1f / %.1f GiB", Double(used) / 1_073_741_824, Double(total) / 1_073_741_824)
        } else { memory = L10n.t("resources.unavailable") }
        return "CPU \(cpuText) \(cores)\nMEM \(memory)"
    }
}

/// Kept per visible machine row, so two-second samples do not invalidate the whole sidebar.
@MainActor @Observable public final class MachineResourcesModel {
    public enum Status: Equatable { case waiting, live, unavailable, stale }
    public private(set) var status: Status = .waiting
    public private(set) var sample: MachineResourceSample?
    public private(set) var history: [Double] = []
    public init() {}

    public func reset() {
        sample = nil; history = []; status = .waiting
    }
    public func unavailable() {
        sample = nil; history = []; status = .unavailable
    }
    public func receive(_ next: MachineResourceSample) {
        guard next.sampleAgeMs < 5_000 else {
            sample = nil; history = []; status = .stale; return
        }
        guard next.cpu != nil || next.memoryPercent != nil else { unavailable(); return }
        if sample?.sampledAtUnixMs != next.sampledAtUnixMs {
            if let cpu = next.cpu {
                history.append(cpu)
                if history.count > 16 { history.removeFirst(history.count - 16) }
            } else { history = [] }
        }
        sample = next; status = .live
    }
    /// A structured SwiftUI task owns this loop. Cancellation cannot apply an old machine's reply.
    public func run(client: any ClientAPI, machineId: String) async {
        await poll { try await client.machineResources(machineId: machineId) }
    }

    func poll(read: @Sendable () async throws -> MachineResourceSample?) async {
        reset()
        while !Task.isCancelled {
            var delay: UInt64 = 2_000_000_000
            do {
                let next = try await read()
                guard !Task.isCancelled else { return }
                if let next { receive(next) } else { unavailable() }
                if status != .live { delay = 30_000_000_000 }
            } catch {
                guard !Task.isCancelled else { return }
                unavailable(); delay = 30_000_000_000
            }
            do { try await Task.sleep(nanoseconds: delay) } catch { return }
        }
    }
}
