#if os(macOS)
import AppKit
import CoreGraphics
import Foundation
import Testing
@testable import ChatHost
import ZeroKitCore
import ZeroKitMac

/// A row opened or closed by a click on its header (the turn's changes card, a fold of work) keeps that header where
/// it is on screen in every frame, at the conversation's end as in its middle: the row grows or shrinks under it by
/// the rows' curve (`ZeroKitRowGrowth`), and so does a late read that changes its height.
@Suite("ZeroKit expansion motion", .serialized)
@MainActor
struct ZeroKitExpandMotionTests {
    typealias Fixture = ZeroKitTurnChangesTests.Fixture

    /// The conversation with the card's and the fold's runs read (each opened once and closed), the card at `place`:
    /// "end" (the view at the conversation's end, following it) or "middle" (the card's top 300 pt down the view).
    static func fixture(_ place: String) async throws -> Fixture {
        let f = try Fixture(turnId: "t1", before: 30, after: place == "end" ? 0 : 30, height: 700)
        for hit in ["chg:t1", "work:w:e1"] {
            f.click(hit)
            await f.readsSettled("the runs of \(hit)")
            try f.settle()
            f.click(hit)
            try f.settle()
        }
        if place == "end" {
            f.controller.isAutoFollow = true
            f.controller.scroll.snapTo(f.controller.scroll.maxOffset)
        } else {
            let top = try #require(f.controller.rowReadingForTesting("changes:t1")).top
            f.controller.scroll.snapTo(top - 300)
        }
        try f.run(90)
        return f
    }

    static func rowId(_ hit: String) -> String { hit == "chg:t1" ? "changes:t1" : "w:e1" }

    struct Motion {
        var rects: [CGRect] = []
        var heights: [Float] = []
    }

    /// Clicks `hit` and records its header's rectangle and its row's height in the frame of the click and `n` frames
    /// after it, one step each; frames 0, 3, 8 and the last are written as pictures named `name`.
    static func motion(_ f: Fixture, _ hit: String, name: String, frames n: Int = 45) throws -> Motion {
        var m = Motion()
        f.click(hit)
        for i in 0...n {
            let shot = [0, 3, 8, n].contains(i) ? "\(name)-\(i)" : nil
            let hits = i == 0 ? try f.frame(shot: shot) : try f.run(1, shot: shot)
            m.rects.append(hits.first { $0.id == hit }?.rectPt ?? .null)
            m.heights.append(f.controller.rowReadingForTesting(rowId(hit)).map { $0.bottom - $0.top } ?? -1)
        }
        return m
    }

    /// Before: closing drew the card's header (label, counts, chevron) centred in the whole card as it shrank (its
    /// rectangle was the card's).
    @Test(arguments: ["chg:t1", "work:w:e1"], ["end", "middle"])
    func theHeaderStaysInEveryFrameOfOpeningAndClosing(hit: String, place: String) async throws {
        let f = try await Self.fixture(place)
        for opening in [true, false] {
            let stage = "\(hit == "chg:t1" ? "card" : "fold")-\(place)-\(opening ? "open" : "close")"
            let before = try #require(f.frame().first { $0.id == hit }, "\(stage): the header drawn").rectPt
            let h0 = try #require(f.controller.rowReadingForTesting(Self.rowId(hit))).bottom - (f.controller.rowReadingForTesting(Self.rowId(hit))?.top ?? 0)
            let m = try Self.motion(f, hit, name: stage)
            print("\(stage): header \(before) -> \(m.rects.map { "\($0.minY)/\($0.height)" }), heights \(m.heights)")
            for (i, r) in m.rects.enumerated() {
                #expect(abs(r.minY - before.minY) < 0.5 && abs(r.height - before.height) < 0.5,
                        "\(stage) frame \(i): the header at \(r), before \(before)")
            }
            guard hit == "chg:t1" else { continue }
            let h1 = try #require(m.heights.last)
            #expect(opening ? h1 > h0 + 40 : h1 < h0 - 40, "\(stage): \(h0) -> \(h1)")
            #expect(abs(m.heights[0] - h0) < 0.5, "\(stage): the frame of the click shows the card as it was")
            #expect(abs(m.heights[1] - ZeroKitRowGrowth.next(h0, to: h1, dt: 1.0 / 60.0)) < 0.5, "\(stage): one step in, by the curve")
            let mid = m.heights[8]
            #expect(min(h0, h1) + 5 < mid && mid < max(h0, h1) - 5, "\(stage): in between at frame 8: \(mid)")
        }
    }

    /// Updates that come while the card opens at the end (the reads its opening asks for, the agent's state) leave the
    /// view where the click put it. Before: the first of them, with the view still within 24 pt of the end, made the
    /// view follow the end again, and the header rose with the end as the card grew under it.
    @Test func updatesWhileTheCardOpensAtTheEndLeaveItsHeaderInPlace() async throws {
        let f = try await Self.fixture("end")
        let before = try #require(f.frame().first { $0.id == "chg:t1" }, "the header drawn").rectPt
        f.click("chg:t1")
        var rects: [CGRect] = []
        for i in 0...45 {
            f.controller.applyPush(.apply(headerJSON: "", upserts: [], removed: []))
            let hits = i == 0 ? try f.frame() : try f.run(1, shot: [3, 8, 45].contains(i) ? "pushes-end-open-\(i)" : nil)
            rects.append(hits.first { $0.id == "chg:t1" }?.rectPt ?? .null)
        }
        print("pushes end: header \(before.minY) -> \(rects.map(\.minY))")
        for (i, r) in rects.enumerated() {
            #expect(abs(r.minY - before.minY) < 0.5, "frame \(i): the header at \(r.minY), before \(before.minY)")
        }
        #expect(!f.controller.isAutoFollow, "the card opened past the end: the view does not follow it")
    }

    /// A file's diff read after the file was opened grows the card by the rows' curve, under a header that stays.
    @Test(arguments: ["end", "middle"])
    func aLateReadGrowsTheCardUnderItsHeader(place: String) async throws {
        let f = try await Self.fixture(place)
        f.click("chg:t1")
        try f.run(90)
        f.conversation.answer("tc-a", with: .hold)
        f.click(f.fileHit(ZeroKitTurnChangesTests.outsidePath))
        await f.wait("the read of tc-a held") { f.conversation.holding }
        let held = try f.run(90)
        let before = try #require(held.first { $0.id == "chg:t1" }).rectPt
        let h0 = try #require(f.controller.rowReadingForTesting("changes:t1")).bottom - (f.controller.rowReadingForTesting("changes:t1")?.top ?? 0)
        f.conversation.release()
        await f.readsSettled("tc-a read whole")
        var rects: [CGRect] = []
        var heights: [Float] = []
        for i in 0...45 {
            let hits = i == 0 ? try f.frame(shot: "late-\(place)-0") : try f.run(1, shot: [3, 8, 45].contains(i) ? "late-\(place)-\(i)" : nil)
            rects.append(hits.first { $0.id == "chg:t1" }?.rectPt ?? .null)
            heights.append(f.controller.rowReadingForTesting("changes:t1").map { $0.bottom - $0.top } ?? -1)
        }
        print("late \(place): header \(before) -> \(rects.map(\.minY)), heights \(heights)")
        #expect(f.cardLines.contains("+new one"))
        for (i, r) in rects.enumerated() {
            #expect(abs(r.minY - before.minY) < 0.5, "late \(place) frame \(i): the header at \(r.minY), before \(before.minY)")
        }
        let h1 = try #require(heights.last)
        #expect(h1 > h0 + 20, "the diff is taller than the wait line: \(h0) -> \(h1)")
        #expect(abs(heights[0] - h0) < 0.5, "the frame the read ends in shows the card as it was")
        #expect(abs(heights[1] - ZeroKitRowGrowth.next(h0, to: h1, dt: 1.0 / 60.0)) < 0.5, "one step in, by the curve")
    }
}
#endif
