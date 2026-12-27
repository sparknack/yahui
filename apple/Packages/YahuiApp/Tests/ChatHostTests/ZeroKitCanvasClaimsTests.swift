import AppState
import CoreGraphics
import Foundation
import Testing
@testable import ChatHost
#if os(macOS)
import AppKit
import ZeroKitCore
import ZeroKitMac

/// A view of one controller: its canvas counts the frames asked of it; it notes whether it holds the controller.
@MainActor private final class FakeClaimant: ZeroKitCanvasClaimant {
    let host: RecordingCanvasHost
    var holds = false
    init() throws { host = RecordingCanvasHost(try ZeroKitCanvasView(frame: NSRect(x: 0, y: 0, width: 400, height: 300))) }
    var claimedCanvas: (any ZeroKitCanvasHost)? { host }
    func holdChanged(_ on: Bool) { holds = on }
}

/// The two layouts' views of one chat or viewer for a moment (a foldable iPhone unfolded or folded, an iPad window
/// resized across the width that changes the layout): the newest view holds the controller and draws it.
@Suite("ZeroKit canvas claims") @MainActor
struct ZeroKitCanvasClaimsTests {
    /// The new layout's view claims, the old one updates again and is taken down: the new view's canvas keeps the
    /// controller and was asked for a frame; the old view's update took nothing back.
    @Test func anOlderViewUpdatingAgainTakesNothingBack() throws {
        _ = NSApplication.shared
        let chat = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        let old = try FakeClaimant(), new = try FakeClaimant()
        chat.canvasClaims.claim(old)
        chat.canvasClaims.claim(new)
        let frames = new.host.renderRequests
        chat.canvasClaims.claim(old)
        chat.canvasClaims.release(old)
        #expect(chat.canvasHost === new.host && new.holds && !old.holds)
        #expect(frames > 0, "a frame was asked of the new view's canvas as it took the chat")
    }

    /// The newer view goes while the older one remains: the older one holds the controller at once and is asked for
    /// a frame, without an update of its own.
    @Test func theOlderViewHoldsAtOnceWhenTheNewerGoes() throws {
        _ = NSApplication.shared
        let chat = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        let old = try FakeClaimant(), new = try FakeClaimant()
        chat.canvasClaims.claim(old)
        chat.canvasClaims.claim(new)
        let before = old.host.renderRequests
        chat.canvasClaims.release(new)
        #expect(chat.canvasHost === old.host && old.holds && !new.holds)
        #expect(old.host.renderRequests > before)
        chat.canvasClaims.release(old)
        #expect(chat.canvasHost == nil && !old.holds)
    }

    /// The same for the file viewer's canvas.
    @Test func theViewerFollowsTheNewestView() throws {
        _ = NSApplication.shared
        let viewer = ZeroKitViewerCanvasController()
        let old = try FakeClaimant(), new = try FakeClaimant()
        viewer.canvasClaims.claim(old)
        viewer.canvasClaims.claim(new)
        viewer.canvasClaims.claim(old)
        viewer.canvasClaims.release(old)
        #expect(viewer.canvasHost === new.host && new.host.renderRequests > 0)
        viewer.canvasClaims.claim(old)
        viewer.canvasClaims.release(new)
        #expect(viewer.canvasHost === old.host && old.holds)
    }
}
#endif
