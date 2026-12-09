import Foundation
import Testing
@testable import AppState

// Shared logic the iPhone app introduced (pairing text, the pane map and the
// tab capsule geometry); AppState, so it runs on Linux too.

private let invite = #"{"gateway_id":"g1","addresses":["127.0.0.1:7443"],"cert_sha256":"ab","device_id":"d1","device_key":"SECRET","permission":"control"}"#
private let reader = #"{"gateway_id":"g2","addresses":["10.0.0.2:7443"],"cert_sha256":"cd","device_id":"d2","device_key":"SECRET2","permission":"read"}"#

@Suite struct PairingTests {
    @Test func acceptsObjectArrayAndLines() throws {
        #expect(try Pairing.summaries(invite).map(\.gatewayId) == ["g1"])
        #expect(try Pairing.summaries("[\(invite),\(reader)]").map(\.readOnly) == [false, true])
        #expect(try Pairing.summaries("\(invite)\n\n\(reader)\n").count == 2)
    }

    @Test func refusesWithWords() {
        #expect(throws: PairingError.empty) { try Pairing.summaries("  \n") }
        #expect(throws: PairingError.notJSON) { try Pairing.summaries("hello") }
        #expect(throws: PairingError.missing("device key")) { try Pairing.summaries(#"{"gateway_id":"g","addresses":["a:1"],"cert_sha256":"x","device_id":"d"}"#) }
        #expect(throws: PairingError.missing("address")) { try Pairing.summaries(#"{"gateway_id":"g","addresses":[],"cert_sha256":"x","device_id":"d","device_key":"k"}"#) }
    }

    /// The relay a hub sent after pairing is kept (merging and re-saving do not drop it), and a machine
    /// hub reached only through the relay (no direct address) is a valid record.
    @Test func keepsTheRelayAndRelayOnlyRecords() throws {
        let relayed = #"{"gateway_id":"g1","addresses":["127.0.0.1:7443"],"cert_sha256":"ab","device_id":"d1","device_key":"SECRET","permission":"control","relay":{"u":"https://r.example","t":"tok","i":"r1"}}"#
        let relayOnly = #"{"gateway_id":"g3","addresses":[],"cert_sha256":"ef","device_id":"d1","device_key":"SECRET","permission":"control","manager":"g1","relay":{"u":"https://r.example","t":"tok","i":"r3"}}"#
        let all = try Pairing.merged(existing: try Pairing.merged(existing: relayed, adding: reader), adding: relayOnly)
        #expect(try Pairing.summaries(all).count == 3)
        #expect(Pairing.relayURL(all, gatewayId: "g1") == "https://r.example")
        #expect(Pairing.relayURL(all, gatewayId: "g3") == "https://r.example")
        #expect(Pairing.relayURL(all, gatewayId: "g2") == nil)
        #expect(throws: PairingError.missing("address")) {
            try Pairing.summaries(relayOnly.replacingOccurrences(of: #","relay":{"u":"https://r.example","t":"tok","i":"r3"}"#, with: ""))
        }
    }

    @Test func mergesOneInvitePerHubAndDevice() throws {
        let a = try Pairing.merged(existing: nil, adding: invite)
        let b = try Pairing.merged(existing: a, adding: reader)
        #expect(try Pairing.summaries(b).map(\.gatewayId) == ["g1", "g2"])
        // A new invite for the same device replaces the old one.
        let again = invite.replacingOccurrences(of: "SECRET", with: "NEWER")
        let c = try Pairing.merged(existing: b, adding: again)
        #expect(try Pairing.summaries(c).count == 2)
        #expect(c.contains("NEWER") && !c.contains("\"SECRET\""))
        #expect(Pairing.removing(gatewayId: "g2", from: c).map { (try? Pairing.summaries($0))?.count } == 1)
        #expect(Pairing.removing(gatewayId: "g1", from: a) == nil)
    }

    @Test func forgettingAMacDropsTheMachineHubsItsDirectoryGave() throws {
        let machine = #"{"gateway_id":"g3","addresses":["10.0.0.3:7443"],"cert_sha256":"ef","device_id":"d1","device_key":"SECRET","permission":"control","manager":"g1"}"#
        let all = try Pairing.merged(existing: try Pairing.merged(existing: invite, adding: reader), adding: machine)
        let rest = try #require(Pairing.removing(gatewayId: "g1", from: all))
        #expect(try Pairing.summaries(rest).map(\.gatewayId) == ["g2"])
        // Forgetting another Mac keeps it.
        let other = try #require(Pairing.removing(gatewayId: "g2", from: all))
        #expect(try Pairing.summaries(other).map(\.gatewayId) == ["g1", "g3"])
    }

    @Test func summariesNeverCarryTheKey() throws {
        let s = try Pairing.summaries(invite)[0]
        #expect(!"\(s)".contains("SECRET"))
    }
}

@Suite struct PaneMapTests {
    let three: LayoutTree = .split(.horizontal, ratio: 0.6, first: .pane("a"),
                                   second: .split(.vertical, ratio: 0.5, first: .pane("b"), second: .pane("c")))

    @Test func rectsFollowTheSplitTree() {
        let r = Dictionary(uniqueKeysWithValues: PaneMap.rects(three, paneIds: ["a", "b", "c"], gap: 0))
        #expect(abs(r["a"]!.w - 0.6) < 1e-9 && r["a"]!.h == 1)
        #expect(abs(r["b"]!.x - 0.6) < 1e-9 && abs(r["b"]!.h - 0.5) < 1e-9)
        #expect(abs(r["c"]!.y - 0.5) < 1e-9)
    }

    @Test func gapsSeparatePanes() {
        let r = Dictionary(uniqueKeysWithValues: PaneMap.rects(three, paneIds: ["a", "b", "c"], gap: 0.04))
        #expect(r["b"]!.x > r["a"]!.x + r["a"]!.w)
        #expect(r["c"]!.y > r["b"]!.y + r["b"]!.h)
    }

    @Test func neighboursByRealGeometry() {
        let rects = PaneMap.rects(three, paneIds: ["a", "b", "c"])
        #expect(PaneMap.neighbour(of: "a", .right, in: rects) == "b")
        #expect(PaneMap.neighbour(of: "b", .down, in: rects) == "c")
        #expect(PaneMap.neighbour(of: "c", .up, in: rects) == "b")
        #expect(PaneMap.neighbour(of: "c", .left, in: rects) == "a")
        #expect(PaneMap.neighbour(of: "a", .left, in: rects) == nil)
        #expect(PaneMap.neighbour(of: "b", .up, in: rects) == nil)
    }

    @Test func withoutLayoutPanesSitSideBySide() {
        let r = PaneMap.rects(nil, paneIds: ["a", "b"])
        #expect(r.map(\.0) == ["a", "b"])
        #expect(PaneMap.neighbour(of: "a", .right, in: r) == "b")
    }

    @Test func dragDirection() {
        #expect(PaneMap.direction(dx: 5, dy: 3) == nil)
        #expect(PaneMap.direction(dx: 40, dy: 10) == .right)
        #expect(PaneMap.direction(dx: -4, dy: -30) == .up)
    }

    @Test func tabCapsuleSwipes() {
        let tabs = ["t1", "t2", "t3"]
        #expect(TabCarousel.neighbours(of: "t1", in: tabs) == (nil, "t2"))
        #expect(TabCarousel.neighbours(of: "t2", in: tabs) == ("t1", "t3"))
        #expect(TabCarousel.target(of: "t2", in: tabs, dx: -150, width: 300) == "t3")
        #expect(TabCarousel.target(of: "t2", in: tabs, dx: 150, width: 300) == "t1")
        // Short of a third: springs back; a quick flick counts.
        #expect(TabCarousel.target(of: "t2", in: tabs, dx: -60, width: 300) == nil)
        #expect(TabCarousel.target(of: "t2", in: tabs, dx: -60, width: 300, velocity: -900) == "t3")
        #expect(TabCarousel.target(of: "t3", in: tabs, dx: -200, width: 300) == nil)
    }
}

/// The tab pager's settle decision, edges and spring (iPhone: drag the tab capsule).
struct TabSwipeTests {
    let w = 400.0

    func settle(_ dx: Double, _ v: Double, prev: Bool = true, next: Bool = true) -> TabSwipe.Settle {
        TabSwipe.settle(offset: dx, velocity: v, width: w, hasPrevious: prev, hasNext: next)
    }

    @Test func settlesByDistance() {
        #expect(settle(-210, 0) == .next)
        #expect(settle(210, 0) == .previous)
        #expect(settle(-190, 0) == .stay, "short of half: back")
        #expect(settle(190, 0) == .stay)
    }

    @Test func settlesByVelocity() {
        // A flick: short but fast, in the drag's direction.
        #expect(settle(-40, -900) == .next)
        #expect(settle(40, 900) == .previous)
        // The velocity's projection carries a medium drag over half.
        #expect(settle(-150, -300) == .next)
        // Slow and short: back.
        #expect(settle(-40, -100) == .stay)
        // A tiny touch with a jitter is no flick.
        #expect(settle(-2, -900) == .stay)
    }

    @Test func aDragThatCameBackStays() {
        // Dragged far, then back toward the start and released moving back.
        #expect(settle(-180, 700) == .stay)
        #expect(settle(150, -800) == .stay)
        // Still past half after the projection: it goes.
        #expect(settle(-380, 300) == .next)
    }

    @Test func edgesWithoutANeighbourStay() {
        #expect(settle(300, 2000, prev: false) == .stay, "first tab, dragged outward")
        #expect(settle(-300, -2000, next: false) == .stay, "last tab, dragged outward")
        #expect(settle(-300, -2000, prev: false) == .next, "first tab, dragged inward")
        #expect(TabSwipe.target(.next, width: w) == -w)
        #expect(TabSwipe.target(.previous, width: w) == w)
        #expect(TabSwipe.target(.stay, width: w) == 0)
    }

    @Test func rubberBandsAtTheEdges() {
        // Free toward a neighbour.
        #expect(TabSwipe.displayed(-150, width: w, hasPrevious: true, hasNext: true) == -150)
        // Resisted toward an edge: less than the finger, never a page.
        let r = TabSwipe.displayed(150, width: w, hasPrevious: false, hasNext: true)
        #expect(r > 0 && r < 100)
        #expect(TabSwipe.displayed(5000, width: w, hasPrevious: false, hasNext: true) < w)
        // Beyond one page it resists too.
        let far = TabSwipe.displayed(-600, width: w, hasPrevious: true, hasNext: true)
        #expect(far < -w && far > -600)
        // A touch catching it takes it where it is: raw ∘ displayed = identity.
        for x in [-700.0, -300, -20, 0, 20, 180, 600] {
            for (p, n) in [(true, true), (false, true), (true, false)] {
                let d = TabSwipe.displayed(x, width: w, hasPrevious: p, hasNext: n)
                let back = TabSwipe.raw(d, width: w, hasPrevious: p, hasNext: n)
                #expect(abs(back - x) < 0.01, "x \(x) prev \(p) next \(n): \(back)")
            }
        }
    }

    @Test func springArrivesWithoutOvershootingFar() {
        var x = -120.0, v = -800.0
        var t = 0.0, minX = 0.0
        while !TabSwipe.arrived(x: x, v: v, target: -w) && t < 3 {
            (x, v) = TabSwipe.spring(x: x, v: v, target: -w, dt: 1.0 / 60)
            minX = min(minX, x)
            t += 1.0 / 60
        }
        #expect(TabSwipe.arrived(x: x, v: v, target: -w))
        #expect(t < 1.2, "settles in about a second at most: \(t)")
        #expect(minX > -w - 20, "a small overshoot at most: \(minX)")
        // Interrupted half way and released back: it returns to 0.
        var y = -200.0, u = -300.0
        for _ in 0..<120 { (y, u) = TabSwipe.spring(x: y, v: u, target: 0, dt: 1.0 / 60) }
        #expect(TabSwipe.arrived(x: y, v: u, target: 0))
    }

    @Test func capsuleMovesInLockstep() {
        #expect(TabSwipe.capsuleOffset(pageOffset: -w, pageWidth: w, pitch: 250) == -250)
        #expect(TabSwipe.capsuleOffset(pageOffset: -w / 2, pageWidth: w, pitch: 250) == -125)
        #expect(TabSwipe.capsuleOffset(pageOffset: 10, pageWidth: 0, pitch: 250) == 0)
    }
}
