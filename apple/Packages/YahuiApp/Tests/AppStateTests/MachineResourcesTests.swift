import Foundation
import Testing
@testable import AppState

@MainActor @Suite struct MachineResourcesTests {
    func sample(_ id: UInt64 = 1, cpu: Double? = 25, age: UInt64 = 0,
                used: UInt64? = 8_589_934_592, total: UInt64? = 17_179_869_184) -> MachineResourceSample {
        MachineResourceSample(sampledAtUnixMs: id, sampleAgeMs: age, cpuPercent: cpu,
                              cpuCount: 8, memoryUsedBytes: used, memoryTotalBytes: total)
    }
    @Test func unknownCPUDoesNotBecomeZeroAndMemoryRemainsVisible() {
        let m = MachineResourcesModel()
        m.receive(sample(cpu: nil))
        #expect(m.status == .live)
        #expect(m.history.isEmpty)
        #expect(m.sample?.cpu == nil)
        #expect(m.sample?.memoryPercent == 50)
        #expect(m.sample?.details.contains("8.0 / 16.0 GiB") == true)
    }
    @Test func boundedHistoryDeduplicatesCachedSamples() {
        let m = MachineResourcesModel()
        for id in 1...20 { m.receive(sample(UInt64(id), cpu: Double(id))) }
        m.receive(sample(20, cpu: 20, age: 1_000))
        #expect(m.history == Array(5...20).map(Double.init))
        m.receive(sample(21, cpu: nil))
        #expect(m.history.isEmpty)
    }
    @Test func failedStaleAndResetReadingsNeverLookLive() {
        let m = MachineResourcesModel()
        m.receive(sample()); m.unavailable()
        #expect(m.sample == nil && m.history.isEmpty && m.status == .unavailable)
        m.receive(sample(2, age: 5_000))
        #expect(m.status == .stale && m.sample == nil)
        m.receive(sample(3)); m.reset()
        #expect(m.status == .waiting && m.history.isEmpty && m.sample == nil)
    }
    @Test func malformedNumbersAreNotDrawnAsValidGauges() {
        #expect(sample(cpu: .nan).cpu == nil)
        #expect(sample(cpu: 101).cpu == nil)
        #expect(sample(used: 10, total: 0).memoryPercent == nil)
        #expect(sample(used: 11, total: 10).memoryPercent == nil)
        let m = MachineResourcesModel()
        m.receive(sample(cpu: nil, used: nil, total: nil))
        #expect(m.status == .unavailable)
    }
    @Test func protocolJSONDecodesNullAndBytes() throws {
        let json = #"{"sampled_at_unix_ms":1,"sample_age_ms":0,"cpu_percent":null,"cpu_count":8,"memory_used_bytes":4,"memory_total_bytes":16}"#
        let s = try JSONDecoder().decode(MachineResourceSample.self, from: Data(json.utf8))
        #expect(s.cpu == nil && s.cpuCount == 8 && s.memoryPercent == 25)
    }
    @Test func cancelledPollCannotApplyItsLateReply() async {
        let m = MachineResourcesModel()
        let value = sample()
        let task = Task {
            await m.poll {
                // Simulate a transport that returns its reply even after cancellation.
                try? await Task.sleep(nanoseconds: 60_000_000_000)
                return value
            }
        }
        await Task.yield()
        task.cancel()
        await task.value
        #expect(m.sample == nil && m.history.isEmpty)
    }

    @Test func resourcePreferenceDefaultsOffAndPersistsWithoutChangingOtherSettings() {
        let storage = MemoryStorage()
        storage.set(Data(#"{"showAgentStatus":false}"#.utf8), forKey: PreferenceKey.appearance)
        let preferences = AppPreferences(storage: storage)
        #expect(!preferences.showMachineResources)
        preferences.showMachineResources = true
        let restored = AppPreferences(storage: storage)
        #expect(restored.showMachineResources && !restored.showAgentStatus)
        restored.showMachineResources = false
        #expect(!AppPreferences(storage: storage).showMachineResources)
    }

}
