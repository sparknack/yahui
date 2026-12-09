import Foundation
import Testing
@testable import AppState

// The design-conformance fixes whose logic lives in AppState:
// captions, tab subtitles, the status popover's
// machine lines, the Dock badge, the appearance toggles, keyed copy.

@Suite("Design conformance") @MainActor
struct ConformanceTests {
    @Test func workspaceRowsHaveNoCaption() {
        let ws = SidebarRow(id: "w", kind: .workspace, title: "ux-w1", subtitle: "ux-w1")
        #expect(SidebarCaption.of(ws, showAgentStatus: true) == nil, "the branch caption is gone")
        let main = SidebarRow(id: "w0", kind: .workspace, title: "repo", subtitle: "main")
        #expect(SidebarCaption.of(main, showAgentStatus: true) == nil)
    }

    @Test func agentCaptionIsLowerCaseAndGated() {
        let working = SidebarRow(id: "a", kind: .agent, title: "Claude", subtitle: "yahui",
                                 status: SidebarRowStatus(state: "working", attention: false, terminalId: "t"))
        #expect(SidebarCaption.of(working, showAgentStatus: true) == "yahui · working")
        #expect(SidebarCaption.of(working, showAgentStatus: false) == "yahui", "Show agent status off")
        let blocked = SidebarRow(id: "b", kind: .agent, title: "Pi", subtitle: "gw",
                                 status: SidebarRowStatus(state: "blocked", attention: true, terminalId: "t"))
        #expect(SidebarCaption.of(blocked, showAgentStatus: true) == "gw · needs you")
        let machine = SidebarRow(id: "m", kind: .machine, title: "mac", subtitle: "2 runtimes")
        #expect(SidebarCaption.of(machine, showAgentStatus: true) == "2 runtimes")
    }

    @Test func tabSubtitle() {
        #expect(TabSubtitle.of(tabLabel: "1", paneTitle: nil, directory: "~/src", hiddenPanes: 0) == "~/src")
        #expect(TabSubtitle.of(tabLabel: "1", paneTitle: "tests", directory: "~/src", hiddenPanes: 0) == "tests")
        #expect(TabSubtitle.of(tabLabel: "tests", paneTitle: "tests", directory: "~/src", hiddenPanes: 0) == "~/src",
                "a pane title equal to the tab's falls back to the directory")
        #expect(TabSubtitle.of(tabLabel: "1", paneTitle: nil, directory: "~", hiddenPanes: 2) == "~ · +2 panes")
        #expect(TabSubtitle.of(tabLabel: "1", paneTitle: nil, directory: nil, hiddenPanes: 1) == "+1 pane")
        #expect(TabSubtitle.of(tabLabel: "1", paneTitle: " ", directory: nil, hiddenPanes: 0) == nil)
    }

    @Test func statusPopoverMachineLines() {
        let lines = MachineRouteLine.lines([
            MachineInfo(id: "a", label: "mbp", reachable: true, link: "online"),
            MachineInfo(id: "b", label: "box", reachable: false, link: "reconnecting"),
            MachineInfo(id: "c", label: "gpu", reachable: false)
        ])
        #expect(lines.map(\.route) == ["Connected", "Reconnecting…", "Offline"])
        #expect(lines.map(\.reconnecting) == [false, true, false])
    }

    @Test func dockBadgeCountsTerminalsThatWait() {
        var c = CatalogSnapshot(machineId: "m", revision: "1", stale: false, runtimes: [], workspaces: [], tabs: [], panes: [],
                                terminals: [])
        #expect(NeedsYouBadge.label([c]) == nil)
        c.terminals = [TerminalInfo(id: "t1", runtimeId: "r", label: "a", live: true, status: "blocked"),
                       TerminalInfo(id: "t2", runtimeId: "r", label: "b", live: true, status: "working"),
                       TerminalInfo(id: "t3", runtimeId: "r", label: "c", live: true, status: "error")]
        #expect(NeedsYouBadge.label([c, c]) == "4")
    }

    @Test func appearanceTogglesPersistAndDecideTheInspectorAtLaunch() {
        let storage = MemoryStorage()
        let m = AppModel(storage: storage)
        #expect(m.preferences.showAgentStatus && !m.preferences.showInspectorOnLaunch)
        m.window.inspectorVisible = true
        let m2 = AppModel(storage: storage)
        #expect(!m2.window.inspectorVisible, "the inspector is closed at launch unless the toggle is on")
        m2.preferences.showInspectorOnLaunch = true
        m2.preferences.showAgentStatus = false
        let m3 = AppModel(storage: storage)
        #expect(m3.window.inspectorVisible && !m3.preferences.showAgentStatus)
    }

    @Test func showUnrenderableIsOffByDefaultAndPersists() {
        let storage = MemoryStorage()
        let m = AppModel(storage: storage)
        #expect(!m.preferences.showUnrenderable, "the chat hides what Yahui can't display by default")
        m.preferences.showUnrenderable = true
        #expect(AppModel(storage: storage).preferences.showUnrenderable)
        let m2 = AppModel(storage: storage)
        m2.preferences.showUnrenderable = false
        #expect(!AppModel(storage: storage).preferences.showUnrenderable)
        // Per device: kept with the other appearance toggles, in local preferences only.
        #expect(storage.values.keys.contains(PreferenceKey.appearance))
    }

    /// Show hook events: off by default (hook events hidden), kept per device with the other
    /// appearance toggles; an appearance saved before the setting hides them and keeps its toggles.
    @Test func showHooksIsOffByDefaultAndPersists() {
        let storage = MemoryStorage()
        storage.set(Data(#"{"showAgentStatus":false,"showCopyFinal":true}"#.utf8), forKey: PreferenceKey.appearance)
        let p = AppModel(storage: storage).preferences
        #expect(!p.showHooks, "hook events are hidden by default")
        #expect(p.showCopyFinal && !p.showAgentStatus)
        p.showHooks = true
        let q = AppModel(storage: storage).preferences
        #expect(q.showHooks && q.showCopyFinal && !q.showAgentStatus)
        q.showHooks = false
        #expect(!AppModel(storage: storage).preferences.showHooks)
        #expect(!AppModel(storage: MemoryStorage()).preferences.showHooks)
        #expect(L10n.t("settings.showHooks") == "Show hook events")
    }

    /// The chat's settings: all off by default, each kept,
    /// and an appearance saved before them keeps its toggles.
    @Test func chatSettingsAreOffByDefaultAndPersist() {
        let storage = MemoryStorage()
        storage.set(Data(#"{"showAgentStatus":false,"showUnrenderable":true}"#.utf8), forKey: PreferenceKey.appearance)
        let m = AppModel(storage: storage)
        let p = m.preferences
        #expect(!p.showMessageTimes && !p.keepInnerScroll && !p.scrollToBottomOnSend && !p.showCopyFinal)
        #expect(!p.showAgentStatus && p.showUnrenderable)
        p.showMessageTimes = true
        p.keepInnerScroll = true
        p.scrollToBottomOnSend = true
        p.showCopyFinal = true
        let q = AppModel(storage: storage).preferences
        #expect(q.showMessageTimes && q.keepInnerScroll && q.scrollToBottomOnSend && q.showCopyFinal)
        #expect(!q.showAgentStatus && q.showUnrenderable)
        q.keepInnerScroll = false
        #expect(!AppModel(storage: storage).preferences.keepInnerScroll)
    }

    /// Compacted messages greyed: on by default (the look before the setting), kept when turned off,
    /// and an appearance saved before the setting keeps them greyed.
    @Test func dimCompactedIsOnByDefaultAndPersists() {
        let storage = MemoryStorage()
        storage.set(Data(#"{"showAgentStatus":false,"showCopyFinal":true}"#.utf8), forKey: PreferenceKey.appearance)
        let p = AppModel(storage: storage).preferences
        #expect(p.dimCompacted && p.showCopyFinal && !p.showAgentStatus)
        p.dimCompacted = false
        let q = AppModel(storage: storage).preferences
        #expect(!q.dimCompacted && q.showCopyFinal)
        #expect(L10n.t("settings.dimCompacted") == "Grey out compacted messages")
    }

    /// Message width: four presets, Standard by default (the width before the setting), kept when
    /// changed, in the page's meta by name; a preset this build does not know takes the default
    /// and keeps the other toggles.
    @Test func messageWidthIsStandardByDefaultAndPersists() {
        let storage = MemoryStorage()
        storage.set(Data(#"{"showAgentStatus":false}"#.utf8), forKey: PreferenceKey.appearance)
        let p = AppModel(storage: storage).preferences
        #expect(p.messageWidth == .standard && !p.showAgentStatus)
        #expect(MessageWidth.allCases.map(\.rawValue) == ["narrow", "standard", "wide", "full"])
        #expect(MessageWidth.allCases.map(\.name) == ["Narrow", "Standard", "Wide", "Full"])
        p.messageWidth = .wide
        #expect(AppModel(storage: storage).preferences.messageWidth == .wide)
        storage.set(Data(#"{"showAgentStatus":false,"messageWidth":"huge","dimCompacted":false}"#.utf8), forKey: PreferenceKey.appearance)
        let q = AppModel(storage: storage).preferences
        #expect(q.messageWidth == .standard && !q.dimCompacted && !q.showAgentStatus)
        #expect(L10n.t("settings.messageWidth") == "Message width")
    }

    /// Copy selections as Markdown: on by default, kept when turned off, and an appearance saved
    /// before the setting copies Markdown and keeps its other toggles.
    @Test func copyMarkdownIsOnByDefaultAndPersists() {
        let storage = MemoryStorage()
        storage.set(Data(#"{"showAgentStatus":false,"showCopyFinal":true}"#.utf8), forKey: PreferenceKey.appearance)
        let p = AppModel(storage: storage).preferences
        #expect(p.copyMarkdown && p.showCopyFinal && !p.showAgentStatus)
        p.copyMarkdown = false
        let q = AppModel(storage: storage).preferences
        #expect(!q.copyMarkdown && q.showCopyFinal && !q.showAgentStatus)
        q.copyMarkdown = true
        #expect(AppModel(storage: storage).preferences.copyMarkdown)
        #expect(AppModel(storage: MemoryStorage()).preferences.copyMarkdown)
        #expect(L10n.t("settings.copyMarkdown") == "Copy selections as Markdown")
        #expect(L10n.t("chat.copyPlainText") == "Copy as Plain Text")
    }

    /// Finished tasks dismissed by themselves: off by default, kept when turned on,
    /// and an appearance saved before the setting keeps its other toggles.
    @Test func autoDismissTasksIsOffByDefaultAndPersists() {
        let storage = MemoryStorage()
        storage.set(Data(#"{"showAgentStatus":false,"dimCompacted":false}"#.utf8), forKey: PreferenceKey.appearance)
        let p = AppModel(storage: storage).preferences
        #expect(!p.autoDismissTasks && !p.dimCompacted && !p.showAgentStatus)
        p.autoDismissTasks = true
        let q = AppModel(storage: storage).preferences
        #expect(q.autoDismissTasks && !q.dimCompacted)
        q.autoDismissTasks = false
        #expect(!AppModel(storage: storage).preferences.autoDismissTasks)
        #expect(L10n.t("settings.autoDismissTasks") == "Dismiss finished tasks automatically")
    }

    @Test func appearanceSavedWithoutTheChatToggleKeepsTheOthers() {
        // What a build before the toggle saved: the sidebar toggles survive, the new one takes its default.
        let storage = MemoryStorage()
        storage.set(Data(#"{"showAgentStatus":false,"showInspectorOnLaunch":true}"#.utf8), forKey: PreferenceKey.appearance)
        let p = AppModel(storage: storage).preferences
        #expect(!p.showAgentStatus && p.showInspectorOnLaunch && !p.showUnrenderable)
    }

    @Test func showUnrenderableWording() {
        #expect(L10n.t("settings.showUnrenderable") == "Show items Yahui can't display")
        #expect(L10n.t("settings.sectionChat") == "Chat")
        #expect(L10n.t("settings.showUnrenderableDetail").hasSuffix("Requests and errors always show."))
    }

    @Test func copyIsKeyedAndHasNoShellCommands() {
        #expect(!L10n.t("empty.detail.noInviteMessage").contains("`"), "no shell commands")
        #expect(L10n.t("plate.connecting").hasSuffix("…") && L10n.t("plate.loading").hasSuffix("…"))
        #expect(L10n.t("settings.shortcutRecord") == "Press keys…")
        for key in L10n.table.keys where key.hasPrefix("plate.") || key.hasPrefix("inspector.") {
            #expect(!L10n.t(key).contains("("), "\(key): no codes in parentheses")
        }
    }
}
