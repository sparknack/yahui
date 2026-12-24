import AppState
import CoreGraphics
import DesignSystem
import Foundation
import Testing
@testable import ChatHost
#if os(macOS)
import AppKit
import ZeroKitCore
import ZeroKitMac
#endif

/// The pieces of the touch chat's viewer, menus and settings that are decided by the shared controller.
@MainActor
struct ZeroKitTouchFeatureTests {
    private static func image(_ id: String, _ name: String) -> String {
        #"{"type":"image","name":""# + name + #"","content":{"id":""# + id + #"","version":"1","size":64,"mime":"image/png"}}"#
    }

    private static func text(_ s: String) -> String { #"{"type":"text","body":{"text":""# + s + #""}}"# }

    #if os(macOS)
    /// A conversation laid out once at a phone's width: a question with an image, an answer with two images around
    /// its text and a link to a page and to a file.
    private static func laidOut() throws -> (ZeroKitChatController, [HitRegion]) {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        let upserts = [
            #"{"id":"u1","position":"100","revision":"1","kind":"user_message","blocks":["# + text("Look at this") + "," + image("c1", "first.png") + "]}",
            #"{"id":"a1","position":"200","revision":"1","kind":"assistant_message","phase":"answer","blocks":["#
                + text("Before") + "," + image("c2", "before.png") + "," + text("After") + "," + image("c3", "after.png") + ","
                + text("See [the notes](https://relay.example.com/notes) and [plan](src/plan.rs).") + "]}",
        ]
        controller.applyPush(.apply(headerJSON: #"{"info":{"title":"Media","cwd":"/Users/example/src/kingfish"}}"#, upserts: upserts, removed: []))
        let canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: CGSize(width: 390, height: 1400)))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        controller.snapToLatest()
        let snap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        return (controller, snap.scene.hitRegions)
    }

    /// The viewer pages through every image of the conversation in its order, loaded or not, and opens at the one
    /// tapped; the Mac's viewer keeps only what can be shown now (none here: nothing loads without a session).
    @Test func viewerSequenceIsTheConversationsImagesInOrder() throws {
        let (controller, _) = try Self.laidOut()
        #expect(controller.mediaEntries().map(\.id) == ["img:u1:1", "img:a1:1", "img:a1:3"])
        #expect(controller.mediaEntries().map(\.title) == ["first.png", "before.png", "after.png"])
        var opened: (ids: [String], index: Int)?
        controller.onPresentMedia = { entries, index in opened = (entries.map(\.id), index) }
        var macOpened = false
        controller.onPresentMediaModal = { _, _ in macOpened = true }
        controller.openMediaModal(hitId: "img:a1:3")
        #expect(opened?.ids == ["img:u1:1", "img:a1:1", "img:a1:3"])
        #expect(opened?.index == 2)
        #expect(!macOpened)
        controller.onPresentMedia = nil
        controller.openMediaModal(hitId: "img:a1:3")
        #expect(!macOpened)
    }

    /// A long press on a link shows the link's menu, built by `LinkRules.menu` for its target; on a message's text,
    /// none (the press selects).
    @Test func linkMenuFollowsTheLinkRules() throws {
        let (controller, regions) = try Self.laidOut()
        let links = regions.compactMap { r -> String? in
            if case .link(let raw)? = controller.touchMenuTarget(hitId: r.id) { return raw }
            return nil
        }
        #expect(links.contains("https://relay.example.com/notes"))
        #expect(links.contains("src/plan.rs"))
        #expect(controller.touchMenuTarget(hitId: "msg:a1") == nil)

        let page = controller.linkMenu("https://relay.example.com/notes")
        #expect(page.items == LinkRules.menu(LinkRules.classify(page.raw, forwards: { _ in false }), forwardExists: false))
        #expect(page.items.first == .copyAddress)
        #expect(page.address == "https://relay.example.com/notes")
        #expect(!page.isFile)
        let file = controller.linkMenu("src/plan.rs")
        #expect(file.items == [.copyAddress, .openFile])
        #expect(file.isFile)
        #expect(file.address == "/Users/example/src/kingfish/src/plan.rs")
        #expect(file.title == LinkRules.title("src/plan.rs"))
    }
    #endif

    /// The selection's copy items: the plain variant only while Copy gives Markdown, the message's when the
    /// selection starts in one, its plain variant only when that differs.
    @Test func selectionCopyItems() {
        #expect(ZeroKitChatController.touchCopyItems(copyMarkdown: true, message: nil) == [.selectionPlain])
        #expect(ZeroKitChatController.touchCopyItems(copyMarkdown: false, message: nil) == [])
        #expect(ZeroKitChatController.touchCopyItems(copyMarkdown: true, message: ("a b", "a **b**")) == [.selectionPlain, .message, .messagePlain])
        #expect(ZeroKitChatController.touchCopyItems(copyMarkdown: true, message: ("a b", "a b")) == [.selectionPlain, .message])
        #expect(ZeroKitChatController.touchCopyItems(copyMarkdown: false, message: ("a b", "a **b**")) == [.message])
        #expect(ZeroKitTouchCopyItem.message.title == "Copy Message")
    }

    /// Every chat setting reaches the controller from the preferences; a change is reported once, so the host draws.
    @Test func chatSettingsReachTheController() {
        let preferences = AppPreferences(storage: MemoryStorage())
        preferences.showMessageTimes = true
        preferences.showCopyFinal = true
        preferences.showUnrenderable = true
        preferences.showHooks = true
        preferences.dimCompacted = false
        preferences.autoDismissTasks = true
        let settings = ZeroKitChatSettings(preferences)
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        #expect(settings.apply(to: controller))
        #expect(controller.showMessageTimes && controller.showCopyFinal && controller.showUnrenderable && controller.showHooks)
        #expect(!controller.dimCompacted)
        #expect(controller.autoDismissTasks)
        #expect(!settings.apply(to: controller))
        #expect(!settings.forSubagent.autoDismissTasks)
        preferences.showMessageTimes = false
        #expect(ZeroKitChatSettings(preferences).apply(to: controller))
        #expect(!controller.showMessageTimes)
    }

    /// The window's chat text size (⌘+ on a keyboard, View › Increase Text Size) reaches a touch chat, which is given
    /// only the settings: the next frame is drawn at it.
    @Test func theChatTextSizeReachesTheController() {
        let preferences = AppPreferences(storage: MemoryStorage())
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        ZeroKitChatSettings(preferences).apply(to: controller)
        #expect(controller.zoomPercent == 100)
        preferences.setChatZoomPercent(130)
        #expect(ZeroKitChatSettings(preferences).apply(to: controller), "a change of size draws again")
        #expect(controller.zoomPercent == 130)
        #expect(!ZeroKitChatSettings(preferences).apply(to: controller))
    }
}
