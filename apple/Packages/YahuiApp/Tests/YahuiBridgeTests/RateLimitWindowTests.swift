import AppState
import Foundation
import Testing
import YahuiKit
@testable import YahuiBridge

/// A rate-limit window crosses from the library with its dates, its quota group and its period (session readings
/// and account usage share the mapping).
@Suite("Rate-limit windows")
struct RateLimitWindowTests {
    @Test func aWindowKeepsItsGroupAndItsPeriod() {
        let w = LiveClient.window(RateLimitWindowRecord(window: "seven_day", group: "group-a", groupName: "Group A",
                                                        usedPercent: 58.5, resetsAt: "2030-01-01T16:00:00Z", periodS: 604_800,
                                                        observedAt: "2030-01-01T10:00:00Z"))
        #expect(w == RateLimitWindowInfo(window: "seven_day", usedPercent: 58.5, resetsAt: Date(timeIntervalSince1970: 1_893_513_600),
                                         observedAt: Date(timeIntervalSince1970: 1_893_492_000), group: "group-a",
                                         groupName: "Group A", period: 604_800))
        let bare = LiveClient.window(RateLimitWindowRecord(window: "Monthly", group: nil, groupName: nil, usedPercent: nil,
                                                           resetsAt: nil, periodS: nil, observedAt: nil))
        #expect(bare == RateLimitWindowInfo(window: "Monthly", usedPercent: nil), "no group, no period")
    }
}
