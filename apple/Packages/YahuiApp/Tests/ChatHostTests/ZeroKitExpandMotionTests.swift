#if os(macOS)
import AppKit
import CoreGraphics
import Foundation
import Testing
@testable import ChatHost
import ZeroKitCore
import ZeroKitMac

/// A row opened by a click on its header (the turn's changes card, a fold of work) grows under its header by the rows'
/// curve (`ZeroKitRowGrowth`). With room below, the header stays and the rows below move; without (the conversation's
/// end, a row near the message box), the view moves with the growth in the same frames, as far as the row's bottom
/// needs to stay above the message box and never so far that the header leaves the view's top. Closing: in the middle
/// the header stays; at the end the chat keeps following its end, and the rows above come down by the shrink.
@Suite("ZeroKit expansion motion", .serialized)
@MainActor
struct ZeroKitExpandMotionTests {
    typealias Fixture = ZeroKitTurnChangesTests.Fixture

    /// The message box's height over the view's bottom.
    static let messageBox: Float = 110

    /// The conversation with the card's and the fold's runs read (each opened once and closed, unless `readRuns` is
    /// false), and `row` at `place`: "end" (the view at the conversation's end, following it; the card ends the
    /// conversation), "edge" (the row's top 60 pt over the readable band's bottom, rows below) or "middle" (the row's
    /// top 300 pt down the view, rows below).
    static func fixture(_ place: String, row: String = "changes:t1", height: CGFloat = 700, readRuns: Bool = true) async throws -> Fixture {
        let f = try Fixture(turnId: "t1", before: 30, after: place == "end" ? 0 : 30, next: place != "end", height: height)
        f.controller.contentInsetBottom = messageBox
        try f.settle()
        if readRuns {
            for hit in ["chg:t1", "work:w:e1"] {
                f.click(hit)
                await f.readsSettled("the runs of \(hit)")
                try f.settle()
                f.click(hit)
                try f.settle()
            }
        }
        let band = f.controller.readableBandForTesting()
        if place == "end" {
            f.controller.isAutoFollow = true
            f.controller.scroll.snapTo(f.controller.scroll.maxOffset)
        } else {
            let top = try #require(f.controller.rowReadingForTesting(row)).top
            f.controller.scroll.snapTo(top - (place == "edge" ? band.bottom - 60 : 300))
        }
        try f.run(90)
        return f
    }

    static func rowId(_ hit: String) -> String { hit == "chg:t1" ? "changes:t1" : "w:e1" }

    struct Frame {
        /// The header's hit region as drawn.
        var header: CGRect
        /// The row with the rows it opened under it (a fold's steps), on screen.
        var top: Float
        var bottom: Float
        var following: Bool
        /// The view at the content's end.
        var atEnd: Bool
        var height: Float { bottom - top }
    }

    /// Frames `first`...`last` after a click on `hit`: frame 0 is the click's (nothing stepped), each later one a step
    /// at 60 Hz; `each` runs before each frame is drawn. Frames 0, 3, 8 and `last` are written as pictures named `name`.
    static func frames(_ f: Fixture, _ hit: String, _ first: Int = 0, _ last: Int = 45, name: String,
                       each: ((Int) -> Void)? = nil) throws -> [Frame] {
        var out: [Frame] = []
        for i in first...last {
            each?(i)
            let shot = [0, 3, 8, last].contains(i) ? "\(name)-\(i)" : nil
            let hits = i == 0 ? try f.frame(shot: shot) : try f.run(1, shot: shot)
            let g = f.controller.rowGroupReadingForTesting(rowId(hit))
            out.append(Frame(header: hits.first { $0.id == hit }?.rectPt ?? .null, top: g?.top ?? .nan, bottom: g?.bottom ?? .nan,
                             following: f.controller.isAutoFollow,
                             atEnd: f.controller.scroll.offset >= f.controller.scroll.maxOffset - 0.5))
        }
        return out
    }

    static func log(_ stage: String, _ m: [Frame]) {
        print("\(stage): header \(m.map { String(format: "%.1f", $0.header.minY) }), bottom \(m.map { String(format: "%.1f", $0.bottom) })")
    }

    /// A row that grows: in every frame its header moves only up, by at most what the row grew since the frame before;
    /// its bottom stays in the readable band unless its top has reached the band's top (a row taller than the band); its
    /// top never leaves the band's top. Over all frames the header rose exactly as far as the bottom needed.
    static func expectMovesWithItsGrowth(_ m: [Frame], _ f: Fixture, _ stage: String, sourceLocation: SourceLocation = #_sourceLocation) {
        let band = f.controller.readableBandForTesting()
        for i in m.indices.dropFirst() {
            let rise = Float(m[i - 1].header.minY - m[i].header.minY)
            let grew = max(0, m[i].height - m[i - 1].height)
            #expect(rise > -0.5 && rise < grew + 0.5, "\(stage) frame \(i): the header rose \(rise), the row grew \(grew)",
                    sourceLocation: sourceLocation)
            #expect(m[i].bottom < band.bottom + 0.5 || m[i].top < band.top + 0.5,
                    "\(stage) frame \(i): the bottom at \(m[i].bottom), the band ends at \(band.bottom)", sourceLocation: sourceLocation)
            #expect(m[i].top > band.top - 0.5, "\(stage) frame \(i): the top at \(m[i].top), the band starts at \(band.top)",
                    sourceLocation: sourceLocation)
        }
        guard let a = m.first, let z = m.last else { return }
        let needed = max(0, min(a.bottom + (z.height - a.height) - band.bottom, a.top - band.top))
        let rose = Float(a.header.minY - z.header.minY)
        #expect(abs(rose - needed) < 0.5, "\(stage): the header rose \(rose) in all, the bottom needed \(needed)", sourceLocation: sourceLocation)
    }

    /// Opening and closing, by frames. Before: the header stayed in every frame wherever the row was, and a row opened
    /// at the end or near the message box grew under it ("Latest" over the header); following stayed off.
    @Test(arguments: ["chg:t1", "work:w:e1"], ["end", "edge", "middle"])
    func anOpeningRowMovesTheViewAsFarAsItsBottomNeeds(hit: String, place: String) async throws {
        let f = try await Self.fixture(place, row: Self.rowId(hit))
        let band = f.controller.readableBandForTesting()
        let card = hit == "chg:t1"
        let endsConversation = card && place == "end"
        for opening in [true, false] {
            let stage = "\(card ? "card" : "fold")-\(place)-\(opening ? "open" : "close")"
            let before = try #require(f.frame().first { $0.id == hit }, "\(stage): the header drawn").rectPt
            f.click(hit)
            let m = try Self.frames(f, hit, name: stage)
            Self.log(stage, m)
            #expect(abs(m[0].header.minY - before.minY) < 0.5, "\(stage): the frame of the click shows the header where it was")
            for (i, r) in m.map(\.header).enumerated() {
                #expect(abs(r.height - before.height) < 0.5, "\(stage) frame \(i): the header keeps its height: \(r)")
            }
            let h0 = m[0].height
            let h1 = try #require(m.last).height
            if opening {
                Self.expectMovesWithItsGrowth(m, f, stage)
                if place == "middle" {
                    #expect(m.allSatisfy { abs($0.header.minY - before.minY) < 0.5 }, "\(stage): the header stays")
                } else {
                    #expect(abs(m[m.count - 1].bottom - band.bottom) < 0.5, "\(stage): the bottom ends over the message box")
                }
            } else {
                // The header stays, unless the content's end comes up to it: then it comes down by the shrink, or, as
                // a fold's steps leave at once, with the view settling to the new end.
                let total = Float(m[m.count - 1].header.minY - m[0].header.minY)
                for i in m.indices.dropFirst() {
                    let fall = Float(m[i].header.minY - m[i - 1].header.minY)
                    #expect(fall > -0.5, "\(stage) frame \(i): the header rose \(-fall)")
                    #expect(fall < max(0, m[i - 1].height - m[i].height) + 0.5 || fall < total * 0.5,
                            "\(stage) frame \(i): the header came down \(fall) of \(total)")
                    #expect(fall < 0.5 || m[i].atEnd, "\(stage) frame \(i): the header came down \(fall) short of the end")
                    if endsConversation {
                        #expect(abs(m[i].bottom - band.bottom) < 0.5, "\(stage) frame \(i): the end stays over the message box: \(m[i].bottom)")
                    }
                }
                if place == "middle" {
                    #expect(m.allSatisfy { abs($0.header.minY - before.minY) < 0.5 }, "\(stage): the header stays")
                }
            }
            if endsConversation {
                // Opening, following comes on once the row rests; closing at the end keeps it.
                for (i, fr) in m.enumerated() where abs(fr.height - h1) > 0.3 {
                    #expect(fr.following != opening, "\(stage) frame \(i): following \(fr.following) while the row moves")
                }
                #expect(f.controller.isAutoFollow && !f.controller.showsLatestPill, "\(stage): at rest the chat follows its end")
            }
            guard card else { continue }
            #expect(opening ? h1 > h0 + 40 : h1 < h0 - 40, "\(stage): \(h0) -> \(h1)")
            #expect(abs(m[1].height - ZeroKitRowGrowth.next(h0, to: h1, dt: 1.0 / 60.0)) < 0.5, "\(stage): one step in, by the curve")
            #expect(min(h0, h1) + 5 < m[4].height && m[4].height < max(h0, h1) - 5, "\(stage): in between at frame 4: \(m[4].height)")
        }
    }

    /// A card taller than the readable band, opened at the end: the header rises with the growth until it reaches the
    /// band's top, and stays there; the rest is below. Before: the header stayed where it was.
    @Test func aCardTallerThanTheViewEndsWithItsHeaderAtTheTop() async throws {
        let f = try await Self.fixture("end", height: 230)
        let band = f.controller.readableBandForTesting()
        f.click("chg:t1")
        let m = try Self.frames(f, "chg:t1", name: "tall-end-open")
        Self.log("tall", m)
        Self.expectMovesWithItsGrowth(m, f, "tall")
        let last = try #require(m.last)
        #expect(last.height > band.bottom - band.top, "the card is taller than the band: \(last.height)")
        #expect(abs(last.top - band.top) < 0.5, "the header ends at the band's top: \(last.top)")
        #expect(!f.controller.isAutoFollow, "the card's end is under the view")
    }

    /// The card opened at the end before its runs are read: its height is first what the listed files take, and the
    /// read's end only adds to it, so the view never comes back down. Before: the view did not move (the card grew
    /// under the message box); with the motion alone, the wait line under the files took the card past its height and
    /// the view rose with it and came back down when the line left.
    @Test func aReadThatEndsWhileTheCardOpensDoesNotTurnTheViewBack() async throws {
        let f = try await Self.fixture("end", readRuns: false)
        let band = f.controller.readableBandForTesting()
        f.conversation.answer("w:e1", with: .hold)
        f.click("chg:t1")
        var m = try Self.frames(f, "chg:t1", 0, 5, name: "retarget-end-open")
        await f.wait("the runs held") { f.conversation.holding }
        f.conversation.release()
        await f.readsSettled("the runs read")
        m += try Self.frames(f, "chg:t1", 6, 50, name: "retarget-end-open")
        Self.log("retarget", m)
        Self.expectMovesWithItsGrowth(m, f, "retarget")
        #expect(abs(m[m.count - 1].bottom - band.bottom) < 0.5, "the bottom ends over the message box")
        #expect(f.controller.isAutoFollow && !f.controller.showsLatestPill, "at rest the chat follows its end")
    }

    /// Updates that come in every frame while the card opens at the end (the reads its opening asks for, the agent's
    /// state) do not turn following on: the view moves only with the growth, and follows the end once the card rests.
    /// Before the update rule: the first of them made the view follow the end at once. Before the motion: the card grew
    /// under the message box.
    @Test func updatesInEveryFrameOfAnOpeningAtTheEndLeaveTheMotionToTheGrowth() async throws {
        let f = try await Self.fixture("end")
        let band = f.controller.readableBandForTesting()
        f.click("chg:t1")
        let m = try Self.frames(f, "chg:t1", name: "pushes-end-open") { _ in
            f.controller.applyPush(.apply(headerJSON: "", upserts: [], removed: []))
        }
        Self.log("pushes", m)
        Self.expectMovesWithItsGrowth(m, f, "pushes")
        let h1 = try #require(m.last).height
        for (i, fr) in m.enumerated() where abs(fr.height - h1) > 0.3 {
            #expect(!fr.following, "frame \(i): following while the card grows")
        }
        #expect(abs(m[m.count - 1].bottom - band.bottom) < 0.5, "the bottom ends over the message box")
        #expect(f.controller.isAutoFollow, "at rest the chat follows its end")
    }

    /// A file's diff read after the file was opened grows the card by the rows' curve: in the middle under a header
    /// that stays; at the end with the view following it, the header rising by the growth only.
    @Test(arguments: ["end", "middle"])
    func aLateReadGrowsTheCardByTheCurve(place: String) async throws {
        let f = try await Self.fixture(place)
        f.click("chg:t1")
        try f.run(90)
        f.conversation.answer("tc-a", with: .hold)
        f.click(f.fileHit(ZeroKitTurnChangesTests.outsidePath))
        await f.wait("the read of tc-a held") { f.conversation.holding }
        let held = try f.run(90)
        let before = try #require(held.first { $0.id == "chg:t1" }).rectPt
        f.conversation.release()
        await f.readsSettled("tc-a read whole")
        let m = try Self.frames(f, "chg:t1", name: "late-\(place)")
        Self.log("late \(place)", m)
        #expect(f.cardLines.contains("+new one"))
        #expect(abs(m[0].header.minY - before.minY) < 0.5, "the frame the read ends in shows the header where it was")
        Self.expectMovesWithItsGrowth(m, f, "late \(place)")
        if place == "middle" {
            #expect(m.allSatisfy { abs($0.header.minY - before.minY) < 0.5 }, "the header stays")
        }
        let h0 = m[0].height
        let h1 = try #require(m.last).height
        #expect(h1 > h0 + 20, "the diff is taller than the wait line: \(h0) -> \(h1)")
        #expect(abs(m[1].height - ZeroKitRowGrowth.next(h0, to: h1, dt: 1.0 / 60.0)) < 0.5, "one step in, by the curve")
    }
}
#endif
