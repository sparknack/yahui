import Foundation
import Testing
@testable import AppState

/// Settings › Appearance › Renderer: what draws chat panes and the file viewer.
@MainActor
@Suite("Rendering engine setting")
struct RenderingEngineTests {
    /// Nothing but the setting picks the renderer: without a saved choice, chat panes and the viewer
    /// are ZeroKit on the Mac, whatever the build or its environment; a store built without a model agrees.
    @Test func defaultIsZeroKitForChatAndViewer() {
        #expect(RenderingEngine.standard == .zerokit)
        #expect(ChatStore(storage: MemoryStorage()).renderer(machineId: "m1", paneId: "p1") == .zerokit)
        #expect(FilePanelStore(storage: MemoryStorage()).viewerRenderer == .zerokit)
        let m = AppModel(storage: MemoryStorage())
        #expect(m.chatRenderer("m1", "p1") == .zerokit)
        #expect(m.filePanel.viewerRenderer == .zerokit)
        #expect(m.preferences.renderingEngine == .zerokit)
    }

    /// A saved choice stays what was saved; a saved value this build does not know is the default (the Mac's).
    @Test func savedChoiceStaysAndUnknownIsTheDefault() {
        let storage = MemoryStorage()
        let m = AppModel(storage: storage)
        m.preferences.renderingEngine = .web
        #expect(m.chatRenderer("m1", "p1") == .web)
        #expect(m.filePanel.viewerRenderer == .web)

        let again = AppModel(storage: storage)
        #expect(again.preferences.renderingEngine == .web)
        #expect(again.chatRenderer("m1", "p2") == .web)
        #expect(again.filePanel.viewerRenderer == .web)
        again.preferences.renderingEngine = .zerokit
        #expect(AppModel(storage: storage).chatRenderer("m1", "p1") == .zerokit)

        let later = MemoryStorage()
        later.set(Data(#""later""#.utf8), forKey: PreferenceKey.renderingEngine)
        #expect(AppPreferences(storage: later).renderingEngine == .zerokit)
        #expect(AppModel(storage: later).chatRenderer("m1", "p1") == .zerokit)
    }

    /// A pane's own renderer is offered only with the ZeroKit setting and "Show frame rate" on. While offered, a
    /// pane's choice wins until the setting changes; the change drops every pane's choice (side by side too) and
    /// sets the viewer. Own choices are never saved.
    @Test func ownChoicesLastUntilTheSettingChanges() {
        let storage = MemoryStorage()
        let m = AppModel(storage: storage)
        m.preferences.showFrameRate = true
        #expect(m.offersChatRendererSwitch)
        m.toggleChatRenderer("m1", "p1")
        m.toggleChatSplitRenderer("m1", "p2")
        m.filePanel.toggleViewerRenderer()
        #expect(m.chatRenderer("m1", "p1") == .web)
        #expect(m.chatRenderer("m1", "p2") == .split)
        #expect(m.chatRenderer("m1", "p3") == .zerokit)
        #expect(m.filePanel.viewerRenderer == .web)
        #expect(AppModel(storage: storage).chatRenderer("m1", "p1") == .zerokit, "a pane's own choice is not saved")
        #expect(AppModel(storage: storage).filePanel.viewerRenderer == .zerokit, "nor the viewer's")

        m.preferences.renderingEngine = .web
        #expect(m.chats.renderers.isEmpty)
        #expect(m.chatRenderer("m1", "p1") == .web)
        #expect(m.chatRenderer("m1", "p2") == .web, "side by side is dropped too")
        #expect(m.filePanel.viewerRenderer == .web)

        m.preferences.renderingEngine = .zerokit
        #expect(m.chatRenderer("m1", "p2") == .zerokit)
        m.toggleChatRenderer("m1", "p2")
        #expect(m.chatRenderer("m1", "p2") == .web, "the pane switches on its own again")
    }

    /// Without "Show frame rate", or with the web setting, a pane has no renderer of its own: the toggles do
    /// nothing, and a pane that was switched or compared is drawn by the setting again as soon as the switch is no
    /// longer offered. Before: every chat pane offered the switch and the comparison, whatever the settings.
    @Test func aPanesOwnRendererIsOfferedOnlyWithZeroKitAndTheFrameRate() {
        let m = AppModel(storage: MemoryStorage())
        #expect(!m.offersChatRendererSwitch, "the frame rate is off by default")
        m.toggleChatRenderer("m1", "p1")
        m.toggleChatSplitRenderer("m1", "p2")
        #expect(m.chats.renderers.isEmpty)
        #expect(m.chatRenderer("m1", "p1") == .zerokit)
        #expect(m.chatRenderer("m1", "p2") == .zerokit)

        m.preferences.showFrameRate = true
        m.toggleChatRenderer("m1", "p1")
        m.toggleChatSplitRenderer("m1", "p2")
        #expect(m.chatRenderer("m1", "p1") == .web)
        #expect(m.chatRenderer("m1", "p2") == .split)
        m.preferences.showFrameRate = false
        #expect(m.chatRenderer("m1", "p1") == .zerokit)
        #expect(m.chatRenderer("m1", "p2") == .zerokit)

        m.preferences.showFrameRate = true
        m.preferences.renderingEngine = .web
        #expect(!m.offersChatRendererSwitch)
        m.toggleChatRenderer("m1", "p1")
        #expect(m.chatRenderer("m1", "p1") == .web)
    }

    /// Show frame rate: off by default, kept under its own key, the rest of the appearance untouched.
    @Test func showFrameRateIsOffByDefaultAndPersists() {
        let storage = MemoryStorage()
        let p = AppPreferences(storage: storage)
        #expect(!p.showFrameRate)
        p.showFrameRate = true
        #expect(AppPreferences(storage: storage).showFrameRate)
        #expect(storage.data(forKey: PreferenceKey.appearance) == nil)
        AppPreferences(storage: storage).showFrameRate = false
        #expect(!AppPreferences(storage: storage).showFrameRate)
    }

    @Test func labels() {
        #expect(L10n.t("settings.renderer") == "Renderer")
        #expect(RenderingEngine.allCases.map(\.name) == ["Web", "ZeroKit"])
        #expect(L10n.t("settings.showFrameRate") == "Show frame rate")
    }
}
