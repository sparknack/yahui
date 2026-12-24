#if os(macOS)
import AppKit
import CoreGraphics
import Foundation
import Testing
@testable import ChatHost
import ZeroKitCore
import ZeroKitMac

/// A row opened by a click on its header (the turn's changes card, a fold of work) grows under its header by the rows'
/// curve (`ZeroKitRowGrowth`), and closing shrinks it by the same curve (a fold's steps shrink to nothing, then leave).
/// With the view at the end the chat keeps following: the end stays over the message box, and the header and what is
/// above it move by the growth or the shrink, until an opening header reaches the readable band's top. Away from the
/// end the header stays; a row opening near the message box moves the view as far as its bottom needs to stay above it.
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
        var offset: Float
        /// The bottom of the conversation's last row on screen (at "end": the reply's or the card's).
        var end: Float
        /// The top of the reply after the fold on screen.
        var replyTop: Float
        var height: Float { bottom - top }
    }

    /// The fold's own steps (a reasoning item and three edits).
    static let foldSteps = ["r1", "tc-a", "tc-b", "tc-c"]

    /// `n` more steps of the fold (tool calls after its own, before the reply), as items.
    static func moreSteps(_ n: Int) -> [String] {
        (0..<n).map { i in
            #"{"id":"x\#(i)","position":"\#(231 + i)","revision":"2","turn_id":"t1","kind":"tool_call","call_id":"call-x\#(i)","name":"Read","tool_kind":"read","state":"succeeded","summary":"notes-\#(i).md"}"#
        }
    }

    /// The fixture with `n` more steps in the fold, the view at `place` again.
    static func foldFixture(_ place: String, more n: Int, height: CGFloat) async throws -> Fixture {
        let f = try await fixture(place, row: "w:e1", height: height)
        f.controller.applyPush(.apply(headerJSON: "", upserts: moreSteps(n), removed: []))
        try f.run(90)
        if place == "end" {
            f.controller.isAutoFollow = true
            f.controller.scroll.snapTo(f.controller.scroll.maxOffset)
            try f.run(10)
        }
        return f
    }

    /// Following the end: in every frame the conversation's end is over the message box, and the chat follows it.
    static func expectEndHeld(_ m: [Frame], _ f: Fixture, _ stage: String, sourceLocation: SourceLocation = #_sourceLocation) {
        let band = f.controller.readableBandForTesting()
        for (i, fr) in m.enumerated() {
            #expect(abs(fr.end - band.bottom) < 0.5 && fr.following,
                    "\(stage) frame \(i): the end at \(fr.end), the box at \(band.bottom), following \(fr.following)",
                    sourceLocation: sourceLocation)
        }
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
            let end = ["a1", "a2", "changes:t1"].compactMap { f.controller.rowReadingForTesting($0)?.bottom }.max() ?? .nan
            out.append(Frame(header: hits.first { $0.id == hit }?.rectPt ?? .null, top: g?.top ?? .nan, bottom: g?.bottom ?? .nan,
                             following: f.controller.isAutoFollow,
                             atEnd: f.controller.scroll.offset >= f.controller.scroll.maxOffset - 0.5,
                             offset: f.controller.scroll.offset, end: end,
                             replyTop: f.controller.rowReadingForTesting("a1")?.top ?? .nan))
        }
        return out
    }

    static func log(_ stage: String, _ m: [Frame]) {
        print("\(stage): header \(m.map { String(format: "%.1f", $0.header.minY) }), bottom \(m.map { String(format: "%.1f", $0.bottom) })")
    }

    /// A row that grows: in every frame its header moves only up, by at most what the row grew since the frame before;
    /// its bottom stays in the readable band unless its top has reached the band's top (a row taller than the band); its
    /// top never leaves the band's top. Over all frames the header rose exactly as far as the bottom needed, or, with the
    /// view following the end at the click, by the whole growth up to the band's top.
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
        let needed = a.following ? max(0, min(z.height - a.height, a.top - band.top))
            : max(0, min(a.bottom + (z.height - a.height) - band.bottom, a.top - band.top))
        let rose = Float(a.header.minY - z.header.minY)
        #expect(abs(rose - needed) < 0.5, "\(stage): the header rose \(rose) in all, the bottom needed \(needed)", sourceLocation: sourceLocation)
    }

    /// Opening and closing, by frames. At the end the chat keeps following: the end stays over the message box, the
    /// header rises by the growth and comes down by the shrink. Before the motion: the header stayed in every frame
    /// wherever the row was, and a row opened at the end or near the message box grew under it ("Latest" over the
    /// header); following stayed off. Before following at the end: a fold opened at the end brought only its own bottom
    /// over the message box, and the reply after it stayed under the box.
    @Test(arguments: ["chg:t1", "work:w:e1"], ["end", "edge", "middle"])
    func anOpeningRowMovesTheViewAsFarAsItsBottomNeeds(hit: String, place: String) async throws {
        let f = try await Self.fixture(place, row: Self.rowId(hit))
        let band = f.controller.readableBandForTesting()
        let card = hit == "chg:t1"
        let following = place == "end"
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
                } else if place == "edge" {
                    #expect(abs(m[m.count - 1].bottom - band.bottom) < 0.5, "\(stage): the bottom ends over the message box")
                }
            } else {
                // The header stays, unless the content's end comes up to it: then it comes down by the shrink.
                for i in m.indices.dropFirst() {
                    let fall = Float(m[i].header.minY - m[i - 1].header.minY)
                    #expect(fall > -0.5, "\(stage) frame \(i): the header rose \(-fall)")
                    #expect(fall < max(0, m[i - 1].height - m[i].height) + 0.5, "\(stage) frame \(i): the header came down \(fall)")
                    #expect(fall < 0.5 || m[i].atEnd, "\(stage) frame \(i): the header came down \(fall) short of the end")
                }
                if place == "middle" {
                    #expect(m.allSatisfy { abs($0.header.minY - before.minY) < 0.5 }, "\(stage): the header stays")
                }
            }
            if following {
                Self.expectEndHeld(m, f, stage)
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
    /// state) leave the motion to the growth: the end stays over the message box in every frame, and the header rises
    /// by the growth only. Before the update rule: the first of them made the view jump to the end at once. Before the
    /// motion: the card grew under the message box.
    @Test func updatesInEveryFrameOfAnOpeningAtTheEndLeaveTheMotionToTheGrowth() async throws {
        let f = try await Self.fixture("end")
        f.click("chg:t1")
        let m = try Self.frames(f, "chg:t1", name: "pushes-end-open") { _ in
            f.controller.applyPush(.apply(headerJSON: "", upserts: [], removed: []))
        }
        Self.log("pushes", m)
        Self.expectMovesWithItsGrowth(m, f, "pushes")
        Self.expectEndHeld(m, f, "pushes")
        #expect(f.controller.isAutoFollow, "at rest the chat follows its end")
    }

    /// A fold opened at the end of the conversation with rows after it (the reply, the card): the end stays over the
    /// message box in every frame, the header rises by the growth in every frame, and the chat follows its end at rest.
    /// Before: the view held until the fold's own bottom reached the message box and stopped there, short of the end,
    /// with following off and the reply under the box.
    @Test func aFoldOpenedAtTheEndKeepsTheEndOverTheMessageBox() async throws {
        let f = try await Self.foldFixture("end", more: 6, height: 1000)
        f.click("work:w:e1")
        let m = try Self.frames(f, "work:w:e1", name: "fold-end-follow-open")
        Self.log("fold end follow", m)
        Self.expectEndHeld(m, f, "open")
        for i in m.indices.dropFirst() {
            let rise = Float(m[i - 1].header.minY - m[i].header.minY)
            let grew = m[i].height - m[i - 1].height
            #expect(rise > -0.5 && abs(rise - grew) < 0.5, "frame \(i): the header rose \(rise), the fold grew \(grew)")
        }
        #expect(m[m.count - 1].height > m[0].height + 150, "the fold opened: \(m[0].height) -> \(m[m.count - 1].height)")
        #expect(f.controller.isAutoFollow && !f.controller.showsLatestPill, "at rest the chat follows its end")
        f.conversation.release()
        await f.readsSettled("the fold's runs")
    }

    /// The fold's steps arrive two frames after the click (a read that took longer than a moment, more steps than a
    /// bulk load's threshold): they grow from nothing by the same curve as steps known at the click, the end stays over
    /// the message box, and no frame moves the view by more than the largest step of the opening with every step known.
    /// Away from the end the header stays in every frame. Before: the end went under the message box, and the steps
    /// that came after the fold's first half second arrived at their full height in one frame.
    @Test(arguments: ["end", "middle"])
    func stepsReadAfterTheClickGrowAsStepsKnownAtTheClick(place: String) async throws {
        let known = try await Self.foldFixture(place, more: 14, height: 1000)
        known.click("work:w:e1")
        let k = try Self.frames(known, "work:w:e1", name: "steps-known-\(place)")
        let largest = zip(k, k.dropFirst()).map { abs($1.offset - $0.offset) }.max() ?? 0
        await known.readsSettled("the fold's runs, steps known")

        let f = try await Self.fixture(place, row: "w:e1", height: 1000)
        f.conversation.answer("w:e1", with: .hold)
        let before = try #require(f.frame().first { $0.id == "work:w:e1" }).rectPt
        f.click("work:w:e1")
        var m = try Self.frames(f, "work:w:e1", 0, 1, name: "steps-late-\(place)")
        try await Task.sleep(for: .milliseconds(600))
        f.controller.applyPush(.apply(headerJSON: "", upserts: Self.moreSteps(14), removed: []))
        m += try Self.frames(f, "work:w:e1", 2, 45, name: "steps-late-\(place)")
        Self.log("steps late \(place)", m)
        #expect(m[m.count - 1].height > m[1].height + 300, "the steps came: \(m[1].height) -> \(m[m.count - 1].height)")
        for i in m.indices.dropFirst() {
            #expect(abs(m[i].offset - m[i - 1].offset) < largest + 1, "frame \(i): the view moved \(m[i].offset - m[i - 1].offset), at most \(largest) with the steps known")
            #expect(m[i].height - m[i - 1].height < k[1].height - k[0].height + 1, "frame \(i): the fold grew \(m[i].height - m[i - 1].height)")
        }
        if place == "end" {
            Self.expectEndHeld(m, f, "late")
        } else {
            #expect(m.allSatisfy { abs($0.header.minY - before.minY) < 0.5 }, "the header stays")
        }
        f.conversation.release()
        await f.readsSettled("the fold's runs, steps late")
    }

    /// A fold whose growth at the end is larger than the room above its header: the end stays over the message box
    /// until the header reaches the readable band's top; the header stops there, following goes off with Latest shown,
    /// and the rest goes under the box. Before: the end went under the message box from the first frame.
    @Test func aFoldTallerThanTheRoomStopsWithItsHeaderAtTheBandTop() async throws {
        let f = try await Self.foldFixture("end", more: 14, height: 520)
        let band = f.controller.readableBandForTesting()
        f.click("work:w:e1")
        let m = try Self.frames(f, "work:w:e1", name: "fold-end-tall-open")
        Self.log("fold tall", m)
        Self.expectMovesWithItsGrowth(m, f, "tall fold")
        let stop = try #require(m.firstIndex { !$0.following }, "following goes off")
        #expect(stop > 0, "following at the click")
        Self.expectEndHeld(Array(m[..<stop]), f, "tall fold, the head below the band's top")
        #expect(m[stop...].allSatisfy { abs($0.top - band.top) < 0.5 }, "the header stays at the band's top: \(m[stop...].map(\.top))")
        #expect(!f.controller.isAutoFollow && f.controller.showsLatestPill, "at rest: not following, Latest shown")
        f.conversation.release()
        await f.readsSettled("the fold's runs")
    }

    /// Closing the fold opened at the end mirrors the opening: its steps shrink by the curve and leave once they have no
    /// height, the end stays over the message box, and the reply moves by at most the fold's shrink in a frame. Before:
    /// the steps left in the click's frame, the reply jumped up by their height, and the view then settled down to it.
    @Test func aFoldClosedAtTheEndShrinksItsStepsAwayAsItOpened() async throws {
        let f = try await Self.foldFixture("end", more: 6, height: 1000)
        f.click("work:w:e1")
        try f.run(90)
        #expect(f.controller.isAutoFollow, "opened: following")
        let open = try #require(f.controller.rowGroupReadingForTesting("w:e1"))
        f.click("work:w:e1")
        var stepsInFrame1: [String] = []
        let m = try Self.frames(f, "work:w:e1", name: "fold-end-follow-close") { i in
            guard i == 2 else { return }
            stepsInFrame1 = Self.foldSteps.filter { id in f.controller.rowReadingForTesting(id).map { $0.bottom - $0.top > 0.5 } ?? false }
        }
        Self.log("fold end close", m)
        Self.expectEndHeld(m, f, "close")
        #expect(abs(m[0].height - (open.bottom - open.top)) < 0.5, "the click's frame shows the fold as it was: \(m[0].height)")
        #expect(stepsInFrame1 == Self.foldSteps, "frame 1 still draws every step: \(stepsInFrame1)")
        for i in m.indices.dropFirst() {
            let shrink = max(0, m[i - 1].height - m[i].height)
            #expect(abs(m[i].replyTop - m[i - 1].replyTop) < shrink + 0.5, "frame \(i): the reply moved \(m[i].replyTop - m[i - 1].replyTop), the fold shrank \(shrink)")
        }
        #expect(m[0].height - m[1].height > 10 && m[1].height - m[2].height > 0, "the steps shrink frame by frame: \(m.prefix(4).map(\.height))")
        try f.run(1)
        let afterClick = Self.foldSteps + ["x0"]
        #expect(afterClick.allSatisfy { f.controller.rowReadingForTesting($0) == nil }, "at rest the steps have left")
        #expect(f.controller.isAutoFollow && !f.controller.showsLatestPill, "at rest the chat follows its end")
        f.conversation.release()
        await f.readsSettled("the fold's runs")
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
