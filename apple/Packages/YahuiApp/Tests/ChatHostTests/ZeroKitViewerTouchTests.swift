#if os(macOS)
import AppKit
import AppState
import CoreGraphics
import Foundation
import Testing
@testable import ChatHost
import ZeroKitCore
import ZeroKitMac

/// The viewer's controller as a touch host drives it (drawn here in the Mac's canvas, which draws the same frames):
/// the host's scroll view owns the offsets while it moves, what lies over the bottom is room past the end, and the
/// controls are finger sized.
@MainActor
struct ZeroKitViewerTouchTests {
    static func open(_ path: String, files: [String: String] = [:], oldSide: String = "", newSide: String = "",
                     failing: FailingFilesAPI? = nil, media: MediaFilesAPI? = nil,
                     idiom: ZeroKitInputIdiom = .touch) async throws -> (ZeroKitViewerController, ZeroKitCanvasView, AppModel, ZeroKitViewerContainerView) {
        let model = AppModel(storage: MemoryStorage())
        let mock = MockViewerFilesAndGitAPI(files: files, oldSide: oldSide, newSide: newSide)
        model.filesOverride = media ?? failing ?? mock
        model.gitOverride = mock
        let viewer = ZeroKitViewerController(model: model)
        viewer.canvasController.inputIdiom = idiom
        let container = try ZeroKitViewerContainerView(controller: viewer)
        container.frame = NSRect(origin: .zero, size: CGSize(width: 390, height: 600))
        container.layoutSubtreeIfNeeded()
        model.filePanel.open(FileRef(machineId: "m1", scope: .workspace("ws1"), path: path), preview: false)
        if let p = model.filePanel.pendingOpen { viewer.open(p) }
        try await until("the read of \(path)") { read(viewer) }
        _ = try container.canvasView.captureHeadlessSnapshot(scaleOverride: 2.0)
        return (viewer, container.canvasView, model, container)
    }

    /// Waits until `ok` holds (the mock's reads run as tasks, later on a loaded machine), at most 5 s.
    static func until(_ what: String, _ ok: () -> Bool) async throws {
        for _ in 0..<500 {
            if ok() { return }
            try await Task.sleep(for: .milliseconds(10))
        }
        Issue.record("waited 5 s for \(what)")
    }

    /// The active tab's read has ended: it shows what it read (or why it could not), not Loading.
    static func read(_ viewer: ZeroKitViewerController) -> Bool {
        switch viewer.activeTab?.content {
        case nil, .loading?: return false
        default: return true
        }
    }

    static func showsDiff(_ viewer: ZeroKitViewerController) -> Bool {
        if case .diff? = viewer.activeTab?.content { return true }
        return false
    }

    static func lines(_ n: Int, width: Int = 1) -> String {
        (1...n).map { "let value\($0) = \(String(repeating: "x", count: width))" }.joined(separator: "\n")
    }

    static func frame(_ canvas: ZeroKitCanvasView, _ ctl: ZeroKitViewerCanvasController, steps: Int = 1) throws {
        for i in 0..<steps { _ = ctl.step(dt: 1.0 / 60, viewportPt: canvas.bounds.size, now: Double(i) / 60) }
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
    }

    @Test func externalScrollKeepsOffsetsPastTheEndsUntilItRests() async throws {
        let (viewer, canvas, model, container) = try await Self.open("a.swift", files: ["a.swift": Self.lines(200, width: 120)])
        defer { withExtendedLifetime((model, container)) {} }
        let ctl = viewer.canvasController
        #expect(ctl.scroll.maxOffset > 100)
        #expect(ctl.maxHorizontalOffset > 100)
        ctl.setExternalScrolling(true)
        ctl.setExternalOffset(x: -20, y: -40)
        try Self.frame(canvas, ctl, steps: 3)
        // Drawn where the scroll view is while it rubber-bands past the start, both ways.
        #expect(ctl.scroll.offset == -40)
        #expect(ctl.horizontalOffset == -20)
        let pastEnd = ctl.scroll.maxOffset + 30
        ctl.setExternalOffset(x: ctl.maxHorizontalOffset + 12, y: pastEnd)
        try Self.frame(canvas, ctl, steps: 3)
        #expect(ctl.scroll.offset == pastEnd)
        #expect(ctl.horizontalOffset == ctl.maxHorizontalOffset + 12)
        // At rest the offsets are inside the extents again, and the controller's.
        ctl.setExternalScrolling(false)
        #expect(ctl.scroll.offset == ctl.scroll.maxOffset)
        #expect(ctl.horizontalOffset == ctl.maxHorizontalOffset)
        ctl.setExternalOffset(x: 0, y: 10)
        #expect(ctl.scroll.offset == ctl.scroll.maxOffset)
    }

    /// A file opened at a line draws Loading first; when it arrives, the frames that step before the file is drawn do
    /// not cut the jump to the Loading screen's extents.
    @Test func aLineOpenedWhileLoadingIsReachedWhenTheFileArrives() async throws {
        let model = AppModel(storage: MemoryStorage())
        let mock = MockViewerFilesAndGitAPI(files: ["a.swift": Self.lines(200)], oldSide: "", newSide: "")
        model.filesOverride = mock
        model.gitOverride = mock
        let viewer = ZeroKitViewerController(model: model)
        viewer.canvasController.inputIdiom = .touch
        let container = try ZeroKitViewerContainerView(controller: viewer)
        defer { withExtendedLifetime((model, container)) {} }
        container.frame = NSRect(origin: .zero, size: CGSize(width: 390, height: 600))
        container.layoutSubtreeIfNeeded()
        let canvas = container.canvasView, ctl = viewer.canvasController
        model.filePanel.open(FileRef(machineId: "m1", scope: .workspace("ws1"), path: "a.swift"), line: 150, column: nil, preview: false)
        if let p = model.filePanel.pendingOpen { viewer.open(p) }
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(ctl.scroll.maxOffset == 0)
        try await Self.until("the file") { Self.read(viewer) }
        try Self.frame(canvas, ctl, steps: 120)
        #expect(ctl.scroll.offset > 149 * 20 - 600)
        #expect(ctl.scroll.offset <= ctl.scroll.maxOffset)
    }

    @Test func externalScrollStopsAJumpWhereItIs() async throws {
        let (viewer, canvas, model, container) = try await Self.open("a.swift", files: ["a.swift": Self.lines(400)])
        defer { withExtendedLifetime((model, container)) {} }
        let ctl = viewer.canvasController
        ctl.jumpToSourceLine(300)
        try Self.frame(canvas, ctl, steps: 2)
        let caught = ctl.scroll.offset
        #expect(caught > 0 && caught < 300 * 20 - 300)
        ctl.setExternalScrolling(true)
        try Self.frame(canvas, ctl, steps: 20)
        #expect(ctl.scroll.offset == caught)
        ctl.setExternalScrolling(false)
        try Self.frame(canvas, ctl, steps: 20)
        #expect(ctl.scroll.offset == caught)
    }

    @Test func bottomInsetIsRoomPastTheEndOfAScrollingViewOnly() async throws {
        let (viewer, canvas, model, container) = try await Self.open("a.swift", files: ["a.swift": Self.lines(200)])
        defer { withExtendedLifetime((model, container)) {} }
        let ctl = viewer.canvasController
        let plain = ctl.scroll.maxOffset
        ctl.contentInsetBottom = 34
        try Self.frame(canvas, ctl)
        #expect(ctl.scroll.maxOffset == plain + 34)

        let failing = FailingFilesAPI()
        let (v2, c2, m2, k2) = try await Self.open("gone.swift", failing: failing)
        defer { withExtendedLifetime((m2, k2)) {} }
        v2.canvasController.contentInsetBottom = 34
        try Self.frame(c2, v2.canvasController)
        #expect(v2.canvasController.scroll.maxOffset == 0)
    }

    @Test func retryIsFingerSizedByTouchAndReadsAgain() async throws {
        let failing = FailingFilesAPI()
        let (viewer, canvas, model, container) = try await Self.open("gone.swift", failing: failing)
        defer { withExtendedLifetime((model, container)) {} }
        guard case .message(_, _, _, true, _, _)? = viewer.activeTab?.content else {
            Issue.record("a read that failed offers Retry: \(String(describing: viewer.activeTab?.content))")
            return
        }
        let retry = try #require(canvas.lastScene?.hitRegions.first { $0.id == "viewer-msg-retry" })
        #expect(retry.rectPt.height >= 44)
        #expect(retry.rectPt.width >= 44)
        let reads = failing.reads
        viewer.canvasController.handleAction(id: retry.id, pointPt: CGPoint(x: retry.rectPt.midX, y: retry.rectPt.midY), modifiers: [], clickCount: 1)
        try await Self.until("the read again") { failing.reads > reads }
        #expect(failing.reads > reads)

        let (pv, pc, pm, pk) = try await Self.open("gone.swift", failing: FailingFilesAPI(), idiom: .pointer)
        defer { withExtendedLifetime((pm, pk, pv)) {} }
        let small = try #require(pc.lastScene?.hitRegions.first { $0.id == "viewer-msg-retry" })
        #expect(small.rectPt.height == 26)
    }

    /// A state screen is centred on the room above what lies over the bottom, not on the whole view.
    @Test func stateScreensAreCentredAboveTheBottomInset() async throws {
        let (viewer, canvas, model, container) = try await Self.open("gone.swift", failing: FailingFilesAPI())
        defer { withExtendedLifetime((model, container)) {} }
        let ctl = viewer.canvasController
        func retryMidY() throws -> CGFloat { try #require(canvas.lastScene?.hitRegions.first { $0.id == "viewer-msg-retry" }).rectPt.midY }
        let plain = try retryMidY()
        ctl.contentInsetBottom = 34
        try Self.frame(canvas, ctl)
        #expect(abs((plain - (try retryMidY())) - 17) < 0.5)
    }

    /// The unified diff's two number columns are as wide as each side's largest line number needs: narrow for a short
    /// file, wider for a long one (whose shown rows are folded down to the first lines).
    @Test func diffNumberColumnsFitTheirLargestNumbers() async throws {
        func columns(_ n: Int) async throws -> CGFloat {
            let old = Self.lines(n), new = Self.lines(n).replacingOccurrences(of: "let value1 =", with: "var value1 =")
            let (viewer, canvas, model, container) = try await Self.open("a.swift", files: ["a.swift": new], oldSide: old, newSide: new)
            defer { withExtendedLifetime((model, container)) {} }
            let cf = ChangedFile(path: "a.swift", section: "unstaged", status: "modified",
                                 old: GitSide(version: .head, path: "a.swift"), new: GitSide(version: .worktree, path: "a.swift"))
            model.openChange(machineId: "m1", workspaceId: "ws1", file: cf, pinned: true)
            if let p = model.filePanel.pendingOpen { viewer.open(p) }
            try await Self.until("the diff") { Self.showsDiff(viewer) }
            viewer.setDiffLayout("unified")
            try Self.frame(canvas, viewer.canvasController)
            guard case .diff? = viewer.activeTab?.content else {
                Issue.record("a diff: \(String(describing: viewer.activeTab?.content))")
                return 0
            }
            return try #require(viewer.canvasController.gutterRects.first).width
        }
        let short = try await columns(8), long = try await columns(1200)
        #expect(short > 0 && short < 60)
        #expect(long > short + 20)
    }

    /// A unified diff of a 60-line file whose first line changed: lines 5 to 60 behind one fold row.
    static func openFoldedDiff(idiom: ZeroKitInputIdiom) async throws -> (ZeroKitViewerController, ZeroKitCanvasView, AppModel, ZeroKitViewerContainerView) {
        let old = Self.lines(60), new = Self.lines(60).replacingOccurrences(of: "let value1 =", with: "var value1 =")
        let opened = try await Self.open("a.swift", files: ["a.swift": new], oldSide: old, newSide: new, idiom: idiom)
        let cf = ChangedFile(path: "a.swift", section: "unstaged", status: "modified",
                             old: GitSide(version: .head, path: "a.swift"), new: GitSide(version: .worktree, path: "a.swift"))
        opened.2.openChange(machineId: "m1", workspaceId: "ws1", file: cf, pinned: true)
        if let p = opened.2.filePanel.pendingOpen { opened.0.open(p) }
        try await Self.until("the diff") { Self.showsDiff(opened.0) }
        opened.0.setDiffLayout("unified")
        try Self.frame(opened.1, opened.0.canvasController)
        return opened
    }

    /// By touch a fold row takes taps over a finger's height around it (drawn as a 21-point row); with a pointer, its row.
    @Test func foldRowsAreFingerSizedByTouch() async throws {
        let (viewer, canvas, model, container) = try await Self.openFoldedDiff(idiom: .touch)
        defer { withExtendedLifetime((model, container, viewer)) {} }
        let fold = try #require(canvas.lastScene?.hitRegions.first { $0.id.hasPrefix("fold:") })
        #expect(fold.rectPt.height >= 44)
        let above = CGPoint(x: fold.rectPt.midX, y: fold.rectPt.minY + 2)
        #expect(canvas.lastScene?.hitTest(pointPt: above)?.id == fold.id)

        let (pv, pc, pm, pk) = try await Self.openFoldedDiff(idiom: .pointer)
        defer { withExtendedLifetime((pm, pk, pv)) {} }
        let row = try #require(pc.lastScene?.hitRegions.first { $0.id.hasPrefix("fold:") })
        #expect(row.rectPt.height == 21)
    }

    /// The find count follows a fold that opens: matches in the lines it showed are counted at once.
    @Test func findCountFollowsAFoldThatOpens() async throws {
        let (viewer, canvas, model, container) = try await Self.openFoldedDiff(idiom: .touch)
        defer { withExtendedLifetime((model, container)) {} }
        var reported: (Int, Int)?
        viewer.onSearchStateChanged = { reported = ($0, $1) }
        viewer.updateFindQuery("value5")
        #expect(reported?.1 == 0)
        let fold = try #require(canvas.lastScene?.hitRegions.first { $0.id.hasPrefix("fold:") })
        viewer.canvasController.handleAction(id: fold.id, pointPt: CGPoint(x: fold.rectPt.midX, y: fold.rectPt.midY), modifiers: [], clickCount: 1)
        #expect(reported?.1 == 11)
        #expect(reported?.0 == 1)
    }

    /// A match found is scrolled into the room above what lies over the bottom (by touch the find bar and the keyboard),
    /// and brought back into it when what lies there grows over it.
    @Test func aFoundMatchIsShownAboveWhatCoversTheBottom() async throws {
        let (viewer, canvas, model, container) = try await Self.open("a.swift", files: ["a.swift": Self.lines(400)])
        defer { withExtendedLifetime((model, container)) {} }
        let ctl = viewer.canvasController
        func shown(_ m: ZeroKitSearchMatch) -> Bool {
            let y = ctl.searchMatchViewY(m)
            return y >= 0 && y + 20 <= Float(canvas.bounds.height) - ctl.contentInsetBottom
        }
        ctl.contentInsetBottom = 450
        try Self.frame(canvas, ctl)
        viewer.updateFindQuery("value300 ")
        try Self.frame(canvas, ctl, steps: 90)
        let match = try #require(viewer.findMatches.first)
        #expect(shown(match))
        ctl.contentInsetBottom = 34
        try Self.frame(canvas, ctl, steps: 2)
        viewer.stepFindMatch(delta: 1)
        try Self.frame(canvas, ctl, steps: 90)
        #expect(shown(match))
        ctl.contentInsetBottom = 520
        try Self.frame(canvas, ctl)
        #expect(!shown(match))
        ctl.keepSearchMatchInView(match)
        try Self.frame(canvas, ctl, steps: 90)
        #expect(shown(match))
    }

    /// The touch menu's actions follow what the tab shows: a file's text, Markdown's source and its preview, a diff.
    @Test func touchActionsFollowWhatTheTabShows() async throws {
        let (viewer, _, model, container) = try await Self.open("a.swift", files: ["a.swift": Self.lines(3), "r.md": "# R\n\nText.\n"])
        defer { withExtendedLifetime((model, container)) {} }
        let text: [ZeroKitViewerTouchAction] = [.find, .wrapLines, .copyFile, .copyPath]
        let source: [ZeroKitViewerTouchAction] = [.previewSource, .find, .wrapLines, .copyFile, .copyPath]
        let preview: [ZeroKitViewerTouchAction] = [.previewSource, .copyFile, .copyPath]
        let diff: [ZeroKitViewerTouchAction] = [.find, .changeSteps, .copyPatch, .copyPath]
        let wideDiff: [ZeroKitViewerTouchAction] = [.find, .changeSteps, .diffLayout, .openFile, .copyPatch, .copyPath]
        let file = try #require(viewer.activeTab)
        #expect(ZeroKitViewerTouchAction.offered(for: file) == text)
        model.filePanel.open(FileRef(machineId: "m1", scope: .workspace("ws1"), path: "r.md"), preview: false)
        if let p = model.filePanel.pendingOpen { viewer.open(p) }
        try await Self.until("r.md") { if case .markdown? = viewer.activeTab?.content { return true } else { return false } }
        let md = try #require(viewer.activeTab)
        #expect(ZeroKitViewerTouchAction.offered(for: md) == (md.showMarkdownSource ? source : preview))
        viewer.command("togglePreview", tabId: md.id)
        let flipped = try #require(viewer.activeTab)
        #expect(flipped.showMarkdownSource != md.showMarkdownSource)
        #expect(ZeroKitViewerTouchAction.offered(for: flipped) == (flipped.showMarkdownSource ? source : preview))

        let (dv, _, dm, dk) = try await Self.openFoldedDiff(idiom: .touch)
        defer { withExtendedLifetime((dm, dk, dv)) {} }
        let changed = try #require(dv.activeTab)
        #expect(ZeroKitViewerTouchAction.offered(for: changed) == diff)
        #expect(ZeroKitViewerTouchAction.offered(for: changed, sideBySideRoom: true, hasTabs: true) == wideDiff)
        // Room and tabs add nothing to a file.
        #expect(ZeroKitViewerTouchAction.offered(for: file, sideBySideRoom: true, hasTabs: true) == text)
    }

    /// Copy File copies the whole text of the file shown.
    @Test func copyFileCopiesTheWholeText() async throws {
        let (viewer, _, model, container) = try await Self.open("a.swift", files: ["a.swift": Self.lines(3)])
        defer { withExtendedLifetime((model, container)) {} }
        let pasteboard = "local.yahui.test.viewer-copy-file.\(ProcessInfo.processInfo.processIdentifier)"
        defer { NSPasteboard(name: NSPasteboard.Name(pasteboard)).releaseGlobally() }
        YahuiPasteboard.$scoped.withValue(pasteboard) { viewer.command("copyFile") }
        #expect(NSPasteboard(name: NSPasteboard.Name(pasteboard)).string(forType: .string) == Self.lines(3))
    }

    /// A media tab's stage, where the host's player goes, is the room above what lies over the bottom.
    @Test func aMediaStageIsAboveTheBottomInset() async throws {
        let (viewer, canvas, model, container) = try await Self.open("a.wav", media: MediaFilesAPI(mime: "audio/wav"))
        defer { withExtendedLifetime((model, container)) {} }
        guard case .media? = viewer.activeTab?.content else {
            Issue.record("a media tab: \(String(describing: viewer.activeTab?.content))")
            return
        }
        let ctl = viewer.canvasController
        ctl.contentInsetBottom = 34
        try Self.frame(canvas, ctl)
        let stage = try #require(viewer.media.shown?.frame)
        #expect(stage == CGRect(x: 12, y: 12, width: 390 - 24, height: 600 - 34 - 24))
    }

    /// Audio the device can't play: the tab shows why, with Retry, and no player is over it.
    @Test func mediaThatCannotBePlayedShowsWhyWithRetry() async throws {
        let (viewer, canvas, model, container) = try await Self.open("a.xyz", media: MediaFilesAPI(mime: "audio/x-none"))
        defer { withExtendedLifetime((model, container)) {} }
        let ctl = viewer.canvasController
        try await Self.until("the media tab's message") {
            if case .message(_, _, "mediaFailed", true, _, _)? = viewer.activeTab?.content { return true }
            try? Self.frame(canvas, ctl)
            return false
        }
        try Self.frame(canvas, ctl)
        #expect(canvas.lastScene?.hitRegions.contains { $0.id == "viewer-msg-retry" } == true)
        #expect(viewer.media.shown == nil)
    }

    /// The viewer's text, rows and number column follow the chat's text size (70 to 200 percent).
    @Test func textFollowsTheChatTextSize() async throws {
        let (viewer, canvas, model, container) = try await Self.open("a.swift", files: ["a.swift": Self.lines(200, width: 120)])
        defer { withExtendedLifetime((model, container)) {} }
        let ctl = viewer.canvasController
        func measure() throws -> (height: Float, gutter: CGFloat, wide: Float) {
            try Self.frame(canvas, ctl)
            return (ctl.scroll.maxOffset + Float(canvas.bounds.height), try #require(ctl.gutterRects.first).width, ctl.maxHorizontalOffset)
        }
        let plain = try measure()
        viewer.setTextZoom(percent: 150)
        let large = try measure()
        #expect(abs((large.height - 28) - (plain.height - 28) * 1.5) < 1)
        #expect(abs(large.gutter - plain.gutter * 1.5) < 2)
        #expect(large.wide > plain.wide + 300)
        viewer.setTextZoom(percent: 500)
        #expect(ctl.textScale == 2)
    }

    /// The viewer's text as the touch text view reads it: places in the view's selectable text, the text between them,
    /// a press's place, the drawn rects of a range in content points however the view is scrolled (both ways), the
    /// touch selection highlighted and copied as the pointer's is, and dropped when the view's text changes.
    @Test func touchTextRangesSelectTheFileAndFollowTheScroll() async throws {
        let (viewer, canvas, model, container) = try await Self.open("a.swift", files: ["a.swift": Self.lines(200, width: 120),
                                                                                        "b.swift": Self.lines(3)])
        defer { withExtendedLifetime((model, container)) {} }
        let ctl = viewer.canvasController
        let src: any ZeroKitTouchTextSource = ctl
        let text = Self.lines(200, width: 120) as NSString
        #expect(src.textStart == ZeroKitTextLocation(row: "0", offset: 0))
        #expect(src.textEnd == ZeroKitTextLocation(row: "0", offset: text.length))
        let line5 = text.range(of: "let value5 =")
        let a = ZeroKitTextLocation(row: "0", offset: line5.location), b = ZeroKitTextLocation(row: "0", offset: NSMaxRange(line5))
        #expect(src.documentText(from: b, to: a) == "let value5 =")
        #expect(src.textLocation(a, movedBy: line5.length) == b)
        #expect(src.textDistance(from: b, to: a) == -line5.length)
        #expect(src.textLocation(src.textEnd!, movedBy: 1) == nil)

        let before = try #require(src.textRects(from: a, to: b).first).rect
        let press = try #require(src.textLocation(atViewPoint: CGPoint(x: before.minX + 1, y: before.midY)))
        #expect(press == a)
        ctl.setExternalScrolling(true)
        ctl.setExternalOffset(x: 30, y: 40)
        try Self.frame(canvas, ctl)
        #expect(src.drawnContentOffset == CGVector(dx: 30, dy: 40))
        let after = try #require(src.textRects(from: a, to: b).first).rect
        #expect(abs(after.minX + 30 - before.minX) < 0.5 && abs(after.minY + 40 - before.minY) < 0.5)
        #expect(abs(after.width - before.width) < 0.5)

        src.setTouchSelection(from: b, to: a)
        #expect(src.touchSelection?.start == a && src.touchSelection?.text == "let value5 =")
        #expect(ctl.textSelection.hasSelection)
        #expect(ctl.selectedText() == "let value5 =")
        let generation = src.touchSelectionGeneration
        model.filePanel.open(FileRef(machineId: "m1", scope: .workspace("ws1"), path: "b.swift"), preview: false)
        if let p = model.filePanel.pendingOpen { viewer.open(p) }
        try await Self.until("b.swift") {
            if case .text(let lines, _, _, _, _)? = viewer.activeTab?.content { return lines.count == 3 }
            return false
        }
        try Self.frame(canvas, ctl)
        #expect(src.touchSelection == nil)
        #expect(src.touchSelectionGeneration != generation)
    }
}

/// Files whose every read fails with an error a retry may get past.
/// Every read is audio or video of `mime`.
final class MediaFilesAPI: FilesAPI, @unchecked Sendable {
    let mime: String
    init(mime: String) { self.mime = mime }

    func fileTree(machineId: String, scope: FileScope) -> (any FileTreeHandle)? { nil }

    func filesResolve(machineId: String, link: String, workspaceId: String?, terminalId: String?, conversationId: String?) async throws -> ResolvedFile {
        throw FilesError(code: "not_found", message: link)
    }

    func filesStat(machineId: String, scope: FileScope, path: String) async throws -> FileStat {
        FileStat(kind: "file", size: 4096, revision: "r1")
    }

    func filesRead(machineId: String, scope: FileScope, path: String, offset: UInt64, maxBytes: UInt64?, revision: String?) async throws -> FileChunk {
        FileChunk(root: FileRoot(scope: scope, dir: nil), path: path, kind: "media", mime: mime, size: 4096, revision: "r1", offset: 0,
                  nextOffset: 0, eof: false)
    }

    func watchFile(machineId: String, scope: FileScope, path: String) -> (any FileWatchHandle)? { nil }
}

final class FailingFilesAPI: FilesAPI, @unchecked Sendable {
    var reads = 0

    func fileTree(machineId: String, scope: FileScope) -> (any FileTreeHandle)? { nil }

    func filesResolve(machineId: String, link: String, workspaceId: String?, terminalId: String?, conversationId: String?) async throws -> ResolvedFile {
        throw FilesError(code: "timeout", message: link)
    }

    func filesStat(machineId: String, scope: FileScope, path: String) async throws -> FileStat {
        throw FilesError(code: "timeout", message: path)
    }

    func filesRead(machineId: String, scope: FileScope, path: String, offset: UInt64, maxBytes: UInt64?, revision: String?) async throws -> FileChunk {
        reads += 1
        throw FilesError(code: "timeout", message: path)
    }

    func watchFile(machineId: String, scope: FileScope, path: String) -> (any FileWatchHandle)? { nil }
}
#endif
