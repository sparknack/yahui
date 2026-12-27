import AppState
import Foundation
import Testing
@testable import PaneLayout

/// The chat page's meta carries "Show items Yahui can't display" (the page
/// filters by it; a change reaches the shown chats through `setMeta`).
@Suite("Chat meta") @MainActor
struct ChatMetaTests {
    static func meta(_ m: AppModel) -> [String: Any] {
        let json = ChatMeta.json(model: m, machineId: "m1", paneId: "p1")
        return (try? JSONSerialization.jsonObject(with: Data(json.utf8))) as? [String: Any] ?? [:]
    }

    @Test func carriesMarkdownTheme() {
        let m = AppModel(storage: MemoryStorage())
        #expect((Self.meta(m)["markdownColors"] as? [String: [Int]])?.isEmpty == true)
        m.preferences.markdownTheme = .dracula
        let colors = Self.meta(m)["markdownColors"] as? [String: [Int]]
        #expect(colors?["strong"] == [0xa34d14, 0xffb86c])
        #expect(colors?["h6"] == [0x644ac9, 0xbd93f9])
    }

    @Test func carriesTheSettingOffByDefault() {
        let m = AppModel(storage: MemoryStorage())
        #expect(Self.meta(m)["showUnrenderable"] as? Bool == false)
        m.preferences.showUnrenderable = true
        #expect(Self.meta(m)["showUnrenderable"] as? Bool == true)
    }

    /// Show hook events reaches the page (it leaves `hook` items out while off), off by default.
    @Test func carriesShowHooksOffByDefault() {
        let m = AppModel(storage: MemoryStorage())
        #expect(Self.meta(m)["showHooks"] as? Bool == false)
        m.preferences.showHooks = true
        #expect(Self.meta(m)["showHooks"] as? Bool == true)
    }

    /// Dismiss finished tasks automatically reaches the page (it runs the timer).
    @Test func carriesAutoDismissTasksOffByDefault() {
        let m = AppModel(storage: MemoryStorage())
        #expect(Self.meta(m)["autoDismissTasks"] as? Bool == false)
        m.preferences.autoDismissTasks = true
        #expect(Self.meta(m)["autoDismissTasks"] as? Bool == true)
    }

    /// Copy selections as Markdown reaches the page (its copy listener writes Markdown while on), on by default.
    @Test func carriesCopyMarkdownOnByDefault() {
        let m = AppModel(storage: MemoryStorage())
        #expect(Self.meta(m)["copyMarkdown"] as? Bool == true)
        m.preferences.copyMarkdown = false
        #expect(Self.meta(m)["copyMarkdown"] as? Bool == false)
    }

    /// The message width reaches the page by its preset's name (the page sets the column's maximum width).
    @Test func carriesTheMessageWidthStandardByDefault() {
        let m = AppModel(storage: MemoryStorage())
        #expect(Self.meta(m)["messageWidth"] as? String == "standard")
        m.preferences.messageWidth = .narrow
        #expect(Self.meta(m)["messageWidth"] as? String == "narrow")
    }
}
