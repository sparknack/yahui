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
                     failing: FailingFilesAPI? = nil,
                     idiom: ZeroKitInputIdiom = .touch) async throws -> (ZeroKitViewerController, ZeroKitCanvasView, AppModel, ZeroKitViewerContainerView) {
        let model = AppModel(storage: MemoryStorage())
        let mock = MockViewerFilesAndGitAPI(files: files, oldSide: oldSide, newSide: newSide)
        model.filesOverride = failing ?? mock
        model.gitOverride = mock
        let viewer = ZeroKitViewerController(model: model)
        viewer.canvasController.inputIdiom = idiom
        let container = try ZeroKitViewerContainerView(controller: viewer)
        container.frame = NSRect(origin: .zero, size: CGSize(width: 390, height: 600))
        container.layoutSubtreeIfNeeded()
        model.filePanel.open(FileRef(machineId: "m1", scope: .workspace("ws1"), path: path), preview: false)
        if let p = model.filePanel.pendingOpen { viewer.open(p) }
        try await Task.sleep(for: .milliseconds(80))
        _ = try container.canvasView.captureHeadlessSnapshot(scaleOverride: 2.0)
        return (viewer, container.canvasView, model, container)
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
        try await Task.sleep(for: .milliseconds(80))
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
        try await Task.sleep(for: .milliseconds(80))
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
            try await Task.sleep(for: .milliseconds(80))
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
}

/// Files whose every read fails with an error a retry may get past.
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
