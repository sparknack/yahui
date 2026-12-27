import Foundation
import Observation

/// Where client preferences live (UserDefaults in the app, memory in tests).
public protocol PreferenceStorage: AnyObject {
    func data(forKey key: String) -> Data?
    func set(_ data: Data?, forKey key: String)
}

extension PreferenceStorage {
    public func load<T: Decodable>(_ type: T.Type, forKey key: String) -> T? {
        data(forKey: key).flatMap { try? JSONDecoder().decode(T.self, from: $0) }
    }

    public func save(_ value: some Encodable, forKey key: String) {
        set(try? JSONEncoder().encode(value), forKey: key)
    }
}

/// UserDefaults-backed preferences (one JSON value per key).
public final class DefaultsStorage: PreferenceStorage {
    private let defaults: UserDefaults

    public init(_ defaults: UserDefaults = .standard) { self.defaults = defaults }

    public func data(forKey key: String) -> Data? { defaults.data(forKey: key) }

    public func set(_ data: Data?, forKey key: String) {
        if let data { defaults.set(data, forKey: key) } else { defaults.removeObject(forKey: key) }
    }
}

/// Preferences in one JSON file (`--prefs-file`): test runs keep the app's
/// preferences in their test area. UserDefaults cannot do that on macOS 26:
/// cfprefsd writes `local.yahui.mac` into the login's real
/// ~/Library/Preferences whatever `CFFIXED_USER_HOME` says, so a test run
/// would otherwise change (or, with `defaults delete`, wipe) the user's
/// own preferences, `setupDone` included. The file is written whole on
/// every change (atomically, 0600); a missing or unreadable file is empty.
public final class FileStorage: PreferenceStorage {
    public let url: URL
    private var values: [String: Data]

    public init(url: URL) {
        self.url = url
        let decoded = (try? Data(contentsOf: url)).flatMap { try? JSONDecoder().decode([String: Data].self, from: $0) }
        values = decoded ?? [:]
    }

    public func data(forKey key: String) -> Data? { values[key] }

    public func set(_ data: Data?, forKey key: String) {
        guard values[key] != data else { return }
        values[key] = data
        let fm = FileManager.default
        try? fm.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true,
                                attributes: [.posixPermissions: 0o700])
        guard let encoded = try? JSONEncoder().encode(values) else { return }
        try? encoded.write(to: url, options: .atomic)
        try? fm.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
    }
}

/// In-memory preferences (tests, previews).
public final class MemoryStorage: PreferenceStorage {
    public private(set) var values: [String: Data] = [:]

    public init() {}

    public func data(forKey key: String) -> Data? { values[key] }
    public func set(_ data: Data?, forKey key: String) { values[key] = data }
}

/// The chat's message width (Settings › Appearance › Chat): how wide the message
/// column (and the composer under it) may grow in a wide pane. The page maps each
/// preset to its column's maximum width (chat.css); the space left on either side
/// is the margin a wide Markdown table may extend into.
public enum MessageWidth: String, Codable, CaseIterable, Identifiable, Sendable {
    case narrow, standard, wide, full
    public var id: String { rawValue }
    public var name: String { L10n.t("settings.messageWidth.\(rawValue)") }
}

/// Settings › Appearance › Renderer (the Mac; the iPhone's chat pane): what draws chat panes and the file
/// viewer, the web page or ZeroKit's Metal canvas. A pane or the viewer can switch for the running session
/// (`ChatStore.renderers`, `FilePanelStore.viewerRenderer`); a change of the setting drops those choices.
public enum RenderingEngine: String, Codable, CaseIterable, Identifiable, Sendable {
    case web, zerokit
    /// The renderer without a saved choice (a saved value this build does not know included): ZeroKit
    /// on the Mac, the web page on the iPhone and the iPad, whose ZeroKit chat is not complete yet.
    #if os(macOS)
    public static let standard: RenderingEngine = .zerokit
    #else
    public static let standard: RenderingEngine = .web
    #endif
    public var id: String { rawValue }
    public var name: String { L10n.t("settings.renderer.\(rawValue)") }
    public var chatRenderer: ChatRenderer { self == .zerokit ? .zerokit : .web }
    public var viewerRenderer: ViewerRenderer { self == .zerokit ? .zerokit : .web }
}

/// Row density (Settings › Appearance › Sidebar, iPhone and iPad): how tall the Home lists'
/// rows are (the iPad's sidebar) and the inspector's Files and Changes rows on touch. The Mac
/// does not offer it.
public enum RowDensity: String, Codable, CaseIterable, Identifiable, Sendable {
    case compact, standard, roomy
    public var id: String { rawValue }
}

/// Settings › Appearance toggles (persisted as one JSON value): the
/// sidebar's, and the chat's (Show items Yahui can't display, hook events, message
/// times, scrolling inside inner areas, scrolling after sending, the copy
/// button after the final answer, copying selections as Markdown, compacted messages greyed, finished tasks
/// dismissed by themselves, the message width). Per device, never sent to
/// the hub; the chat's reach the page in its meta (ChatMeta.json).
@MainActor @Observable public final class AppPreferences {
    struct Saved: Codable, Equatable {
        var showAgentStatus = true
        var showMachineResources = false
        var showInspectorOnLaunch = false
        var showUnrenderable = false
        var showHooks = false
        var hideInputOfMutedPanes = false
        var showInputOnlyInFocusedPane = false
        var showMessageTimes = false
        var keepInnerScroll = false
        var scrollToBottomOnSend = false
        var showCopyFinal = false
        var copyMarkdown = true
        var dimCompacted = true
        var autoDismissTasks = false
        var projectIconsFromGitHub = true
        var showSidebarOnHover = true
        var showHomeFirst = true
        var showBackends = true
        var groupProjects = false
        var markdownTheme = MarkdownTheme.standard
        var messageWidth = MessageWidth.standard
        var reducedPreloadOnCellular = true
        var rowDensity = RowDensity.standard
        /// The composed pane drops switched off (every one is on until switched off).
        var paneDropsOff: Set<PaneDropSetting> = []
        var hiddenUsageAgents: Set<String> = []
        var hiddenUsageGroups: Set<String> = []

        init(showMachineResources: Bool = false, showAgentStatus: Bool = true, showInspectorOnLaunch: Bool = false, showUnrenderable: Bool = false, showHooks: Bool = false,
             hideInputOfMutedPanes: Bool = false, showInputOnlyInFocusedPane: Bool = false,
             showMessageTimes: Bool = false, keepInnerScroll: Bool = false, scrollToBottomOnSend: Bool = false, showCopyFinal: Bool = false,
             copyMarkdown: Bool = true, dimCompacted: Bool = true, autoDismissTasks: Bool = false, projectIconsFromGitHub: Bool = true, showSidebarOnHover: Bool = true, showHomeFirst: Bool = true,
             showBackends: Bool = true, groupProjects: Bool = false, markdownTheme: MarkdownTheme = .standard, messageWidth: MessageWidth = .standard, reducedPreloadOnCellular: Bool = true,
             rowDensity: RowDensity = .standard, paneDropsOff: Set<PaneDropSetting> = [], hiddenUsageAgents: Set<String> = [],
             hiddenUsageGroups: Set<String> = []) {
            self.showMachineResources = showMachineResources
            self.showAgentStatus = showAgentStatus
            self.showInspectorOnLaunch = showInspectorOnLaunch
            self.showUnrenderable = showUnrenderable
            self.showHooks = showHooks
            self.hideInputOfMutedPanes = hideInputOfMutedPanes
            self.showInputOnlyInFocusedPane = showInputOnlyInFocusedPane
            self.showMessageTimes = showMessageTimes
            self.keepInnerScroll = keepInnerScroll
            self.scrollToBottomOnSend = scrollToBottomOnSend
            self.showCopyFinal = showCopyFinal
            self.copyMarkdown = copyMarkdown
            self.dimCompacted = dimCompacted
            self.autoDismissTasks = autoDismissTasks
            self.projectIconsFromGitHub = projectIconsFromGitHub
            self.showSidebarOnHover = showSidebarOnHover
            self.showHomeFirst = showHomeFirst
            self.showBackends = showBackends
            self.groupProjects = groupProjects
            self.markdownTheme = markdownTheme
            self.messageWidth = messageWidth
            self.reducedPreloadOnCellular = reducedPreloadOnCellular
            self.rowDensity = rowDensity
            self.paneDropsOff = paneDropsOff
            self.hiddenUsageAgents = hiddenUsageAgents
            self.hiddenUsageGroups = hiddenUsageGroups
        }

        // A key missing from what an earlier build saved takes its default
        // (the other toggles are kept).
        init(from decoder: any Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            showMachineResources = try c.decodeIfPresent(Bool.self, forKey: .showMachineResources) ?? false
            showAgentStatus = try c.decodeIfPresent(Bool.self, forKey: .showAgentStatus) ?? true
            showInspectorOnLaunch = try c.decodeIfPresent(Bool.self, forKey: .showInspectorOnLaunch) ?? false
            showUnrenderable = try c.decodeIfPresent(Bool.self, forKey: .showUnrenderable) ?? false
            showHooks = try c.decodeIfPresent(Bool.self, forKey: .showHooks) ?? false
            hideInputOfMutedPanes = try c.decodeIfPresent(Bool.self, forKey: .hideInputOfMutedPanes) ?? false
            showInputOnlyInFocusedPane = try c.decodeIfPresent(Bool.self, forKey: .showInputOnlyInFocusedPane) ?? false
            showMessageTimes = try c.decodeIfPresent(Bool.self, forKey: .showMessageTimes) ?? false
            keepInnerScroll = try c.decodeIfPresent(Bool.self, forKey: .keepInnerScroll) ?? false
            scrollToBottomOnSend = try c.decodeIfPresent(Bool.self, forKey: .scrollToBottomOnSend) ?? false
            showCopyFinal = try c.decodeIfPresent(Bool.self, forKey: .showCopyFinal) ?? false
            copyMarkdown = try c.decodeIfPresent(Bool.self, forKey: .copyMarkdown) ?? true
            dimCompacted = try c.decodeIfPresent(Bool.self, forKey: .dimCompacted) ?? true
            autoDismissTasks = try c.decodeIfPresent(Bool.self, forKey: .autoDismissTasks) ?? false
            projectIconsFromGitHub = try c.decodeIfPresent(Bool.self, forKey: .projectIconsFromGitHub) ?? true
            showSidebarOnHover = try c.decodeIfPresent(Bool.self, forKey: .showSidebarOnHover) ?? true
            showHomeFirst = try c.decodeIfPresent(Bool.self, forKey: .showHomeFirst) ?? true
            showBackends = try c.decodeIfPresent(Bool.self, forKey: .showBackends) ?? true
            groupProjects = try c.decodeIfPresent(Bool.self, forKey: .groupProjects) ?? false
            // A preset this build does not know (a later build's) takes the default, the rest kept.
            markdownTheme = (try? c.decodeIfPresent(MarkdownTheme.self, forKey: .markdownTheme)) ?? .standard
            messageWidth = (try? c.decodeIfPresent(MessageWidth.self, forKey: .messageWidth)) ?? .standard
            reducedPreloadOnCellular = try c.decodeIfPresent(Bool.self, forKey: .reducedPreloadOnCellular) ?? true
            rowDensity = (try? c.decodeIfPresent(RowDensity.self, forKey: .rowDensity)) ?? .standard
            // Settings this build does not know (a later build's) are dropped, the rest kept.
            paneDropsOff = Set(((try? c.decodeIfPresent([String].self, forKey: .paneDropsOff)) ?? []).compactMap(PaneDropSetting.init(rawValue:)))
            hiddenUsageAgents = (try? c.decodeIfPresent(Set<String>.self, forKey: .hiddenUsageAgents)) ?? []
            hiddenUsageGroups = (try? c.decodeIfPresent(Set<String>.self, forKey: .hiddenUsageGroups)) ?? []
        }
    }

    /// CPU and memory beneath online machines; hidden views do not poll.
    public var showMachineResources: Bool { didSet { save() } }
    /// Agent rows' captions carry their status ("yahui · working").
    public var showAgentStatus: Bool { didSet { save() } }
    /// The inspector (the right sidebar) opens with the window, whatever it was at quit.
    public var showInspectorOnLaunch: Bool { didSet { save() } }
    /// The chat shows its placeholders for what Yahui cannot draw (unsupported
    /// records, gaps, encrypted thinking, unknown kinds). Off: they are left
    /// out at display time (the page filters; the data still carries them).
    public var showUnrenderable: Bool { didSet { save() } }
    /// The chat shows hook events (`hook` items: "Hook · Stop") where they happened. Off by
    /// default: left out at display time (the page filters; the record and the hooks themselves
    /// are unchanged).
    public var showHooks: Bool { didSet { save() } }
    public var hideInputOfMutedPanes: Bool { didSet { save() } }
    public var showInputOnlyInFocusedPane: Bool { didSet { save() } }

    /// Visibility follows the pane's selection, independent of keyboard focus.
    public func automaticallyHidesInput(paneMuted: Bool, tabMuted: Bool, multiPaneOnTouch: Bool, focused: Bool) -> Bool {
        (hideInputOfMutedPanes && (paneMuted || tabMuted)) ||
            (showInputOnlyInFocusedPane && multiPaneOnTouch && !focused)
    }
    /// The chat shows each message's time under it. Off by default.
    public var showMessageTimes: Bool { didSet { save() } }
    public var markdownTheme: MarkdownTheme { didSet { save() } }
    /// Scrolling inside an inner scroll area of the chat (tool output, code)
    /// stays there: it moves the conversation only once the area is at its
    /// end, the scrolling stopped and the user scrolls again. Off by default
    /// (the scroll then passes on at the end, as the engine does).
    public var keepInnerScroll: Bool { didSet { save() } }
    /// After a message is sent from the chat, the view goes to the bottom
    /// and follows it. Off by default: what the page did before the setting
    /// (it stays where the user reads; it follows only if it was following).
    public var scrollToBottomOnSend: Bool { didSet { save() } }
    /// A copy button after the agent's final message (copies it as
    /// Markdown). Off by default.
    public var showCopyFinal: Bool { didSet { save() } }
    /// "Copy selections as Markdown": copying a selection in the chat (⌘C, Edit › Copy, the
    /// context or edit menu's Copy) puts the selection's Markdown on the pasteboard; off, the
    /// rendered text. "Copy as Plain Text" always gives the rendered text. On by default.
    public var copyMarkdown: Bool { didSet { save() } }
    /// What came before the last context compaction is drawn greyed (dimmer than the rest).
    /// On by default; off: in the same colour as the rest.
    public var dimCompacted: Bool { didSet { save() } }
    /// A finished sub-agent or background task leaves the chat's task strip by itself a few seconds
    /// after it finished, as if dismissed (the page's timer). Off by default.
    public var autoDismissTasks: Bool { didSet { save() } }
    /// A project whose repository is on GitHub shows its owner's avatar (fetched by this device from
    /// github.com, cached here). On by default.
    public var projectIconsFromGitHub: Bool { didSet { save() } }
    /// The collapsed sidebar shows over the panes while the pointer rests at the window's left edge. On by default.
    public var showSidebarOnHover: Bool { didSet { save() } }
    /// Each machine's Home group (workspaces at the home directory) is the first
    /// item of that machine in the sidebar and the Home list; off, it sorts like
    /// any group. On by default.
    public var showHomeFirst: Bool { didSet { save(); onShowHomeFirst?(showHomeFirst) } }
    /// Set by AppModel: passes `showHomeFirst` on to the sidebar store.
    @ObservationIgnored public var onShowHomeFirst: ((Bool) -> Void)?
    /// "Show backends": in the Mac sidebar a machine with more than one runtime is one row per runtime,
    /// the runtime after the machine's name; off, one row holding every runtime's rows. On iPhone and iPad it
    /// says only whether the runtime is written after the machine's name (`shownRuntime`). On by default.
    public var showBackends: Bool { didSet { save() } }
    /// "Group matching projects across machines": a project on several machines is one
    /// Projects entry (the sidebar's Projects filter and section, the iPhone's Projects
    /// tab). Off, every workspace stays under its machine and the Projects view is not
    /// offered. Off by default.
    public var groupProjects: Bool { didSet { save(); onGroupProjects?(groupProjects) } }
    /// Set by AppModel: passes `groupProjects` on to the sidebar store.
    @ObservationIgnored public var onGroupProjects: ((Bool) -> Void)?
    /// How wide the chat's message column may grow (a preset; Standard by default, the width before the setting).
    public var messageWidth: MessageWidth { didSet { save() } }
    public static let chatZoomRange = 70...200
    public private(set) var chatZoomPercent: Int

    public func setChatZoomPercent(_ percent: Int) {
        let clamped = min(Self.chatZoomRange.upperBound, max(Self.chatZoomRange.lowerBound, percent))
        guard clamped != chatZoomPercent else { return }
        chatZoomPercent = clamped
        storage.save(clamped, forKey: PreferenceKey.chatZoom)
    }
    /// Settings › Appearance › Renderer (`RenderingEngine.standard` by default), kept under its own key. A change reaches
    /// AppModel (`onRenderingEngine`): every pane and the viewer take it, their own choices dropped.
    public var renderingEngine: RenderingEngine {
        didSet {
            guard renderingEngine != oldValue else { return }
            storage.save(renderingEngine, forKey: PreferenceKey.renderingEngine)
            onRenderingEngine?(renderingEngine)
        }
    }
    /// Set by AppModel: passes `renderingEngine` on to the chat panes and the file viewer.
    @ObservationIgnored public var onRenderingEngine: ((RenderingEngine) -> Void)?
    /// "Show frame rate" (under Renderer while ZeroKit is chosen): ZeroKit's chat draws its frame rate
    /// at the top right. Off by default: nothing is drawn for it.
    public var showFrameRate: Bool {
        didSet { if showFrameRate != oldValue { storage.save(showFrameRate, forKey: PreferenceKey.showFrameRate) } }
    }
    /// "Fewer preloads on cellular": on cellular, preloading (03.03 §8.2) takes only the hovered pane and
    /// the current tab's other panes; off, the same panes as on Wi-Fi. On by default. Low Data Mode always
    /// takes fewer.
    public var reducedPreloadOnCellular: Bool { didSet { save(); onReducedPreload?() } }
    /// Row density of the Home lists and the inspector's rows on touch (Standard by default).
    public var rowDensity: RowDensity { didSet { save() } }
    /// The composed pane drops offered (Mac and iPad: Settings › Dragging Panes; PaneDrops.swift). All by default: the
    /// ones switched off are kept, so a drop added later is on.
    public var paneDrops: Set<PaneDropSetting> { didSet { save() } }
    /// The agent kinds whose account usage this device does not show (iPhone and iPad: Settings › Account
    /// Usage; AccountUsage.swift). None by default, so an agent kind a source starts to read shows.
    public internal(set) var hiddenUsageAgents: Set<String> { didSet { save() } }
    /// The quota groups whose windows this device does not show, as "<kind>\u{1F}<group>" (Settings › Account Usage
    /// on the Mac, iPhone and iPad; `AccountUsageRules.groupKey`). None by default, so a group a source starts to
    /// read shows. Never synced.
    public internal(set) var hiddenUsageGroups: Set<String> { didSet { save(); onHiddenUsageGroups?() } }
    /// Set by AppModel: the footer's meters follow `hiddenUsageGroups`.
    @ObservationIgnored public var onHiddenUsageGroups: (() -> Void)?
    /// Set by AppModel: preloading plans again.
    @ObservationIgnored public var onReducedPreload: (() -> Void)?

    @ObservationIgnored private let storage: PreferenceStorage

    public init(storage: PreferenceStorage) {
        self.storage = storage
        let zoom = storage.load(Int.self, forKey: PreferenceKey.chatZoom) ?? 100
        chatZoomPercent = Self.chatZoomRange.contains(zoom) ? zoom : 100
        renderingEngine = storage.load(RenderingEngine.self, forKey: PreferenceKey.renderingEngine) ?? .standard
        showFrameRate = storage.load(Bool.self, forKey: PreferenceKey.showFrameRate) ?? false
        let s = storage.load(Saved.self, forKey: PreferenceKey.appearance) ?? Saved()
        showMachineResources = s.showMachineResources
        showAgentStatus = s.showAgentStatus
        showInspectorOnLaunch = s.showInspectorOnLaunch
        showUnrenderable = s.showUnrenderable
        showHooks = s.showHooks
        hideInputOfMutedPanes = s.hideInputOfMutedPanes
        showInputOnlyInFocusedPane = s.showInputOnlyInFocusedPane
        showMessageTimes = s.showMessageTimes
        keepInnerScroll = s.keepInnerScroll
        scrollToBottomOnSend = s.scrollToBottomOnSend
        showCopyFinal = s.showCopyFinal
        copyMarkdown = s.copyMarkdown
        dimCompacted = s.dimCompacted
        autoDismissTasks = s.autoDismissTasks
        projectIconsFromGitHub = s.projectIconsFromGitHub
        showSidebarOnHover = s.showSidebarOnHover
        showHomeFirst = s.showHomeFirst
        showBackends = s.showBackends
        groupProjects = s.groupProjects
        markdownTheme = s.markdownTheme
        messageWidth = s.messageWidth
        reducedPreloadOnCellular = s.reducedPreloadOnCellular
        rowDensity = s.rowDensity
        paneDrops = Set(PaneDropSetting.allCases).subtracting(s.paneDropsOff)
        hiddenUsageAgents = s.hiddenUsageAgents
        hiddenUsageGroups = s.hiddenUsageGroups
    }

    private func save() {
        storage.save(Saved(showMachineResources: showMachineResources, showAgentStatus: showAgentStatus, showInspectorOnLaunch: showInspectorOnLaunch,
                           showUnrenderable: showUnrenderable, showHooks: showHooks,
                           hideInputOfMutedPanes: hideInputOfMutedPanes, showInputOnlyInFocusedPane: showInputOnlyInFocusedPane, showMessageTimes: showMessageTimes, keepInnerScroll: keepInnerScroll,
                           scrollToBottomOnSend: scrollToBottomOnSend, showCopyFinal: showCopyFinal, copyMarkdown: copyMarkdown, dimCompacted: dimCompacted,
                           autoDismissTasks: autoDismissTasks,
                           projectIconsFromGitHub: projectIconsFromGitHub, showSidebarOnHover: showSidebarOnHover,
                           showHomeFirst: showHomeFirst, showBackends: showBackends, groupProjects: groupProjects, markdownTheme: markdownTheme, messageWidth: messageWidth,
                           reducedPreloadOnCellular: reducedPreloadOnCellular, rowDensity: rowDensity,
                           paneDropsOff: Set(PaneDropSetting.allCases).subtracting(paneDrops),
                           hiddenUsageAgents: hiddenUsageAgents, hiddenUsageGroups: hiddenUsageGroups),
                     forKey: PreferenceKey.appearance)
    }
}

/// Preference keys of the app.
public enum PreferenceKey {
    public static let appearance = "yahui.appearance"
    public static let chatZoom = "yahui.chatZoom"
    /// Settings › Appearance › Renderer (AppPreferences.renderingEngine).
    public static let renderingEngine = "yahui.renderingEngine"
    /// Settings › Appearance › Show frame rate (AppPreferences.showFrameRate).
    public static let showFrameRate = "yahui.showFrameRate"
    public static let sidebar = "yahui.sidebar"
    public static let shortcuts = "yahui.shortcuts"
    public static let terminalAppearance = "yahui.terminalAppearance"
    public static let appIcon = "yahui.appIcon"
    public static let lastStart = "yahui.lastStart"
    public static func window(_ id: String) -> String { "yahui.window.\(id)" }
    public static let inviteBookmark = "yahui.inviteBookmark"
    public static let invitePath = "yahui.invitePath"
    public static let chatDrafts = "yahui.chatDrafts"
    /// Finished sub-agents and background tasks dismissed per conversation (ChatStore.dismissedTasks).
    public static let chatDismissedTasks = "yahui.chatDismissedTasks"
    /// The first-launch flow was finished or dismissed (built-in hub only).
    public static let setupDone = "yahui.setupDone"
    /// Settings › Agents and the last tile used per machine (LaunchStore).
    public static let agentLaunch = "yahui.agentLaunch"
    /// Settings › Updates: check and download automatically (UpdateStore; the Mac app).
    public static let updates = "yahui.updates"
    /// The name this device last showed for each machine, by machine id (ConnectionStore).
    public static let machineNames = "yahui.machineNames"
    /// A Herdr address in a chat message jumps without asking ("Don't ask again"; HerdrLinkPreference).
    public static let herdrJumpWithoutAsking = "yahui.herdrJumpWithoutAsking"
}
