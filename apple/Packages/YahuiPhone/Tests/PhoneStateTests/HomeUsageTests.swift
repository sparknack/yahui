import AppState
import CoreGraphics
import Foundation
import Testing
@testable import PhoneState

/// The iPad sidebar foot's usage row: the meters it is given (`HomeUsage.meters`) and its widths (`HomeUsageRow`).
@Suite struct HomeUsageTests {
    let now = Date(timeIntervalSinceReferenceDate: 800_000_000)
    func name(_ id: String) -> String { id == "m1" ? "studio" : "build-box" }

    /// The meters are the providers the Mac's footer meters show (only while all is well, at most three), each with its
    /// two shortest windows, the shorter on top, and its figure: the window nearest its limit that has not reset.
    @Test func theMetersAndTheirFigures() {
        let claude = ProviderUsageInfo(machineId: "m1", agentKind: "claude", windows: [
            RateLimitWindowInfo(window: "seven_day", usedPercent: 63, resetsAt: now.addingTimeInterval(86_400), period: 604_800),
            RateLimitWindowInfo(window: "five_hour", usedPercent: 42, resetsAt: now.addingTimeInterval(3_600), period: 18_000),
            RateLimitWindowInfo(window: "1440m", usedPercent: 10)])
        let codex = ProviderUsageInfo(machineId: "m1", agentKind: "codex", windows: [
            RateLimitWindowInfo(window: "300m", usedPercent: 86, resetsAt: now.addingTimeInterval(-10)),
            RateLimitWindowInfo(window: "10080m", usedPercent: 31, resetsAt: now.addingTimeInterval(86_400))])
        let meters = HomeUsage.meters([claude, codex], slot: .meters, now: now, machineName: name)
        #expect(meters.map(\.kind) == ["claude", "codex"])
        #expect(meters.map(\.title) == ["Claude", "Codex"])
        #expect(meters[0].bars.map(\.window) == ["five_hour", "1440m"], "the two shortest windows, the shorter on top")
        #expect(meters[0].figure == 42 && meters[0].level == .normal && meters[0].bars[0].elapsed != nil)
        #expect(meters[1].bars[0].reset && meters[1].bars[0].elapsed == nil, "a window whose reset passed reads empty, no mark")
        #expect(meters[1].figure == 31, "the figure: the window nearest its limit that has not reset")
        #expect(meters[0].spoken == "Claude, 42%" && meters[1].spoken == "Codex, 31%", "VoiceOver: the name and the figure")
        for slot in [UsageSlot.ring, .hidden] {
            #expect(HomeUsage.meters([claude], slot: slot, now: now, machineName: name).isEmpty, "\(slot): no meters")
        }
        let four = (0..<4).map { ProviderUsageInfo(machineId: "m\($0)", agentKind: "k\($0)", windows: []) }
        #expect(HomeUsage.meters(four, slot: .meters, now: now, machineName: name).count == 3, "at most three")
    }

    /// A meter's number is the Mac's: none below 80 %, from 80 % the figure (in its level's colour); two meters of one
    /// agent are named by their machines.
    @Test func theNumberFromEightyPercent() {
        func meter(_ used: Double) -> HomeUsageMeter? {
            let p = ProviderUsageInfo(machineId: "m1", agentKind: "codex", windows: [RateLimitWindowInfo(window: "300m", usedPercent: used)])
            return HomeUsage.meters([p], slot: .meters, now: now, machineName: name).first
        }
        #expect(meter(79.9)?.number == nil && meter(79.9)?.level == .normal)
        #expect(meter(80)?.number == "80%" && meter(80)?.level == .attention)
        #expect(meter(86)?.number == "86%")
        #expect(meter(100)?.number == "100%" && meter(100)?.level == .danger)
        let a = ProviderUsageInfo(machineId: "m1", agentKind: "codex", windows: [RateLimitWindowInfo(window: "300m", usedPercent: 1)])
        let b = ProviderUsageInfo(machineId: "m2", agentKind: "codex", windows: [RateLimitWindowInfo(window: "300m", usedPercent: 2)])
        #expect(HomeUsage.meters([a, b], slot: .meters, now: now, machineName: name).map(\.title) == ["Codex on studio", "Codex on build-box"])
    }

    /// The numbers show only while the room holds one in every meter at the bars' least width: decided by the room and
    /// the number of meters, never by the values. A meter is at most its bars' greatest width (with its number column).
    @Test func theNumbersByTheRoom() {
        let mark: CGFloat = 20, number: CGFloat = 34
        // One meter at the least: 20 + 5 + 28 + 5 + 34.
        #expect(HomeUsageRow.needed(meters: 1, mark: mark, numberWidth: number) == 92)
        #expect(HomeUsageRow.needed(meters: 2, mark: mark, numberWidth: number) == 192)
        #expect(HomeUsageRow.needed(meters: 0, mark: mark, numberWidth: number) == 0)
        #expect(HomeUsageRow.numbers(width: 192, meters: 2, mark: mark, numberWidth: number))
        #expect(!HomeUsageRow.numbers(width: 191, meters: 2, mark: mark, numberWidth: number))
        #expect(!HomeUsageRow.numbers(width: 188, meters: 3, mark: mark, numberWidth: number), "two or three meters in the card's room: none")
        #expect(!HomeUsageRow.numbers(width: 188, meters: 2, mark: mark, numberWidth: number))
        #expect(HomeUsageRow.numbers(width: 188, meters: 1, mark: mark, numberWidth: number), "one meter: its number")
        #expect(!HomeUsageRow.numbers(width: 400, meters: 0, mark: mark, numberWidth: number))
        #expect(!HomeUsageRow.numbers(width: 400, meters: 1, mark: mark, numberWidth: 0), "the number not measured yet")
        // The bars at their greatest: 20 + 5 + 56 + 5 + 34, and without a number 20 + 5 + 56.
        #expect(HomeUsageRow.greatest(mark: mark, numberWidth: number) == 120)
        #expect(HomeUsageRow.greatest(mark: mark, numberWidth: nil) == 81)
        #expect(HomeUsageRow.least(mark: mark, numberWidth: nil) == 53)
    }
}
