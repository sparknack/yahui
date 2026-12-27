import AppState
import AVKit
import CoreGraphics
import DesignSystem
import Foundation
import ImageIO
import Metal
import QuartzCore
import SwiftUI
import ZeroKitCore
#if os(macOS)
import AppKit
import ZeroKitMac
#elseif os(iOS)
import UIKit
import ZeroKitIOS
#endif

// MARK: - Palette

struct ZeroKitViewerPalette {
    let isLight: Bool
    let textPrimary: SIMD4<Float>
    let textPrimaryHex: String
    let textSecondary: SIMD4<Float>
    let line: SIMD4<Float>
    let codeBg: SIMD4<Float>
    let codeHover: SIMD4<Float>
    let link: SIMD4<Float>
    let selection: SIMD4<Float>
    let success: SIMD4<Float>
    let danger: SIMD4<Float>
    let diffAddText: SIMD4<Float>
    let diffRemoveText: SIMD4<Float>
    let diffAddBg: SIMD4<Float>
    let diffRemoveBg: SIMD4<Float>
    let synKeyword: SIMD4<Float>
    let synType: SIMD4<Float>
    let synString: SIMD4<Float>
    let synNumber: SIMD4<Float>
    let synAttribute: SIMD4<Float>
    let synFunction: SIMD4<Float>

    init(theme: Theme, isLight: Bool) {
        self.isLight = isLight
        textPrimary = Self.rgba(theme.color(.text))
        textPrimaryHex = Self.hex(textPrimary)
        textSecondary = Self.rgba(theme.color(.secondary))
        line = Self.rgba(theme.color(.line))
        let baseCode = Self.rgba(theme.color(.code))
        codeBg = baseCode
        codeHover = ZeroKitPalette.shiftOKLabLightness(baseCode, deltaL: isLight ? -0.04 : 0.05)
        link = Self.rgba(theme.color(.link))
        selection = Self.rgba(theme.color(.selection))
        success = Self.rgba(theme.color(.success))
        danger = Self.rgba(theme.color(.danger))
        diffAddText = Self.rgba(theme.color(.diffAddText))
        diffRemoveText = Self.rgba(theme.color(.diffRemoveText))
        diffAddBg = Self.rgba(theme.color(.diffAddBg))
        diffRemoveBg = Self.rgba(theme.color(.diffRemoveBg))
        synKeyword = Self.rgba(theme.color(.ansi05))
        synType = Self.rgba(theme.color(.ansi06))
        synString = Self.rgba(theme.color(.ansi02))
        synNumber = Self.rgba(theme.color(.ansi03))
        synAttribute = Self.rgba(theme.color(.ansi01))
        synFunction = Self.rgba(theme.color(.ansi04))
    }

    static func rgba(_ color: Color) -> SIMD4<Float> { ZeroKitColorShim.srgba(color) }

    static func hex(_ c: SIMD4<Float>) -> String {
        let r = max(0, min(255, Int((c.x * 255).rounded())))
        let g = max(0, min(255, Int((c.y * 255).rounded())))
        let b = max(0, min(255, Int((c.z * 255).rounded())))
        return String(format: "#%02x%02x%02x", r, g, b)
    }

    func syntaxColor(for role: ZeroKitCodeHighlighter.TokenRole) -> SIMD4<Float> {
        switch role {
        case .plain: return textPrimary
        case .keyword: return synKeyword
        case .type: return synType
        case .string: return synString
        case .number: return synNumber
        case .comment: return textSecondary
        case .attribute: return synAttribute
        case .function: return synFunction
        case .diffAdd: return diffAddText
        case .diffRemove: return diffRemoveText
        case .diffHunk: return link
        }
    }
}

private extension SIMD4 where Scalar == Float {
    func withAlpha(_ a: Float) -> SIMD4<Float> { SIMD4<Float>(x, y, z, a) }
}

// MARK: - Tab Content & State

public enum ZeroKitViewerContent {
    case loading(detail: String)
    case text(
        lines: [String],
        language: ZeroKitViewerLanguage.Result,
        sizeBytes: UInt64,
        revision: String?,
        partial: Bool
    )
    case markdown(
        source: String,
        blocks: [ZeroKitMarkdown.Block],
        sizeBytes: UInt64,
        revision: String?
    )
    case diff(
        document: ZeroKitDiffEngine.DiffDocument,
        projection: ZeroKitDiffEngine.Projection,
        expandedFolds: Set<String>,
        status: String,
        section: String,
        language: ZeroKitViewerLanguage.Result
    )
    case image(asset: ZeroKitRasterAsset, sizeBytes: UInt64, mime: String, revision: String?)
    case imageDiff(oldAsset: ZeroKitRasterAsset?, newAsset: ZeroKitRasterAsset?, status: String, oldDetail: String?, newDetail: String?)
    case media(sizeBytes: UInt64, mime: String)
    case message(title: String, detail: String?, code: String?, canRetry: Bool, canOpenExternal: Bool, isClean: Bool)
}

public struct ZeroKitViewerTab: Identifiable {
    public let id: String
    public var file: FileRef
    public var title: String
    public var preview: Bool
    public var isDiff: Bool { file.diff != nil }
    public var diffStatus: String? { file.diff?.status }
    public var line: Int?
    public var column: Int?
    public var scrollY: Float = 0
    public var scrollX: Float = 0
    /// Markdown shows its source (the default) or its preview; saved as `view.mode` (`source`, `preview`).
    public var showMarkdownSource: Bool = true
    /// Word wrap of this tab; nil until it is set (off). Saved as `view.wrap`.
    public var wrap: Bool?
    public var revision: String?
    public var content: ZeroKitViewerContent
}

/// The first line a source view shows (1-based) and how many points it is scrolled past: the saved `view.scroll`
/// (`{line, offset}`), in the encoding both viewers read and write.
struct ZeroKitViewerSourceTop: Equatable {
    var line: Int
    var offset: Int
}

// MARK: - ZeroKitViewerController

@MainActor @Observable
public final class ZeroKitViewerController {
    private static let maxTextBytes: UInt64 = 10 * 1024 * 1024
    private static let maxImageBytes: UInt64 = 20 * 1024 * 1024
    private static let chunkBytes: UInt64 = 262_144

    /// The window's model, held weakly (the window owns both): a read that answers after the model is gone finds nil
    /// and touches nothing.
    @ObservationIgnored public private(set) weak var model: AppModel?
    public let canvasController = ZeroKitViewerCanvasController()
    @ObservationIgnored private var _media: ViewerMedia?
    public var media: ViewerMedia {
        if let m = _media { return m }
        let m = ViewerMedia(model: model) { [weak self] fn, payload in
            self?.handleMediaMessage(fn, payload)
        }
        _media = m
        return m
    }

    public var onToggleMaximize: (() -> Void)?
    public var onCloseRequested: ((String) -> Void)?

    public private(set) var tabs: [ZeroKitViewerTab] = []
    public private(set) var activeTabId: String?
    public private(set) var maximized: Bool = false
    public private(set) var theme: Theme = Theme.system(for: .dark)
    public private(set) var firstFileMs: Double?
    public private(set) var firstDiffMs: Double?
    /// The pane has room for a diff side by side: maximised, or at least `sideBySideMinWidth` wide.
    public private(set) var diffWide = false

    public var findBarVisible: Bool = false
    public var findQuery: String = ""
    public var findMatches: [ZeroKitSearchMatch] = []
    public var findMatchIndex: Int = -1
    #if os(iOS)
    /// Find on touch: open or not, the text searched for and the count (the sheet's menu opens it, the find bar
    /// draws it).
    public let touchFind = ZeroKitTouchFind()
    #endif
    /// Told the current match (from 1) and the count after each search and step (the touch find bar).
    @ObservationIgnored public var onSearchStateChanged: ((Int, Int) -> Void)?
    /// Counts the requests to put the keyboard in the find field (each ⌘F, also with the bar shown).
    public var findFocusSerial = 0
    public var gotoBarVisible: Bool = false
    public var gotoInput: String = ""
    public var statusToast: String?

    /// Per tab, the first line its source view shows, as saved (`view.scroll`).
    @ObservationIgnored var sourceTops: [String: ZeroKitViewerSourceTop] = [:]
    /// The tabs whose source view goes to its saved first line when it is next drawn.
    @ObservationIgnored var pendingSourceTops: Set<String> = []
    @ObservationIgnored private var tabsSnapshotQueued = false

    @ObservationIgnored private var currentOwnerKey: String?
    @ObservationIgnored private var openedSerials: Set<Int> = []
    @ObservationIgnored private var readTasks: [String: Task<Void, Never>] = [:]
    @ObservationIgnored private var watchTasks: [String: Task<Void, Never>] = [:]
    @ObservationIgnored private var watchHandles: [String: any FileWatchHandle] = [:]
    @ObservationIgnored private var changesListeners: [String: UUID] = [:]
    @ObservationIgnored private var readSerials: [String: Int] = [:]
    @ObservationIgnored private var nextReadSeq: Int = 0
    @ObservationIgnored private var firstFileStarted: Date?
    @ObservationIgnored private var firstDiffStarted: Date?

    public init(model: AppModel) {
        self.model = model
        canvasController.viewer = self
    }

    public var activeTab: ZeroKitViewerTab? {
        guard let activeTabId else { return nil }
        return tabs.first(where: { $0.id == activeTabId })
    }

    /// Word wrap of the shown tab (off unless set for it).
    public var wrapLines: Bool { activeTab?.wrap ?? false }

    /// The diff layout the user chose (`unified`, `split`).
    public var diffLayout: String {
        model?.filePanel.diffLayout == "split" ? "split" : "unified"
    }

    /// Below this width a diff chosen side by side is shown unified, unless the viewer is maximised.
    static let sideBySideMinWidth: CGFloat = 900

    /// The layout a diff is drawn in now: side by side only when chosen and the pane has room for it.
    public var shownDiffLayout: String {
        diffLayout == "split" && canvasController.hasRoomForSideBySide ? "split" : "unified"
    }

    /// The canvas found it has or lacks room for a side-by-side diff (its width or maximised changed).
    func sideBySideRoomChanged(_ wide: Bool) {
        guard diffWide != wide else { return }
        diffWide = wide
        if activeTab?.isDiff == true { syncFindMatches(jumpToFirst: false) }
    }

    /// The viewer's text follows the chat's text size (`AppPreferences.chatZoomPercent`: View › Increase, Decrease and
    /// Reset Text Size), within the chat's 70 to 200 percent: its text, rows and number columns.
    public func setTextZoom(percent: Int) {
        let scale = Float(max(70, min(200, percent))) / 100
        guard canvasController.textScale != scale else { return }
        canvasController.textScale = scale
        canvasController.invalidateLayout()
    }

    public func setTheme(_ id: String) {
        theme = Theme.all.first(where: { $0.id == id }) ?? Theme.system(for: .dark)
        canvasController.requestRender()
    }

    public func setMaximized(_ on: Bool) {
        guard maximized != on else { return }
        maximized = on
        canvasController.requestRender()
    }

    public func setDiffLayout(_ layout: String) {
        let normalized = layout == "split" ? "split" : "unified"
        guard let model, model.filePanel.diffLayout != normalized else { return }
        model.filePanel.diffLayout = normalized
        canvasController.invalidateLayout()
        syncFindMatches(jumpToFirst: false)
    }

    /// A source view rests with `top` its first line: saved, as the web viewer saves its position while it scrolls.
    func sourceTopSettled(tabId: String, _ top: ZeroKitViewerSourceTop) {
        guard sourceTops[tabId] != top, tabs.contains(where: { $0.id == tabId }) else { return }
        sourceTops[tabId] = top
        // Out of the frame being drawn: saving changes the observed panel.
        guard !tabsSnapshotQueued else { return }
        tabsSnapshotQueued = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.tabsSnapshotQueued = false
            self.pushTabsSnapshot()
        }
    }

    // MARK: - Owner Snapshot Switching & Tab Synchronization

    public func show(key: String?) {
        guard key != currentOwnerKey else { return }
        saveActiveTabScroll()
        cancelAllLoaders()
        currentOwnerKey = key
        tabs = []
        activeTabId = nil
        findBarVisible = false
        gotoBarVisible = false
        sourceTops = [:]
        pendingSourceTops = []

        guard let key, let model, model.filePanel.key == key else {
            canvasController.syncFromActiveTab(jumpToLine: nil)
            return
        }
        let snap = model.filePanel.current
        let (rawTabs, savedActive) = snap.pageTabs()
        var restored: [ZeroKitViewerTab] = []
        for t in rawTabs {
            guard let id = t["tabId"] as? String, let file = snap.files[id] else { continue }
            let preview = (t["preview"] as? Bool) ?? false
            var tab = ZeroKitViewerTab(
                id: id,
                file: file,
                title: file.displayName,
                preview: preview,
                line: nil,
                column: nil,
                content: .loading(detail: file.path)
            )
            // The tab's view as either viewer saved it; the selection is the web viewer's alone.
            let view = t["view"] as? [String: Any] ?? [:]
            tab.wrap = view["wrap"] as? Bool
            tab.showMarkdownSource = (view["mode"] as? String) != "preview"
            if let s = view["scroll"] as? [String: Any], let line = (s["line"] as? NSNumber)?.intValue, line > 0 {
                sourceTops[id] = ZeroKitViewerSourceTop(line: line, offset: max(0, (s["offset"] as? NSNumber)?.intValue ?? 0))
                pendingSourceTops.insert(id)
            }
            restored.append(tab)
        }
        // Fallback if snapshot had files map without JSON metadata
        if restored.isEmpty && !snap.files.isEmpty {
            for (id, file) in snap.files.sorted(by: { $0.key < $1.key }) {
                restored.append(ZeroKitViewerTab(
                    id: id,
                    file: file,
                    title: file.displayName,
                    preview: false,
                    line: nil,
                    column: nil,
                    content: .loading(detail: file.path)
                ))
            }
        }
        tabs = restored
        activeTabId = savedActive ?? restored.first?.id
        if activeTabId != nil {
            media.restored()
            if let active = activeTab {
                beginLoad(for: active.id)
            }
        }
        canvasController.syncFromActiveTab(jumpToLine: nil)
    }

    public func open(_ p: FilePanelStore.PendingOpen) {
        guard let model else { return }
        if model.filePanel.pendingOpen?.serial == p.serial {
            model.filePanel.pendingOpen = nil
        }
        guard openedSerials.insert(p.serial).inserted else { return }

        saveActiveTabScroll()

        if let idx = tabs.firstIndex(where: { $0.id == p.tabId }) {
            if !p.preview { tabs[idx].preview = false }
            tabs[idx].file = p.file
            tabs[idx].line = p.line
            tabs[idx].column = p.column
            activeTabId = p.tabId
            pushTabsSnapshot()
            if !p.file.isDiff {
                // Reload if never loaded or content empty
                if case .loading = tabs[idx].content {
                    beginLoad(for: p.tabId)
                }
            } else {
                beginLoad(for: p.tabId)
            }
            canvasController.syncFromActiveTab(jumpToLine: p.line)
            return
        }

        // Replace existing preview tab when opening a new preview tab
        let newTab = ZeroKitViewerTab(
            id: p.tabId,
            file: p.file,
            title: p.file.displayName,
            preview: p.preview,
            line: p.line,
            column: p.column,
            content: .loading(detail: p.file.path)
        )
        if p.preview, let prevIdx = tabs.firstIndex(where: \.preview) {
            let oldId = tabs[prevIdx].id
            cancelLoader(tabId: oldId)
            tabs[prevIdx] = newTab
        } else {
            tabs.append(newTab)
        }
        activeTabId = newTab.id
        pushTabsSnapshot()
        beginLoad(for: newTab.id)
        canvasController.syncFromActiveTab(jumpToLine: p.line)
    }

    public func followClient() {
        for tab in tabs where !tab.isDiff {
            beginLoad(for: tab.id)
        }
        if let active = activeTab, active.isDiff {
            beginLoad(for: active.id)
        }
        media.follow(model?.filesAPI)
    }

    public func closeAll() {
        cancelAllLoaders()
        tabs = []
        activeTabId = nil
        media.end()
        pushTabsSnapshot()
        canvasController.syncFromActiveTab(jumpToLine: nil)
    }

    // MARK: - Commands & Tab Actions

    public func selectTab(_ id: String) {
        guard id != activeTabId, let idx = tabs.firstIndex(where: { $0.id == id }) else { return }
        saveActiveTabScroll()
        activeTabId = id
        pushTabsSnapshot()
        if case .loading = tabs[idx].content {
            beginLoad(for: id)
        } else if case .media = tabs[idx].content {
            beginLoad(for: id)
        } else {
            media.closed(keeping: [])
        }
        canvasController.syncFromActiveTab(jumpToLine: tabs[idx].line)
        syncFindMatches(jumpToFirst: false)
    }

    public func pinTab(_ id: String) {
        guard let idx = tabs.firstIndex(where: { $0.id == id }), tabs[idx].preview else { return }
        tabs[idx].preview = false
        pushTabsSnapshot()
    }

    public func closeTab(_ id: String) {
        guard let idx = tabs.firstIndex(where: { $0.id == id }) else { return }
        cancelLoader(tabId: id)
        let wasActive = (activeTabId == id)
        tabs.remove(at: idx)
        media.closed(keeping: Set(tabs.map(\.id)))
        if tabs.isEmpty {
            activeTabId = nil
            pushTabsSnapshot()
            onCloseRequested?("close")
            canvasController.syncFromActiveTab(jumpToLine: nil)
            return
        }
        if wasActive {
            let nextIdx = min(idx, tabs.count - 1)
            activeTabId = tabs[nextIdx].id
            if let nid = activeTabId, let n = tabs.firstIndex(where: { $0.id == nid }), case .loading = tabs[n].content {
                beginLoad(for: nid)
            }
        }
        pushTabsSnapshot()
        canvasController.syncFromActiveTab(jumpToLine: nil)
    }

    public func command(_ name: String, tabId: String? = nil) {
        let targetId = tabId ?? activeTabId
        switch name {
        case "closeTab":
            if let targetId { closeTab(targetId) } else { onCloseRequested?("close") }
        case "closeOtherTabs":
            guard let targetId, let keep = tabs.first(where: { $0.id == targetId }) else { return }
            for t in tabs where t.id != targetId { cancelLoader(tabId: t.id) }
            tabs = [keep]
            activeTabId = keep.id
            media.closed(keeping: [keep.id])
            pushTabsSnapshot()
            canvasController.syncFromActiveTab(jumpToLine: nil)
        case "closeAllTabs":
            closeAll()
            onCloseRequested?("close")
        case "keepOpen":
            if let targetId { pinTab(targetId) }
        case "nextTab":
            guard tabs.count > 1, let id = activeTabId, let i = tabs.firstIndex(where: { $0.id == id }) else { return }
            selectTab(tabs[(i + 1) % tabs.count].id)
        case "previousTab":
            guard tabs.count > 1, let id = activeTabId, let i = tabs.firstIndex(where: { $0.id == id }) else { return }
            selectTab(tabs[(i - 1 + tabs.count) % tabs.count].id)
        case "toggleWrap":
            // Wraps a file's text (a diff is not wrapped); the first line shown stays first.
            guard let id = activeTabId, let idx = tabs.firstIndex(where: { $0.id == id }) else { return }
            switch tabs[idx].content {
            case .text, .markdown: break
            default: return
            }
            if let top = canvasController.shownSourceTop(tabId: id) {
                sourceTops[id] = ZeroKitViewerSourceTop(line: top.line, offset: 0)
                pendingSourceTops.insert(id)
            }
            tabs[idx].wrap = !(tabs[idx].wrap ?? false)
            canvasController.invalidateLayout()
            pushTabsSnapshot()
        case "togglePreview":
            guard let id = targetId, let idx = tabs.firstIndex(where: { $0.id == id }) else { return }
            guard case .markdown = tabs[idx].content else { return }
            tabs[idx].showMarkdownSource.toggle()
            // Back in the source: at the line it showed.
            if tabs[idx].showMarkdownSource, sourceTops[id] != nil { pendingSourceTops.insert(id) }
            canvasController.syncFromActiveTab(jumpToLine: nil)
            pushTabsSnapshot()
        case "find":
            findBarVisible = true
            gotoBarVisible = false
            findFocusSerial += 1
            // A selection on one line is the query.
            if let q = canvasController.selectedSingleLineText() {
                useAsFindQuery(q)
            } else {
                syncFindMatches(jumpToFirst: false)
            }
        case "useSelectionForFind":
            if let q = canvasController.selectedSingleLineText() { useAsFindQuery(q) }
        case "selectAll":
            canvasController.selectAll()
        case "findNext":
            stepFindMatch(delta: 1)
        case "findPrevious":
            stepFindMatch(delta: -1)
        case "gotoLine":
            gotoBarVisible = true
            findBarVisible = false
        case "nextHunk":
            stepDiffHunk(delta: 1)
        case "prevHunk":
            stepDiffHunk(delta: -1)
        case "nextFile":
            stepChangedFile(delta: 1)
        case "prevFile":
            stepChangedFile(delta: -1)
        case "copyPath":
            guard let tab = tabs.first(where: { $0.id == targetId }) ?? activeTab else { return }
            YahuiPasteboard.copy(tab.file.path)
        case "copyPatch":
            copyPatch(for: targetId)
        case "copyFile":
            if let text = fileText(of: targetId) { YahuiPasteboard.copy(text) }
        case "openFile":
            openUnderlyingFile(for: targetId)
        case "retry":
            if let id = targetId { beginLoad(for: id) }
        case "openExternal":
            openExternalOrReveal(tabId: targetId, reveal: false)
        case "revealInFinder":
            openExternalOrReveal(tabId: targetId, reveal: true)
        default:
            break
        }
    }

    public func toggleFold(id foldId: String) {
        guard let aid = activeTabId, let idx = tabs.firstIndex(where: { $0.id == aid }) else { return }
        guard case .diff(let doc, _, var expanded, let status, let section, let lang) = tabs[idx].content else { return }
        if expanded.contains(foldId) { expanded.remove(foldId) } else { expanded.insert(foldId) }
        let proj = doc.project(expandedFoldIds: expanded)
        tabs[idx].content = .diff(document: doc, projection: proj, expandedFolds: expanded, status: status, section: section, language: lang)
        canvasController.invalidateLayout()
        syncFindMatches(jumpToFirst: false)
    }

    public func updateFindQuery(_ q: String, jumpToFirst: Bool = true) {
        findQuery = q
        syncFindMatches(jumpToFirst: jumpToFirst)
    }

    /// `q` (the selected text) becomes the query; the current match is the first from the selection on, so the view
    /// stays where it is.
    private func useAsFindQuery(_ q: String) {
        findQuery = q
        findMatches = currentFindMatches()
        let start = canvasController.selectionStartRow()
        let split = shownDiffLayout == "split" && activeTab?.isDiff == true
        findMatchIndex = findMatches.isEmpty ? -1 : start.flatMap { s in
            findMatches.firstIndex { $0.rowIndex >= s.row && (!split || ($0.isRightSide ? 1 : 0) == s.block) }
        } ?? 0
        canvasController.requestRender()
        reportFindState()
    }

    /// Esc in the find field: the bar closes and the viewer has the keyboard again.
    public func closeFindBar() {
        findBarVisible = false
        canvasController.takeKeyboard()
    }

    /// Esc in the go-to field: the bar closes and the viewer has the keyboard again.
    public func closeGotoBar() {
        gotoBarVisible = false
        canvasController.takeKeyboard()
    }

    public func stepFindMatch(delta: Int) {
        guard !findMatches.isEmpty else { return }
        if findMatchIndex < 0 {
            findMatchIndex = delta >= 0 ? 0 : findMatches.count - 1
        } else {
            findMatchIndex = (findMatchIndex + delta + findMatches.count) % findMatches.count
        }
        canvasController.revealSearchMatch(findMatches[findMatchIndex])
        reportFindState()
    }

    /// Tells the touch find bar the current match and the count (`onSearchStateChanged`) after each search and step:
    /// as the query is typed, as a fold opens or closes, as the shown view changes.
    private func reportFindState() {
        onSearchStateChanged?(findMatchIndex + 1, findMatches.count)
    }

    public func jumpToLine(_ raw: String) {
        let parts = raw.trimmingCharacters(in: .whitespacesAndNewlines).split(separator: ":")
        guard let first = parts.first, let line = Int(first), line > 0 else { return }
        gotoBarVisible = false
        canvasController.jumpToSourceLine(line)
    }

    // MARK: - Loading Files & Diffs

    private func beginLoad(for tabId: String) {
        guard let idx = tabs.firstIndex(where: { $0.id == tabId }) else { return }
        cancelLoader(tabId: tabId)
        nextReadSeq += 1
        let readSeq = nextReadSeq
        readSerials[tabId] = readSeq
        let file = tabs[idx].file

        if file.isDiff {
            if firstDiffStarted == nil { firstDiffStarted = Date() }
            tabs[idx].content = .loading(detail: "Loading diff…")
            loadDiff(tabId: tabId, file: file, readSeq: readSeq)
        } else {
            if firstFileStarted == nil { firstFileStarted = Date() }
            tabs[idx].content = .loading(detail: "Loading \(file.displayName)…")
            loadFile(tabId: tabId, file: file, readSeq: readSeq)
            startWatch(tabId: tabId, file: file)
        }
        canvasController.syncFromActiveTab(jumpToLine: nil)
    }

    private func loadFile(tabId: String, file: FileRef, readSeq: Int) {
        let readId = "r-\(readSeq)"
        readTasks[tabId] = Task { @MainActor [weak self] in
            guard let self else { return }
            var offset: UInt64 = 0
            var revision: String?
            var textBuf = ""
            var dataBuf = Data()
            var mime: String?
            var totalSize: UInt64 = 0

            do {
                while true {
                    if Task.isCancelled || self.readSerials[tabId] != readSeq { return }
                    guard let chunk = try await self.model?.withFiles(machineId: file.machineId, { api in
                        try await api.filesRead(
                            machineId: file.machineId,
                            scope: file.scope,
                            path: file.path,
                            offset: offset,
                            maxBytes: Self.chunkBytes,
                            revision: revision
                        )
                    }) else { return }
                    if Task.isCancelled || self.readSerials[tabId] != readSeq { return }

                    if offset == 0 {
                        mime = chunk.mime
                        totalSize = chunk.size
                        revision = chunk.revision
                        if chunk.kind == "media" {
                            if let idx = self.tabs.firstIndex(where: { $0.id == tabId }) {
                                self.tabs[idx].revision = chunk.revision
                                self.tabs[idx].content = .media(sizeBytes: chunk.size, mime: chunk.mime ?? "")
                            }
                            self.media.meta(tab: tabId, readId: readId, file: file, chunk: chunk)
                            self.media.opened(tabId)
                            self.recordFirstFileTiming()
                            self.canvasController.syncFromActiveTab(jumpToLine: nil)
                            return
                        }
                        let cap = chunk.kind == "image" ? Self.maxImageBytes : Self.maxTextBytes
                        if chunk.size > cap {
                            self.setFileMessage(
                                tabId: tabId,
                                title: "File is too large",
                                detail: "\(ByteCountFormatter.string(fromByteCount: Int64(chunk.size), countStyle: .file)) exceeds viewer limit",
                                code: "too_large",
                                canRetry: false,
                                file: file
                            )
                            return
                        }
                    }

                    if chunk.kind == "text" {
                        if let t = chunk.text {
                            textBuf += t
                        } else if let d = chunk.data {
                            textBuf += String(data: d, encoding: .utf8) ?? String(data: d, encoding: .isoLatin1) ?? ""
                        }
                        if chunk.eof {
                            self.applyTextContent(tabId: tabId, file: file, text: textBuf, sizeBytes: totalSize, revision: revision, partial: false)
                            self.recordFirstFileTiming()
                            return
                        }
                        // Progressive first-paint on large files after initial chunk
                        if offset == 0 {
                            self.applyTextContent(tabId: tabId, file: file, text: textBuf, sizeBytes: totalSize, revision: revision, partial: true)
                            self.recordFirstFileTiming()
                        }
                    } else if chunk.kind == "image" {
                        if let d = chunk.data { dataBuf.append(d) }
                        if chunk.eof {
                            await self.applyImageContent(tabId: tabId, file: file, data: dataBuf, mime: mime ?? "image/png", sizeBytes: totalSize, revision: revision)
                            self.recordFirstFileTiming()
                            return
                        }
                    } else {
                        self.setFileMessage(
                            tabId: tabId,
                            title: "Binary file",
                            detail: "\(ByteCountFormatter.string(fromByteCount: Int64(chunk.size), countStyle: .file))",
                            code: "binary",
                            canRetry: false,
                            file: file
                        )
                        return
                    }

                    if chunk.nextOffset <= offset { break }
                    offset = chunk.nextOffset
                }
            } catch {
                if Task.isCancelled || self.readSerials[tabId] != readSeq { return }
                let fe = error as? FilesError ?? FilesError(code: "failed", message: error.localizedDescription)
                self.applyFileError(tabId: tabId, file: file, error: fe)
            }
        }
    }

    private func applyTextContent(tabId: String, file: FileRef, text: String, sizeBytes: UInt64, revision: String?, partial: Bool) {
        guard let idx = tabs.firstIndex(where: { $0.id == tabId }) else { return }
        let lang = ZeroKitViewerLanguage.detect(path: file.path)
        tabs[idx].revision = revision
        if lang.isMarkdown && !partial {
            let blocks = ZeroKitMarkdown.parse(text)
            tabs[idx].content = .markdown(source: text, blocks: blocks, sizeBytes: sizeBytes, revision: revision)
        } else {
            let lines = ZeroKitDiffEngine.splitLines(text)
            tabs[idx].content = .text(lines: lines, language: lang, sizeBytes: sizeBytes, revision: revision, partial: partial)
        }
        if activeTabId == tabId {
            canvasController.syncFromActiveTab(jumpToLine: tabs[idx].line)
            syncFindMatches(jumpToFirst: false)
        }
    }

    private func applyImageContent(tabId: String, file: FileRef, data: Data, mime: String, sizeBytes: UInt64, revision: String?) async {
        guard let asset = await decodeImageAsset(data: data, mime: mime, path: file.path) else {
            setFileMessage(tabId: tabId, title: "Cannot decode image", detail: mime, code: "decode_error", canRetry: true, file: file)
            return
        }
        guard let idx = tabs.firstIndex(where: { $0.id == tabId }) else { return }
        tabs[idx].revision = revision
        tabs[idx].content = .image(asset: asset, sizeBytes: sizeBytes, mime: mime, revision: revision)
        if activeTabId == tabId {
            canvasController.syncFromActiveTab(jumpToLine: nil)
        }
    }

    private func startWatch(tabId: String, file: FileRef) {
        guard let handle = model?.filesAPI?.watchFile(machineId: file.machineId, scope: file.scope, path: file.path) else { return }
        watchHandles[tabId] = handle
        watchTasks[tabId] = Task { @MainActor [weak self] in
            var isFirst = true
            while let ev = await handle.next() {
                guard let self, !Task.isCancelled else { return }
                switch ev {
                case .changed(let stat):
                    if isFirst { isFirst = false; continue }
                    guard let idx = self.tabs.firstIndex(where: { $0.id == tabId }) else { return }
                    if stat == nil {
                        self.setFileMessage(tabId: tabId, title: "File removed", detail: file.path, code: "not_found", canRetry: false, file: file)
                    } else if let r = self.tabs[idx].revision, let nr = stat?.revision, r != nr {
                        self.beginLoad(for: tabId)
                    }
                case .lagged:
                    self.beginLoad(for: tabId)
                case .closed:
                    return
                }
            }
        }
    }

    private func loadDiff(tabId: String, file: FileRef, readSeq: Int) {
        guard let diffRef = file.diff, let ws = file.scope.workspaceId else {
            setFileMessage(tabId: tabId, title: "Diff unavailable", detail: file.path, code: "unavailable", canRetry: true, file: file)
            return
        }

        guard let model else { return }
        if let changes = model.changesModel(machineId: file.machineId, workspaceId: ws) {
            let lid = changes.addListener { [weak self] ev in
                guard let self, self.readSerials[tabId] == readSeq else { return }
                switch ev {
                case .loaded, .lagged, .reset:
                    if changes.comparison == diffRef.comparison, let cf = changes.file(section: diffRef.section, path: file.path) {
                        if case .loaded(let fd) = changes.open(cf) {
                            Task { @MainActor [weak self] in
                                await self?.applyFileDiff(tabId: tabId, file: file, diff: fd, readSeq: readSeq)
                            }
                        }
                    }
                case .fileLoaded(let sec, let p) where sec == diffRef.section && p == file.path:
                    if let cf = changes.file(section: sec, path: p), case .loaded(let fd) = changes.fileLoad(cf) {
                        Task { @MainActor [weak self] in
                            await self?.applyFileDiff(tabId: tabId, file: file, diff: fd, readSeq: readSeq)
                        }
                    }
                case .fileFailed(let sec, let p, let code, let msg) where sec == diffRef.section && p == file.path:
                    self.setFileMessage(tabId: tabId, title: "Diff unavailable", detail: msg.isEmpty ? code : msg, code: code, canRetry: true, file: file)
                default:
                    break
                }
            }
            changesListeners[tabId] = lid

            if changes.comparison == diffRef.comparison, let cf = changes.file(section: diffRef.section, path: file.path) {
                changes.prefetchNeighbours(of: cf, order: changes.files)
                if let existing = changes.open(cf) {
                    switch existing {
                    case .loading:
                        break
                    case .loaded(let fd):
                        Task { @MainActor [weak self] in
                            await self?.applyFileDiff(tabId: tabId, file: file, diff: fd, readSeq: readSeq)
                        }
                        return
                    case .failed(let code, let msg):
                        setFileMessage(tabId: tabId, title: "Diff unavailable", detail: msg.isEmpty ? code : msg, code: code, canRetry: true, file: file)
                        return
                    }
                }
            }
        }

        // Fallback: direct `gitAPI.readSide` for both sides when tab belongs to non-active comparison or mock client
        readTasks[tabId] = Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                guard let (oldState, newState) = try await self.model?.withGit(machineId: file.machineId, { git -> (SideState, SideState) in
                    async let oldSide: SideState = {
                        guard let old = diffRef.old else { return .absent }
                        return .loaded(try await git.readSide(machineId: file.machineId, workspaceId: ws, side: old))
                    }()
                    async let newSide: SideState = {
                        guard let new = diffRef.new else { return .absent }
                        return .loaded(try await git.readSide(machineId: file.machineId, workspaceId: ws, side: new))
                    }()
                    return try await (oldSide, newSide)
                }) else { return }
                if Task.isCancelled || self.readSerials[tabId] != readSeq { return }
                let cf = ChangedFile(path: file.path, oldPath: diffRef.oldPath, section: diffRef.section, status: diffRef.status,
                                     old: diffRef.old, new: diffRef.new)
                await self.applyFileDiff(tabId: tabId, file: file, diff: FileDiff(file: cf, old: oldState, new: newState), readSeq: readSeq)
            } catch {
                if Task.isCancelled || self.readSerials[tabId] != readSeq { return }
                let fe = error as? FilesError ?? FilesError(code: "failed", message: error.localizedDescription)
                self.applyFileError(tabId: tabId, file: file, error: fe)
            }
        }
    }

    private func applyFileDiff(tabId: String, file: FileRef, diff: FileDiff, readSeq: Int) async {
        guard readSerials[tabId] == readSeq, let idx = tabs.firstIndex(where: { $0.id == tabId }) else { return }

        if diff.file.binary {
            setFileMessage(tabId: tabId, title: "Binary file changed", detail: diff.file.status.uppercased(), code: "binary", canRetry: false, file: file)
            recordFirstDiffTiming()
            return
        }
        if diff.file.submodule {
            setFileMessage(tabId: tabId, title: "Submodule changed", detail: file.path, code: "submodule", canRetry: false, file: file)
            recordFirstDiffTiming()
            return
        }

        // Check unavailable sides (e.g. too_large / binary)
        if case .unavailable(let code, let msg) = diff.new {
            setFileMessage(tabId: tabId, title: friendlyDiffErrorTitle(code), detail: msg.isEmpty ? file.path : msg, code: code, canRetry: code != "binary" && code != "too_large", file: file)
            recordFirstDiffTiming()
            return
        }
        if case .unavailable(let code, let msg) = diff.old, case .absent = diff.new {
            setFileMessage(tabId: tabId, title: friendlyDiffErrorTitle(code), detail: msg.isEmpty ? file.path : msg, code: code, canRetry: code != "binary" && code != "too_large", file: file)
            recordFirstDiffTiming()
            return
        }

        // Check image diffs
        let oldContent: SideContent? = { if case .loaded(let c) = diff.old { return c }; return nil }()
        let newContent: SideContent? = { if case .loaded(let c) = diff.new { return c }; return nil }()
        if (oldContent?.image == true) || (newContent?.image == true) {
            let oldAsset: ZeroKitRasterAsset? = await {
                guard let oc = oldContent, let d = oc.data else { return nil }
                return await decodeImageAsset(data: d, mime: oc.mime ?? "image/png", path: file.path)
            }()
            let newAsset: ZeroKitRasterAsset? = await {
                guard let nc = newContent, let d = nc.data else { return nil }
                return await decodeImageAsset(data: d, mime: nc.mime ?? "image/png", path: file.path)
            }()
            guard readSerials[tabId] == readSeq, let i2 = tabs.firstIndex(where: { $0.id == tabId }) else { return }
            tabs[i2].content = .imageDiff(
                oldAsset: oldAsset,
                newAsset: newAsset,
                status: diff.file.status,
                oldDetail: oldContent.map { ByteCountFormatter.string(fromByteCount: Int64($0.size), countStyle: .file) },
                newDetail: newContent.map { ByteCountFormatter.string(fromByteCount: Int64($0.size), countStyle: .file) }
            )
            recordFirstDiffTiming()
            if activeTabId == tabId { canvasController.syncFromActiveTab(jumpToLine: nil) }
            return
        }

        let oldText = oldContent?.text ?? ""
        let newText = newContent?.text ?? ""
        if oldText == newText && diff.old != .absent && diff.new != .absent {
            setFileMessage(tabId: tabId, title: "Working tree matches base", detail: "No textual differences in \(file.displayName).", code: "clean", canRetry: false, file: file, isClean: true)
            recordFirstDiffTiming()
            return
        }

        let lang = ZeroKitViewerLanguage.detect(path: file.path)
        let doc = ZeroKitDiffEngine.compute(oldText: oldText, newText: newText, languageId: lang.id)
        let existingFolds: Set<String>
        if case .diff(_, _, let f, _, _, _) = tabs[idx].content { existingFolds = f } else { existingFolds = [] }
        let proj = doc.project(expandedFoldIds: existingFolds)
        tabs[idx].content = .diff(
            document: doc,
            projection: proj,
            expandedFolds: existingFolds,
            status: diff.file.status,
            section: diff.file.section,
            language: lang
        )
        recordFirstDiffTiming()
        if activeTabId == tabId {
            canvasController.syncFromActiveTab(jumpToLine: nil)
            syncFindMatches(jumpToFirst: false)
        }
    }

    private func decodeImageAsset(data: Data, mime: String, path: String) async -> ZeroKitRasterAsset? {
        if mime.lowercased().contains("svg") || path.lowercased().hasSuffix(".svg") {
            return await ZeroKitRichBlockRasterizer.shared.rasterizeSvgData(data, maxWidthPt: 1400, scale: 2.0)
        }
        guard let src = CGImageSourceCreateWithData(data as CFData, nil),
              let cg = CGImageSourceCreateImageAtIndex(src, 0, nil) else { return nil }
        let name = (path as NSString).lastPathComponent
        return ZeroKitRasterAsset(cgImage: cg, pointSize: CGSize(width: cg.width, height: cg.height), rawData: data, suggestedName: name, localPath: path)
    }

    private func applyFileError(tabId: String, file: FileRef, error: FilesError) {
        let title: String
        switch error.code {
        case "not_found": title = "File not found"
        case "is_directory": title = "Path is a directory"
        case "binary": title = "Binary file"
        case "too_large": title = "File is too large"
        case "outside_root", "forbidden": title = "Access denied"
        case "no_route", "unpaired": title = "Machine unavailable"
        default: title = "Cannot open file"
        }
        setFileMessage(
            tabId: tabId,
            title: title,
            detail: error.message.isEmpty ? file.path : error.message,
            code: error.code,
            canRetry: error.code != "not_found" && error.code != "binary" && error.code != "too_large",
            file: file
        )
    }

    private func friendlyDiffErrorTitle(_ code: String) -> String {
        switch code {
        case "binary": return "Binary file changed"
        case "too_large": return "Diff too large to render"
        default: return "Diff unavailable"
        }
    }

    private func setFileMessage(tabId: String, title: String, detail: String?, code: String, canRetry: Bool, file: FileRef, isClean: Bool = false) {
        guard let idx = tabs.firstIndex(where: { $0.id == tabId }) else { return }
        let isLocal = model?.isThisMac(file.machineId) == true
        tabs[idx].content = .message(title: title, detail: detail, code: code, canRetry: canRetry, canOpenExternal: isLocal, isClean: isClean)
        if activeTabId == tabId {
            canvasController.syncFromActiveTab(jumpToLine: nil)
        }
    }

    private func recordFirstFileTiming() {
        if firstFileMs == nil, let start = firstFileStarted {
            firstFileMs = Date().timeIntervalSince(start) * 1000.0
        }
    }

    private func recordFirstDiffTiming() {
        if firstDiffMs == nil, let start = firstDiffStarted {
            firstDiffMs = Date().timeIntervalSince(start) * 1000.0
        }
    }

    // MARK: - Stepping, Patch, External Open

    private func stepDiffHunk(delta: Int) {
        guard let tab = activeTab, case .diff(_, let proj, _, _, _, _) = tab.content else { return }
        let indices = shownDiffLayout == "split" ? proj.splitHunkRowIndices : proj.unifiedHunkRowIndices
        guard !indices.isEmpty else { return }
        canvasController.stepDiffHunk(rowIndices: indices, delta: delta)
    }

    private func stepChangedFile(delta: Int) {
        guard let tab = activeTab, let diffRef = tab.file.diff, let ws = tab.file.scope.workspaceId,
              let model, let changes = model.changesModel(machineId: tab.file.machineId, workspaceId: ws) else { return }
        let files = changes.files
        guard !files.isEmpty else { return }
        let cur = files.firstIndex(where: { $0.section == diffRef.section && $0.path == tab.file.path }) ?? 0
        let next = (cur + delta + files.count) % files.count
        let target = files[next]
        changes.selection = target.id
        model.openChange(machineId: tab.file.machineId, workspaceId: ws, file: target, pinned: false)
    }

    private func copyPatch(for tabId: String?) {
        guard let tab = tabs.first(where: { $0.id == tabId }) ?? activeTab,
              let diffRef = tab.file.diff, let ws = tab.file.scope.workspaceId else { return }
        let cf = ChangedFile(path: tab.file.path, oldPath: diffRef.oldPath, section: diffRef.section, status: diffRef.status,
                             old: diffRef.old, new: diffRef.new)
        Task { @MainActor [weak self] in
            guard let self else { return }
            if let patch = try? await self.model?.changesPatch(machineId: tab.file.machineId, workspaceId: ws, file: cf) {
                YahuiPasteboard.copy(patch.patch)
            }
        }
    }

    private func openUnderlyingFile(for tabId: String?) {
        guard let tab = tabs.first(where: { $0.id == tabId }) ?? activeTab else { return }
        let plain = FileRef(machineId: tab.file.machineId, scope: tab.file.scope, path: tab.file.path, diff: nil)
        model?.filePanel.open(plain, line: nil, column: nil, preview: false)
    }

    private func openExternalOrReveal(tabId: String?, reveal: Bool) {
        #if os(macOS)
        guard let tab = tabs.first(where: { $0.id == tabId }) ?? activeTab else { return }
        guard let model, model.isThisMac(tab.file.machineId) else { return }
        let (termId, convId): (String?, String?) = {
            if case .link(let t, let c) = tab.file.scope { return (t, c) }
            return (nil, nil)
        }()
        Task { @MainActor [weak self] in
            guard let self else { return }
            if let r = try? await self.model?.withFiles(machineId: tab.file.machineId, {
                try await $0.filesResolve(machineId: tab.file.machineId, link: tab.file.path,
                                          workspaceId: tab.file.scope.workspaceId, terminalId: termId,
                                          conversationId: convId)
            }) {
                let url = URL(fileURLWithPath: r.absolute)
                if reveal {
                    NSWorkspace.shared.activateFileViewerSelecting([url])
                } else {
                    NSWorkspace.shared.open(url)
                }
            } else if tab.file.path.hasPrefix("/") {
                let url = URL(fileURLWithPath: tab.file.path)
                if reveal {
                    NSWorkspace.shared.activateFileViewerSelecting([url])
                } else {
                    NSWorkspace.shared.open(url)
                }
            }
        }
        #endif
    }

    // MARK: - Helpers

    /// The matches of the query in the shown view.
    private func currentFindMatches() -> [ZeroKitSearchMatch] {
        guard !findQuery.isEmpty, let tab = activeTab else { return [] }
        switch tab.content {
        case .text(let lines, _, _, _, _):
            return ZeroKitSearchEngine.findAll(query: findQuery, inLines: lines)
        case .markdown(let source, _, _, _):
            return tab.showMarkdownSource ? ZeroKitSearchEngine.findAll(query: findQuery, inLines: ZeroKitDiffEngine.splitLines(source)) : []
        case .diff(_, let proj, _, _, _, _):
            return shownDiffLayout == "split"
                ? ZeroKitSearchEngine.findAll(query: findQuery, inSplit: proj.splitRows)
                : ZeroKitSearchEngine.findAll(query: findQuery, inUnified: proj.unifiedRows)
        default:
            return []
        }
    }

    private func syncFindMatches(jumpToFirst: Bool) {
        defer { reportFindState() }
        guard !findQuery.isEmpty, activeTab != nil else {
            findMatches = []
            findMatchIndex = -1
            canvasController.requestRender()
            return
        }
        findMatches = currentFindMatches()
        if findMatches.isEmpty {
            findMatchIndex = -1
        } else if jumpToFirst || findMatchIndex >= findMatches.count || findMatchIndex < 0 {
            findMatchIndex = 0
            canvasController.revealSearchMatch(findMatches[0])
        }
        canvasController.requestRender()
    }

    /// The player can't play the media tab, or its file changed (`ViewerMedia`'s `fileState`): the tab shows why, with
    /// Retry (which reads it again and plays it as it is now) in the player's place.
    private func handleMediaMessage(_ fn: String, _ payload: [String: Any]) {
        guard fn == "fileState", let tid = payload["tabId"] as? String, let state = payload["state"] as? String else { return }
        let detail = payload["detail"] as? String
        // Out of the frame being drawn: the player is told its stage while the canvas draws.
        DispatchQueue.main.async { [weak self] in
            guard let self, let tab = self.tabs.first(where: { $0.id == tid }), case .media = tab.content else { return }
            let words = Self.mediaMessage(state: state, name: tab.title, detail: detail)
            self.setFileMessage(tabId: tid, title: words.title, detail: words.detail, code: state, canRetry: true, file: tab.file)
            self.canvasController.requestRender()
        }
    }

    /// The words of a media tab's state screen for `ViewerMedia`'s state.
    static func mediaMessage(state: String, name: String, detail: String?) -> (title: String, detail: String) {
        switch state {
        case "changed": return ("\(name) changed", detail ?? "Retry plays it as it is now.")
        case "offline": return ("Offline", detail ?? "The machine with \(name) can't be reached.")
        case "notFound": return ("\(name) wasn't found", detail ?? "It may have been moved, renamed or deleted.")
        default: return ("Couldn't play \(name)", detail ?? "This device can't play this file.")
        }
    }

    /// The whole text of a file or of Markdown's source once it has been read to its end; nil for anything else.
    func fileText(of tabId: String?) -> String? {
        guard let tab = tabs.first(where: { $0.id == tabId }) ?? activeTab else { return nil }
        switch tab.content {
        case .text(let lines, _, _, _, false): return lines.joined(separator: "\n")
        case .markdown(let source, _, _, _): return source
        default: return nil
        }
    }

    private func saveActiveTabScroll() {
        guard let aid = activeTabId, let idx = tabs.firstIndex(where: { $0.id == aid }) else { return }
        tabs[idx].scrollY = canvasController.scroll.offset
        tabs[idx].scrollX = canvasController.horizontalOffset
    }

    private func cancelLoader(tabId: String) {
        readTasks[tabId]?.cancel()
        readTasks[tabId] = nil
        watchTasks[tabId]?.cancel()
        watchTasks[tabId] = nil
        watchHandles[tabId]?.close()
        watchHandles[tabId] = nil
        if let lid = changesListeners.removeValue(forKey: tabId),
           let tab = tabs.first(where: { $0.id == tabId }),
           let ws = tab.file.scope.workspaceId {
            model?.changesModel(machineId: tab.file.machineId, workspaceId: ws)?.removeListener(lid)
        }
    }

    private func cancelAllLoaders() {
        for t in readTasks.values { t.cancel() }
        readTasks.removeAll()
        for t in watchTasks.values { t.cancel() }
        watchTasks.removeAll()
        for h in watchHandles.values { h.close() }
        watchHandles.removeAll()
        for (tid, lid) in changesListeners {
            if let tab = tabs.first(where: { $0.id == tid }), let ws = tab.file.scope.workspaceId {
                model?.changesModel(machineId: tab.file.machineId, workspaceId: ws)?.removeListener(lid)
            }
        }
        changesListeners.removeAll()
    }

    /// Saves the tab list into the owner's saved one, which either viewer writes (the web viewer's `tabsChanged`
    /// shape): each tab keeps its saved entry, fields this viewer does not know included, and gets only what this
    /// viewer changes written into it (`preview`, `view.wrap`, `view.mode`, `view.scroll`); a tab opened here gets
    /// the entry the web viewer would make for it.
    private func pushTabsSnapshot() {
        // Only into the list of the owner this viewer shows.
        guard let model, currentOwnerKey == model.filePanel.key else { return }
        var top: [String: Any] = [:]
        if let s = model.filePanel.current.pageJSON, let d = s.data(using: .utf8),
           let o = try? JSONSerialization.jsonObject(with: d) as? [String: Any] {
            top = o
        }
        var saved: [String: [String: Any]] = [:]
        for e in top["tabs"] as? [[String: Any]] ?? [] {
            if let id = e["tabId"] as? String, saved[id] == nil { saved[id] = e }
        }
        let ids = Set(tabs.map(\.id))
        sourceTops = sourceTops.filter { ids.contains($0.key) }
        pendingSourceTops.formIntersection(ids)
        top["tabs"] = tabs.map { tab -> [String: Any] in
            var e = saved[tab.id] ?? newSavedEntry(for: tab)
            e["tabId"] = tab.id
            if e["preview"] as? Bool != tab.preview { e["preview"] = tab.preview }
            var view = e["view"] as? [String: Any] ?? [:]
            if let wrap = tab.wrap, view["wrap"] as? Bool != wrap { view["wrap"] = wrap }
            // An absent or unknown mode reads as Source.
            let savedPreview = view["mode"] as? String == "preview"
            if savedPreview == tab.showMarkdownSource { view["mode"] = tab.showMarkdownSource ? "source" : "preview" }
            if let t = sourceTops[tab.id] {
                let s = view["scroll"] as? [String: Any]
                if (s?["line"] as? NSNumber)?.intValue != t.line || (s?["offset"] as? NSNumber)?.intValue != t.offset {
                    view["scroll"] = ["line": t.line, "offset": t.offset]
                }
            }
            e["view"] = view
            return e
        }
        if let activeTabId { top["active"] = activeTabId } else { top.removeValue(forKey: "active") }
        guard let data = try? JSONSerialization.data(withJSONObject: top),
              let json = String(data: data, encoding: .utf8) else { return }
        model.filePanel.pageTabsChanged(json)
    }

    /// The saved entry of a tab opened here: what the web viewer rebuilds a tab from, as it saves one it opened.
    private func newSavedEntry(for tab: ZeroKitViewerTab) -> [String: Any] {
        let f = tab.file
        var e: [String: Any] = [
            "tabId": tab.id, "path": f.path, "displayName": f.displayName, "rootLabel": rootLabel(f),
            "absolutePath": f.absolute ?? NSNull(), "preview": tab.preview,
            "view": ["scroll": NSNull(), "selection": NSNull(), "wrap": NSNull(), "mode": "source"] as [String: Any],
        ]
        if let d = f.diff {
            e["diff"] = ["section": d.section, "status": d.status, "oldPath": d.oldPath ?? NSNull(),
                         "sectionLabel": Self.sectionLabels[d.section] ?? ""] as [String: Any]
        }
        return e
    }

    private static let sectionLabels = ["conflicted": "Conflicted", "staged": "Staged", "unstaged": "Unstaged",
                                        "untracked": "Untracked", "branch": "Branch"]

    /// The name of the root a file is read from: its workspace's, else its machine's.
    private func rootLabel(_ f: FileRef) -> String {
        guard let model else { return "" }
        if case .workspace(let w) = f.scope { return model.catalog.catalog(f.machineId)?.workspace(w)?.label ?? "" }
        return model.machineName(f.machineId)
    }
}

private extension FileRef {
    var isDiff: Bool { diff != nil }
}

// MARK: - Selectable Text

/// One selectable text of the viewer, exactly as copy returns it: the selectable lines of a view (the source
/// lines, the diff lines of one column, or the Markdown text blocks) joined by a newline, each line whole however
/// it wraps on screen, empty lines and every space kept. Each drawn piece of a line is registered at its offset
/// here, so the selection's offsets index this text, and copy cuts it by the selected range.
struct ZeroKitViewerSelectionText {
    let text: NSString
    /// Per row of the view: the range of its line in `text`; nil for a row without a selectable line (a fold, the
    /// empty side of a split row, a Markdown block that is not selectable).
    let rowRanges: [NSRange?]

    init(rows: [String?]) {
        var ranges: [NSRange?] = []
        ranges.reserveCapacity(rows.count)
        var lines: [String] = []
        lines.reserveCapacity(rows.count)
        var pos = 0
        for row in rows {
            guard let row else {
                ranges.append(nil)
                continue
            }
            if !lines.isEmpty { pos += 1 }
            let len = (row as NSString).length
            ranges.append(NSRange(location: pos, length: len))
            lines.append(row)
            pos += len
        }
        rowRanges = ranges
        text = lines.joined(separator: "\n") as NSString
    }
}

// MARK: - ZeroKitViewerCanvasController (120Hz Metal Renderer)

@MainActor public final class ZeroKitViewerCanvasController {
    public weak var viewer: ZeroKitViewerController?
    /// The canvas the view is drawn in (the Mac's or the touch one).
    public weak var canvasHost: (any ZeroKitCanvasHost)?
    /// The views that would draw the viewer: the newest live one's canvas is `canvasHost`.
    public private(set) lazy var canvasClaims = ZeroKitCanvasClaims(host: { [weak self] in self?.canvasHost = $0 },
                                                                    render: { [weak self] in self?.requestRender(immediateWake: true) })
    /// How the view is used, set by its host. By touch the host's scroll view scrolls it (`setExternalScrolling`)
    /// and its controls are finger sized.
    public var inputIdiom: ZeroKitInputIdiom = .pointer
    /// The host's scroll view moves the view (the finger, its deceleration, a status bar tap): the offsets are the
    /// scroll view's, drawn as they come, past the ends while it rubber-bands. At rest the controller's again.
    public private(set) var isExternalScrollMoving = false
    /// What lies over the view's bottom (the home indicator by touch): the end of a scrolling view clears it.
    public var contentInsetBottom: Float = 0
    /// The pointer `preferredCursor(for:pointPt:)` gives where the pointer is, for the SwiftUI pointer style.
    public let pointer = ZeroKitPointerState()

    public var scroll = ScrollAxisState()
    public private(set) var horizontalOffset: Float = 0
    public private(set) var maxHorizontalOffset: Float = 0
    public private(set) var scrollbarAlpha: Float = 0

    private var texturePool: TexturePool?
    private(set) var lastViewportPt: CGSize = CGSize(width: 600, height: 500)
    private var lastPointerPt: CGPoint?
    private(set) var lastAtlas: GlyphAtlas?
    private var lastPaletteEntry: (themeId: String, isLight: Bool, colors: ZeroKitViewerPalette)?

    // Scrollbar & selection
    private var isDraggingScrollbar: Bool = false
    private var scrollbarGrabOffsetY: CGFloat = 0
    private var scrollbarHoldRemaining: Float = 0
    private var lastScrollbarTrack: CGRect = .zero
    private var lastScrollbarThumb: CGRect = .zero
    private var isDirectTouchGestureActive: Bool = false
    private var isMomentumScrollActive: Bool = false
    private var lastMomentumEventTime: CFTimeInterval = 0
    /// Frame pacing, written to the log while the frame rate is shown.
    let pacing = ZeroKitPacingRecorder(kind: .viewer)

    public let textSelection = NativeTextSelection()
    /// The touch host's selection (`ZeroKitTouchTextSource`), selected in `textSelection` too, and its change count.
    var touchSelection: ZeroKitTouchSelection?
    var touchSelectionGeneration = 0
    /// The offsets the last frame drew the content at.
    private(set) var drawnContentOffset: CGVector = .zero
    private var isSelectingText: Bool = false
    private var selectableTextZones: [CGRect] = []
    /// The line-number gutters drawn this frame.
    private(set) var gutterRects: [CGRect] = []

    /// A line-number column is as wide as its largest number needs (at least two digits) plus its padding: the source
    /// view's gutter and each of the unified diff's two columns.
    /// A diff's fold row: drawn as a row; by touch it takes taps over a finger's height around it
    /// (`ZeroKitTouchTargets`; the lines beside it take no tap).
    private func registerFoldRow(_ ctx: RenderContext, _ hit: HitRegion, ink: SIMD4<Float>) {
        guard inputIdiom == .touch, let sized = ZeroKitTouchTargets.sized([hit]).first else {
            ctx.registerButton(hit, radiusPt: 0, ink: ink)
            return
        }
        ctx.registerHit(sized)
        ctx.drawPressedLook(hit, radiusPt: 0, ink: ink)
    }

    static func lineNumberColumnWidth(largest: Int, digitWidth: Float, padding: Float) -> Float {
        Float(max(2, String(max(1, largest)).count)) * digitWidth + padding
    }
    /// The one sideways scroll area: the whole pane while its widest line is wider than the pane.
    static let horizontalScrollZoneID = "viewer-hscroll"
    /// The selectable texts of the view drawn last, by the selection's block index: one for a file or a unified
    /// diff, one per column for a split diff.
    private(set) var selectionTexts: [ZeroKitViewerSelectionText] = []
    private var selectionTextsKey: String = ""
    /// The selectable text a drag started in; its moving end stays in it (a split diff's column).
    private var dragBlock: Int?
    private var interactiveHitIds: Set<String> = []
    private var actionLinks: [String: String] = [:]
    private var actionCommands: [String: String] = [:]
    private var foldToggleIds: [String: String] = [:]

    // Highlighted target line + decay animation
    private var highlightedLine: Int?
    private var highlightFlashAlpha: Float = 0

    // Per-tab syntax highlight & line wrap caches
    private var cachedHighlightsTabKey: String = ""
    private var cachedHighlightedLines: [[ZeroKitCodeHighlighter.Span]] = []
    private var cachedSourceMaxLineW: Float = 0
    private var cachedWrappedSource: (tabKey: String, widthInt: Int, wrap: Bool, lines: [SourceRow])?
    /// A drawn row of the source view: its line's number on the line's first row (0 on the rest of a wrapped
    /// line), its text, its offset in the selectable text, and its syntax spans.
    private typealias SourceRow = (lineNumber: Int, text: String, start: Int, spans: [ZeroKitCodeHighlighter.Span])
    private var cachedMarkdownLayout: (tabKey: String, widthInt: Int, height: Float, blocks: [MarkdownBlockLayout])?
    /// The first line of the source view drawn last, by tab.
    private var lastSourceTop: (tabId: String, top: ZeroKitViewerSourceTop)?
    /// The height of a row of the view drawn last: what ↑ and ↓ scroll.
    private var rowStep: Float = 20
    /// The size of the view's text, its rows and its number columns against their own sizes: the chat's text size
    /// (`ZeroKitViewerController.setTextZoom`).
    public internal(set) var textScale: Float = 1
    /// Whether the last frame had room for a side-by-side diff.
    private var lastHadSideBySideRoom: Bool?

    /// The pane has room for a diff side by side: the viewer is maximised, or the pane is at least
    /// `ZeroKitViewerController.sideBySideMinWidth` wide.
    var hasRoomForSideBySide: Bool {
        (viewer?.maximized ?? false) || lastViewportPt.width >= ZeroKitViewerController.sideBySideMinWidth
    }

    /// The first line the source view of `tabId` showed when it was drawn last.
    func shownSourceTop(tabId: String) -> ZeroKitViewerSourceTop? {
        lastSourceTop?.tabId == tabId ? lastSourceTop?.top : nil
    }

    public var isScrollingInMotion: Bool {
        isDirectTouchGestureActive || isMomentumScrollActive || isDraggingScrollbar || isExternalScrollMoving || scroll.isInMotion
            || highlightFlashAlpha > 0.01
    }

    public func requestRender(immediateWake: Bool = false) {
        canvasHost?.requestRender(immediateWake: immediateWake)
    }

    public func invalidateLayout() {
        cachedWrappedSource = nil
        cachedMarkdownLayout = nil
        selectionTextsKey = ""
        requestRender(immediateWake: true)
    }

    func syncFromActiveTab(jumpToLine: Int?) {
        textSelection.clear()
        cachedWrappedSource = nil
        cachedMarkdownLayout = nil
        selectionTextsKey = ""
        horizontalOffset = viewer?.activeTab?.scrollX ?? 0
        if let line = jumpToLine ?? viewer?.activeTab?.line, line > 0 {
            // A line to go to wins over a saved first line.
            if let id = viewer?.activeTabId { viewer?.pendingSourceTops.remove(id) }
            highlightedLine = line
            highlightFlashAlpha = 1.0
            // The extents now are the view drawn last (a Loading screen has none): unbounded until the file is drawn,
            // so neither the jump's target nor `step` before that draw cuts the jump to them.
            scroll.contentExtent = 1e9
            jumpToSourceLine(line)
        } else {
            highlightedLine = nil
            highlightFlashAlpha = 0
            // The tab's own offset, clamped when the tab's content is drawn: the extents now are the view drawn last,
            // and a shorter tab's would cut it (also in `step`, before the next frame's draw).
            scroll.snapTo(0)
            scroll.contentExtent = 1e9
            scroll.offset = viewer?.activeTab?.scrollY ?? 0
        }
        requestRender(immediateWake: true)
    }

    public func jumpToSourceLine(_ line: Int) {
        highlightedLine = line
        highlightFlashAlpha = 1.0
        let lineH: Float = 20.0 * textScale
        let targetY = max(0, Float(line - 1) * lineH - Float(lastViewportPt.height) * 0.32)
        scroll.animateTo(min(scroll.maxOffset > 0 ? scroll.maxOffset : targetY, targetY))
        requestRender(immediateWake: true)
    }

    public func stepDiffHunk(rowIndices: [Int], delta: Int) {
        let rowH: Float = 21.0 * textScale
        let curRow = Int((scroll.offset + 24.0) / rowH)
        let targetRow: Int
        if delta >= 0 {
            targetRow = rowIndices.first(where: { $0 > curRow }) ?? rowIndices[0]
        } else {
            targetRow = rowIndices.last(where: { $0 < curRow }) ?? rowIndices[rowIndices.count - 1]
        }
        let targetY = max(0, min(scroll.maxOffset, Float(targetRow) * rowH - Float(lastViewportPt.height) * 0.22))
        scroll.animateTo(targetY)
        requestRender(immediateWake: true)
    }

    /// A match a third of the way down the room above what lies over the view's bottom (`contentInsetBottom`: by
    /// touch the find bar and the keyboard).
    public func revealSearchMatch(_ match: ZeroKitSearchMatch) {
        let rowH = rowStep
        let room = max(rowH, Float(lastViewportPt.height) - contentInsetBottom)
        let targetY = max(0, min(scroll.maxOffset, Float(match.rowIndex) * rowH - room * 0.35))
        scroll.animateTo(targetY)
        requestRender(immediateWake: true)
    }

    /// The top of `match`'s row from the view's top, as `revealSearchMatch` places it.
    func searchMatchViewY(_ match: ZeroKitSearchMatch) -> Float { Float(match.rowIndex) * rowStep - scroll.offset }

    /// `match` brought back into the room above what lies over the bottom if it is not in it (the keyboard came).
    func keepSearchMatchInView(_ match: ZeroKitSearchMatch) {
        let y = searchMatchViewY(match)
        guard y < 0 || y + rowStep > Float(lastViewportPt.height) - contentInsetBottom else { return }
        revealSearchMatch(match)
    }

    // MARK: - ZeroKitPageController

    public func step(dt: Float, viewportPt: CGSize, now: CFTimeInterval) -> Bool {
        var active = false
        pacing.stepBegan(enabled: viewer?.model?.preferences.showFrameRate == true, target: now,
                         momentum: isMomentumScrollActive)
        if isMomentumScrollActive && (now - lastMomentumEventTime) > 0.10 {
            isMomentumScrollActive = false
        }
        // While the host's scroll view moves the view, the offsets are its own.
        if !isExternalScrollMoving {
            if scroll.step(dt: dt) {
                active = true
            }
            if scroll.offset < 0 {
                scroll.snapTo(0)
                scroll.velocity = 0
            } else if scroll.offset > scroll.maxOffset {
                scroll.snapTo(scroll.maxOffset)
                scroll.velocity = 0
            }
        }

        if highlightFlashAlpha > 0.005 {
            highlightFlashAlpha = max(0, highlightFlashAlpha - dt * 0.85)
            active = true
        } else {
            highlightFlashAlpha = 0
        }

        if scrollbarHoldRemaining > 0 {
            scrollbarHoldRemaining = max(0, scrollbarHoldRemaining - max(0, dt))
            active = true
        }
        let wantScrollbar: Float = (isDraggingScrollbar || scrollbarHoldRemaining > 0) && scroll.maxOffset > 2 ? 1.0 : 0.0
        if abs(scrollbarAlpha - wantScrollbar) > 0.008 {
            let rate: Float = wantScrollbar > scrollbarAlpha ? 24.0 : 6.5
            let k = 1.0 - expf(-max(0.001, dt) * rate)
            scrollbarAlpha += (wantScrollbar - scrollbarAlpha) * k
            if abs(scrollbarAlpha - wantScrollbar) <= 0.008 {
                scrollbarAlpha = wantScrollbar
            } else {
                active = true
            }
        } else {
            scrollbarAlpha = wantScrollbar
        }
        return pacing.stepEnded(active)
    }

    #if os(macOS)
    public func didCommitFrame(totalAppWorkMs: Double, cpuEncodeMs: Double, gpuExecMs: Double?) {
        pacing.frameCommitted(canvas: canvasHost as? ZeroKitCanvasView, offset: scroll.offset, fingersOn: isDirectTouchGestureActive)
    }
    #endif

    /// The host's scroll view begins (`true`) or ends moving the view. Its start stops a motion of the controller's
    /// own (a jump to a line) where it is.
    public func setExternalScrolling(_ moving: Bool) {
        guard isExternalScrollMoving != moving else { return }
        isExternalScrollMoving = moving
        if moving {
            scroll.snapTo(scroll.offset)
            scroll.velocity = 0
        } else {
            clampScrollOffset()
            clampHorizontalOffset()
        }
        requestRender(immediateWake: true)
    }

    /// The host's scroll view's offsets while it moves the view.
    public func setExternalOffset(x: Float, y: Float) {
        guard isExternalScrollMoving else { return }
        scroll.offset = y
        horizontalOffset = x
        requestRender(immediateWake: true)
    }

    /// Keeps the offset inside the view's extents, except while the host's scroll view moves it.
    private func clampScrollOffset() {
        guard !isExternalScrollMoving else { return }
        if scroll.offset < 0 { scroll.snapTo(0) } else if scroll.offset > scroll.maxOffset { scroll.snapTo(scroll.maxOffset) }
    }

    private func clampHorizontalOffset() {
        if !isExternalScrollMoving { horizontalOffset = max(0, min(horizontalOffset, maxHorizontalOffset)) }
    }

    /// A scrolling view's extents: its content and, past its end, what lies over the view's bottom.
    private func updateScrollExtents(content: Float, viewport: Float) {
        scroll.updateExtents(content: content + contentInsetBottom, viewport: viewport)
    }

    public func buildScene(
        ctx: RenderContext,
        viewportPt: CGSize,
        scale: Float,
        isLightMode: Bool,
        hoveredID: String?,
        focusedID: String?,
        pointerPt: CGPoint?
    ) {
        _ = scale
        _ = isLightMode
        _ = focusedID
        lastAtlas = ctx.atlas
        lastViewportPt = viewportPt
        if let pointerPt { lastPointerPt = pointerPt }
        textSelection.beginFrame()
        selectableTextZones.removeAll(keepingCapacity: true)
        gutterRects.removeAll(keepingCapacity: true)
        interactiveHitIds.removeAll(keepingCapacity: true)
        actionLinks.removeAll(keepingCapacity: true)
        actionCommands.removeAll(keepingCapacity: true)
        foldToggleIds.removeAll(keepingCapacity: true)
        defer {
            drawnContentOffset = CGVector(dx: CGFloat(horizontalOffset), dy: CGFloat(scroll.offset))
            // A selection the view dropped (its text changed, another tab) is no longer the touch host's.
            if touchSelection != nil, !textSelection.hasSelection { dropTouchSelection() }
        }
        // Content that moved under a resting pointer changes what is under it.
        #if os(macOS)
        defer { updatePointer(at: lastPointerPt, hoveredID: lastPointerPt.flatMap { ctx.currentHitID(at: $0) }) }
        #endif

        guard let viewer else { return }
        let sideBySideRoom = hasRoomForSideBySide
        if lastHadSideBySideRoom != sideBySideRoom {
            lastHadSideBySideRoom = sideBySideRoom
            // Out of the frame being drawn: the toolbar observes it.
            DispatchQueue.main.async { [weak viewer] in viewer?.sideBySideRoomChanged(sideBySideRoom) }
        }
        let theme = viewer.theme
        let isLight = theme.appearance == .light
        let palette: ZeroKitViewerPalette
        if let cached = lastPaletteEntry, cached.themeId == theme.id, cached.isLight == isLight {
            palette = cached.colors
        } else {
            let resolved = ZeroKitViewerPalette(theme: theme, isLight: isLight)
            lastPaletteEntry = (theme.id, isLight, resolved)
            palette = resolved
        }

        ctx.withoutStyleTransform {
            ctx.setBackdropAlpha(0.0)
            ctx.subpixelVerticalPositioning = isScrollingInMotion
            let vpRect = CGRect(origin: .zero, size: viewportPt)
            // The state screens and a picture are centred on the room above what lies over the bottom.
            let screenRect = CGRect(x: 0, y: 0, width: vpRect.width, height: max(40, vpRect.height - CGFloat(contentInsetBottom)))

            guard let tab = viewer.activeTab else {
                scroll.updateExtents(content: max(40, Float(vpRect.height)), viewport: max(40, Float(vpRect.height)))
                maxHorizontalOffset = 0
                viewer.media.frame([:])
                drawMessageScreen(
                    ctx: ctx,
                    vpRect: screenRect,
                    palette: palette,
                    title: "No file selected",
                    detail: "Select a file in the Files tree or Changes list to preview.",
                    canRetry: false,
                    canOpenExternal: false,
                    isClean: false
                )
                return
            }

            if case .media = tab.content {
                let stage = Self.mediaStage(room: screenRect)
                viewer.media.frame([
                    "tabId": tab.id,
                    "x": Double(stage.minX),
                    "y": Double(stage.minY),
                    "width": Double(stage.width),
                    "height": Double(stage.height),
                ])
            } else {
                viewer.media.frame([:])
            }

            switch tab.content {
            case .loading(let detail):
                scroll.updateExtents(content: max(40, Float(vpRect.height)), viewport: max(40, Float(vpRect.height)))
                maxHorizontalOffset = 0
                drawLoadingScreen(ctx: ctx, vpRect: screenRect, palette: palette, detail: detail)

            case .text(let lines, let lang, _, let revision, let partial):
                drawSourceView(
                    ctx: ctx,
                    vpRect: vpRect,
                    palette: palette,
                    tabId: tab.id,
                    sourceTabId: tab.id,
                    complete: !partial,
                    revision: revision,
                    lines: lines,
                    languageId: lang.id,
                    wrapLines: viewer.wrapLines,
                    findMatches: viewer.findMatches,
                    currentMatchIndex: viewer.findMatchIndex
                )

            case .markdown(let source, let blocks, _, let revision):
                if tab.showMarkdownSource {
                    let lines = ZeroKitDiffEngine.splitLines(source)
                    drawSourceView(
                        ctx: ctx,
                        vpRect: vpRect,
                        palette: palette,
                        tabId: tab.id + "#src",
                        sourceTabId: tab.id,
                        complete: true,
                        revision: revision,
                        lines: lines,
                        languageId: "markdown",
                        wrapLines: viewer.wrapLines,
                        findMatches: viewer.findMatches,
                        currentMatchIndex: viewer.findMatchIndex
                    )
                } else {
                    drawMarkdownPreview(
                        ctx: ctx,
                        vpRect: vpRect,
                        palette: palette,
                        tab: tab,
                        blocks: blocks
                    )
                }

            case .diff(let doc, let proj, _, _, _, _):
                if viewer.diffLayout == "split" && sideBySideRoom {
                    drawSplitDiffView(
                        ctx: ctx,
                        vpRect: vpRect,
                        palette: palette,
                        tabId: tab.id,
                        document: doc,
                        projection: proj,
                        wrapLines: viewer.wrapLines,
                        findMatches: viewer.findMatches,
                        currentMatchIndex: viewer.findMatchIndex,
                        hoveredID: hoveredID
                    )
                } else {
                    drawUnifiedDiffView(
                        ctx: ctx,
                        vpRect: vpRect,
                        palette: palette,
                        tabId: tab.id,
                        document: doc,
                        projection: proj,
                        wrapLines: viewer.wrapLines,
                        findMatches: viewer.findMatches,
                        currentMatchIndex: viewer.findMatchIndex,
                        hoveredID: hoveredID
                    )
                }

            case .image(let asset, let sizeBytes, let mime, _):
                scroll.updateExtents(content: max(40, Float(vpRect.height)), viewport: max(40, Float(vpRect.height)))
                maxHorizontalOffset = 0
                drawImageView(ctx: ctx, vpRect: screenRect, palette: palette, tabId: tab.id, asset: asset, sizeBytes: sizeBytes, mime: mime)

            case .imageDiff(let oldAsset, let newAsset, let status, let oldDetail, let newDetail):
                scroll.updateExtents(content: max(40, Float(vpRect.height)), viewport: max(40, Float(vpRect.height)))
                maxHorizontalOffset = 0
                drawImageDiffView(ctx: ctx, vpRect: vpRect, palette: palette, tabId: tab.id, oldAsset: oldAsset, newAsset: newAsset, status: status, oldDetail: oldDetail, newDetail: newDetail)

            case .media:
                // The host's player is over the stage.
                scroll.updateExtents(content: max(40, Float(vpRect.height)), viewport: max(40, Float(vpRect.height)))
                maxHorizontalOffset = 0

            case .message(let title, let detail, _, let canRetry, let canOpenExternal, let isClean):
                scroll.updateExtents(content: max(40, Float(vpRect.height)), viewport: max(40, Float(vpRect.height)))
                maxHorizontalOffset = 0
                drawMessageScreen(
                    ctx: ctx,
                    vpRect: screenRect,
                    palette: palette,
                    title: title,
                    detail: detail,
                    canRetry: canRetry,
                    canOpenExternal: canOpenExternal,
                    isClean: isClean
                )
            }

            // The canvas sends sideways scrolling only to a registered horizontal scroll zone.
            if maxHorizontalOffset > 0.5 {
                ctx.registerScrollZone(id: Self.horizontalScrollZoneID, rectPt: vpRect, isHorizontal: true)
            }

            if textSelection.hasSelection {
                for selRect in selectionHighlightRects(atlas: ctx.atlas) {
                    let clipped = selRect.intersection(vpRect)
                    if !clipped.isEmpty {
                        ctx.addRect(clipped, radiusPt: 2, fill: palette.selection, clipPt: vpRect, layer: .cardOverlays)
                    }
                }
            }
            drawScrollbarIfNeeded(ctx: ctx, vpRect: vpRect, palette: palette)
        }
    }

    // MARK: - Source View

    private func drawSourceView(
        ctx: RenderContext,
        vpRect: CGRect,
        palette: ZeroKitViewerPalette,
        tabId: String,
        sourceTabId: String,
        complete: Bool,
        revision: String?,
        lines: [String],
        languageId: String,
        wrapLines: Bool,
        findMatches: [ZeroKitSearchMatch],
        currentMatchIndex: Int
    ) {
        // A reload gets a new revision, so a changed middle line is measured and highlighted again.
        let contentKey = "\(tabId)|\(revision ?? "-")|\(languageId)|\(lines.count)|\(lines.first ?? "")|\(lines.last ?? "")"
        let monoSz = CGFloat(12.5 * textScale)
        if cachedHighlightsTabKey != contentKey {
            cachedHighlightsTabKey = contentKey
            cachedHighlightedLines = ZeroKitCodeHighlighter.highlight(lines: lines, language: languageId)
            cachedWrappedSource = nil
            // Measured once per content, at the text's own size: per frame it would cost every resize and scroll frame
            // its budget.
            cachedSourceMaxLineW = Float(lines.prefix(2000).map { ctx.atlas.measureWidth(text: $0, role: .mono, sizePt: 12.5) }.max() ?? 0)
        }
        useSelectionTexts(key: "source|\(contentKey)") { [ZeroKitViewerSelectionText(rows: lines)] }
        let lineRanges = selectionTexts[0].rowRanges
        func lineStart(_ i: Int) -> Int { lineRanges[i]?.location ?? 0 }

        let lineH: Float = 20.0 * textScale
        let gutterW = Self.lineNumberColumnWidth(largest: lines.count, digitWidth: Float(ctx.atlas.measureWidth(text: "0", role: .mono, sizePt: CGFloat(11 * textScale))),
                                                 padding: 22 * textScale)
        let textX = Float(vpRect.minX) + gutterW + 10.0
        let availTextW = max(140.0, Float(vpRect.width) - gutterW - 22.0)

        let visualRows: [SourceRow]
        if wrapLines {
            let widthInt = Int(availTextW.rounded())
            if let cached = cachedWrappedSource, cached.tabKey == contentKey, cached.widthInt == widthInt, cached.wrap == true {
                visualRows = cached.lines
            } else {
                var built: [SourceRow] = []
                built.reserveCapacity(lines.count)
                for i in 0..<lines.count {
                    let wrapped = wrapMonoLine(lines[i], sizePt: monoSz, maxWidthPt: availTextW, atlas: ctx.atlas)
                    let rowSpans = i < cachedHighlightedLines.count ? cachedHighlightedLines[i] : [ZeroKitCodeHighlighter.Span(role: .plain, text: lines[i])]
                    if wrapped.count <= 1 {
                        built.append((i + 1, wrapped.first ?? lines[i], lineStart(i), rowSpans))
                    } else {
                        var segStart = 0
                        for (wi, seg) in wrapped.enumerated() {
                            let segLen = (seg as NSString).length
                            built.append((wi == 0 ? i + 1 : 0, seg, lineStart(i) + segStart,
                                          Self.sliceSpans(rowSpans, utf16Range: NSRange(location: segStart, length: segLen))))
                            segStart += segLen
                        }
                    }
                }
                cachedWrappedSource = (contentKey, widthInt, true, built)
                visualRows = built
            }
            maxHorizontalOffset = 0
            horizontalOffset = 0
        } else {
            visualRows = (0..<lines.count).map { i in
                (i + 1, lines[i], lineStart(i), i < cachedHighlightedLines.count ? cachedHighlightedLines[i] : [ZeroKitCodeHighlighter.Span(role: .plain, text: lines[i])])
            }
            maxHorizontalOffset = max(0, cachedSourceMaxLineW * textScale - availTextW + 32)
            clampHorizontalOffset()
        }

        let contentH = Float(max(1, visualRows.count)) * lineH + 28.0
        updateScrollExtents(content: contentH, viewport: max(40, Float(vpRect.height)))
        clampScrollOffset()
        rowStep = lineH
        syncSourceTop(tabId: sourceTabId, complete: complete, lineCount: lines.count,
                      lineNumbers: visualRows.map(\.lineNumber), lineH: lineH)

        // Gutter background & divider
        let gutterRect = CGRect(x: vpRect.minX, y: vpRect.minY, width: CGFloat(gutterW), height: vpRect.height)
        gutterRects.append(gutterRect)
        ctx.addRect(gutterRect, radiusPt: 0, fill: palette.codeBg.withAlpha(0.32), clipPt: vpRect, layer: .baseChrome)
        ctx.addRect(CGRect(x: CGFloat(vpRect.minX) + CGFloat(gutterW), y: vpRect.minY, width: 0.75, height: vpRect.height),
                    fill: palette.line.withAlpha(0.55), clipPt: vpRect, layer: .baseChrome)

        let codeClip = CGRect(x: vpRect.minX + CGFloat(gutterW) + 1, y: vpRect.minY, width: max(1, vpRect.width - CGFloat(gutterW) - 1), height: vpRect.height)
        let firstIdx = max(0, Int(floor((scroll.offset - 12.0) / lineH)))
        let visibleCount = Int(ceil(Float(vpRect.height) / lineH)) + 3
        let lastIdx = min(visualRows.count - 1, firstIdx + visibleCount)

        if firstIdx <= lastIdx {
            var matchesByRow: [Int: [(matchIdx: Int, range: NSRange)]] = [:]
            if !findMatches.isEmpty {
                for (mi, m) in findMatches.enumerated() where !m.isRightSide {
                    matchesByRow[m.rowIndex, default: []].append((mi, m.utf16Range))
                }
            }

            let scrollX = wrapLines ? Float(0) : horizontalOffset
            for idx in firstIdx...lastIdx {
                let vr = visualRows[idx]
                let y = Float(vpRect.minY) + 10.0 + Float(idx) * lineH - scroll.offset
                let rowRect = CGRect(x: vpRect.minX + CGFloat(gutterW) + 1, y: CGFloat(y), width: codeClip.width, height: CGFloat(lineH))

                if let hl = highlightedLine, vr.lineNumber == hl {
                    let baseAlpha: Float = 0.08 + highlightFlashAlpha * 0.22
                    ctx.addRect(rowRect, fill: palette.link.withAlpha(baseAlpha), clipPt: codeClip, layer: .baseChrome)
                }

                // Line number in gutter
                if vr.lineNumber > 0 {
                    let isTarget = (highlightedLine == vr.lineNumber)
                    ctx.drawLineNumber(vr.lineNumber, rightXPt: Float(vpRect.minX) + gutterW - 8.0, lineTopPt: y + 3.0 * textScale, sizePt: CGFloat(11.0 * textScale),
                                       color: isTarget ? palette.link : palette.textSecondary.withAlpha(0.75),
                                       clipPt: gutterRect, layer: .baseChrome)
                }

                // Search match highlights
                let lineIdx = vr.lineNumber > 0 ? vr.lineNumber - 1 : idx
                if let rowMatches = matchesByRow[lineIdx] {
                    let nsText = vr.text as NSString
                    for (mi, r) in rowMatches where r.location + r.length <= nsText.length {
                        let pre = nsText.substring(to: r.location)
                        let sub = nsText.substring(with: r)
                        let x0 = textX - scrollX + Float(ctx.atlas.measureWidth(text: pre, role: .mono, sizePt: monoSz))
                        let w0 = max(4, Float(ctx.atlas.measureWidth(text: sub, role: .mono, sizePt: monoSz)))
                        let isCur = (mi == currentMatchIndex)
                        let fill = isCur ? palette.synNumber.withAlpha(0.45) : palette.synNumber.withAlpha(0.20)
                        ctx.addRect(CGRect(x: CGFloat(x0), y: CGFloat(y + 1), width: CGFloat(w0), height: CGFloat(lineH - 2)),
                                    radiusPt: 2, fill: fill, clipPt: codeClip, layer: .cardOverlays)
                    }
                }

                // Syntax tokens
                let drawX = textX - scrollX
                ctx.drawCodeLine(vr.spans, xPt: drawX, yPt: y + 2.5 * textScale, role: .mono, sizePt: monoSz, clipPt: codeClip, layer: .cards) {
                    palette.syntaxColor(for: $0)
                }

                // Selectable line registration
                let measuredW = max(20.0, Float(ctx.atlas.measureWidth(text: vr.text, role: .mono, sizePt: monoSz)))
                let selLine = SelectableLine(
                    blockID: "viewer-src",
                    blockIndex: 0,
                    lineOrdinal: idx,
                    blockUTF16Start: vr.start,
                    text: vr.text,
                    rectPt: CGRect(x: CGFloat(drawX), y: CGFloat(y), width: CGFloat(measuredW), height: CGFloat(lineH)),
                    role: .mono,
                    sizePt: monoSz
                )
                textSelection.register(selLine)
                selectableTextZones.append(rowRect)
            }
        }
    }

    /// The source view's first line: a saved one is scrolled to once the text has that line; otherwise the line shown
    /// first is saved when the view rests. Rows are `lineH` high from 10 points down; `lineNumbers` has each row's
    /// line, 0 on the further rows of a wrapped line.
    private func syncSourceTop(tabId: String, complete: Bool, lineCount: Int, lineNumbers: [Int], lineH: Float) {
        guard let viewer, !lineNumbers.isEmpty else { return }
        if viewer.pendingSourceTops.contains(tabId) {
            guard let top = viewer.sourceTops[tabId] else {
                viewer.pendingSourceTops.remove(tabId)
                return
            }
            // A partly read file: wait for the line.
            guard complete || top.line <= lineCount else { return }
            viewer.pendingSourceTops.remove(tabId)
            let line = max(1, min(top.line, lineCount))
            let row = lineNumbers.firstIndex(of: line) ?? 0
            var rows = 1
            while row + rows < lineNumbers.count && lineNumbers[row + rows] == 0 { rows += 1 }
            let into = Float(row) * lineH + min(Float(top.offset), Float(rows) * lineH - 1)
            scroll.snapTo(into <= 0 ? 0 : 10 + into)
        }
        let y = scroll.offset - 10
        var row = y <= 0 ? 0 : min(lineNumbers.count - 1, Int(floor(y / lineH)))
        while row > 0 && lineNumbers[row] == 0 { row -= 1 }
        let top = ZeroKitViewerSourceTop(line: max(1, lineNumbers[row]), offset: max(0, Int((y - Float(row) * lineH).rounded())))
        lastSourceTop = (tabId, top)
        if !isScrollingInMotion { viewer.sourceTopSettled(tabId: tabId, top) }
    }

    // MARK: - Unified & Split Diff Views

    private func drawUnifiedDiffView(
        ctx: RenderContext,
        vpRect: CGRect,
        palette: ZeroKitViewerPalette,
        tabId: String,
        document: ZeroKitDiffEngine.DiffDocument,
        projection: ZeroKitDiffEngine.Projection,
        wrapLines: Bool,
        findMatches: [ZeroKitSearchMatch],
        currentMatchIndex: Int,
        hoveredID: String?
    ) {
        _ = wrapLines
        let rows = projection.unifiedRows
        let rowH: Float = 21.0 * textScale
        rowStep = rowH
        let monoSz = CGFloat(12.2 * textScale)
        // Sized by each side's whole file, not the rows shown: opening a fold does not move the text sideways.
        let digitW = Float(ctx.atlas.measureWidth(text: "0", role: .mono, sizePt: CGFloat(10.5 * textScale)))
        let oldGutterW = Self.lineNumberColumnWidth(largest: document.oldLines.count, digitWidth: digitW, padding: 14 * textScale)
        let newGutterW = Self.lineNumberColumnWidth(largest: document.newLines.count, digitWidth: digitW, padding: 14 * textScale)
        let markerW: Float = 18.0 * textScale
        let leftChromeW = oldGutterW + newGutterW + markerW
        let contentH = Float(max(1, rows.count)) * rowH + 28.0
        updateScrollExtents(content: contentH, viewport: max(40, Float(vpRect.height)))
        clampScrollOffset()
        useSelectionTexts(key: "unified|\(tabId)|\(rows.count)") {
            [ZeroKitViewerSelectionText(rows: rows.map { row -> String? in
                if case let .line(_, _, _, _, t, _) = row { return t }
                return nil
            })]
        }
        let lineRanges = selectionTexts[0].rowRanges

        let availW = max(120, Float(vpRect.width) - leftChromeW - 16)
        let maxW = Float(rows.prefix(1500).compactMap { row -> CGFloat? in
            if case let .line(_, _, _, _, t, _) = row { return ctx.atlas.measureWidth(text: t, role: .mono, sizePt: monoSz) }
            return nil
        }.max() ?? 0)
        maxHorizontalOffset = max(0, maxW - availW + 24)
        clampHorizontalOffset()

        let gutterArea = CGRect(x: vpRect.minX, y: vpRect.minY, width: CGFloat(oldGutterW + newGutterW), height: vpRect.height)
        gutterRects.append(gutterArea)
        ctx.addRect(gutterArea, fill: palette.codeBg.withAlpha(0.32), clipPt: vpRect, layer: .baseChrome)
        ctx.addRect(CGRect(x: vpRect.minX + CGFloat(oldGutterW + newGutterW), y: vpRect.minY, width: 0.75, height: vpRect.height),
                    fill: palette.line.withAlpha(0.55), clipPt: vpRect, layer: .baseChrome)

        let codeClip = CGRect(x: vpRect.minX + CGFloat(oldGutterW + newGutterW) + 1, y: vpRect.minY,
                              width: max(1, vpRect.width - CGFloat(oldGutterW + newGutterW) - 1), height: vpRect.height)

        var matchesByRow: [Int: [(Int, NSRange)]] = [:]
        for (mi, m) in findMatches.enumerated() where !m.isRightSide {
            matchesByRow[m.rowIndex, default: []].append((mi, m.utf16Range))
        }

        let firstIdx = max(0, Int(floor((scroll.offset - 8) / rowH)))
        let lastIdx = min(rows.count - 1, firstIdx + Int(ceil(Float(vpRect.height) / rowH)) + 3)
        guard firstIdx <= lastIdx else { return }

        for idx in firstIdx...lastIdx {
            let y = Float(vpRect.minY) + 8.0 + Float(idx) * rowH - scroll.offset
            let fullRow = CGRect(x: vpRect.minX, y: CGFloat(y), width: vpRect.width, height: CGFloat(rowH))
            switch rows[idx] {
            case let .fold(fid, hiddenCount, _, _):
                let hitId = "fold:\(tabId):\(fid)"
                let hovered = (hoveredID == hitId)
                let fill = hovered ? palette.codeHover : palette.codeBg.withAlpha(0.55)
                ctx.addRect(fullRow, fill: fill, clipPt: vpRect, layer: .cards)
                ctx.addRect(CGRect(x: fullRow.minX, y: fullRow.maxY - 0.5, width: fullRow.width, height: 0.5), fill: palette.line.withAlpha(0.45), clipPt: vpRect, layer: .cards)
                let label = "⋯  Show \(hiddenCount) unchanged lines"
                let lw = Float(ctx.atlas.measureWidth(text: label, role: .medium, sizePt: CGFloat(11.5 * textScale)))
                ctx.drawText(label, xPt: Float(vpRect.midX) - lw * 0.5, yPt: y + 3.5 * textScale, role: .medium, sizePt: CGFloat(11.5 * textScale), color: palette.link, clipPt: vpRect, layer: .cards)
                foldToggleIds[hitId] = fid
                interactiveHitIds.insert(hitId)
                registerFoldRow(ctx, HitRegion(id: hitId, rectPt: fullRow, clipRectPt: vpRect, zOrder: 5, role: .button, label: label),
                                ink: palette.textPrimary)

            case let .line(_, kind, oldNum, newNum, text, changedRanges):
                let codeArea = CGRect(x: vpRect.minX + CGFloat(oldGutterW + newGutterW) + 1, y: CGFloat(y), width: codeClip.width, height: CGFloat(rowH))
                let bgColor: SIMD4<Float>?
                let inlineTint: SIMD4<Float>?
                let marker: String
                let markerColor: SIMD4<Float>
                switch kind {
                case .added:
                    bgColor = palette.diffAddBg.withAlpha(0.42)
                    inlineTint = palette.diffAddBg.withAlpha(0.88)
                    marker = "+"
                    markerColor = palette.diffAddText
                case .removed:
                    bgColor = palette.diffRemoveBg.withAlpha(0.42)
                    inlineTint = palette.diffRemoveBg.withAlpha(0.88)
                    marker = "-"
                    markerColor = palette.diffRemoveText
                case .conflictStart, .conflictMid, .conflictEnd:
                    bgColor = palette.synNumber.withAlpha(0.20)
                    inlineTint = nil
                    marker = "!"
                    markerColor = palette.synNumber
                case .context:
                    bgColor = nil
                    inlineTint = nil
                    marker = " "
                    markerColor = palette.textSecondary
                }
                if let bgColor {
                    ctx.addRect(fullRow, fill: bgColor, clipPt: vpRect, layer: .baseChrome)
                }
                if let oldNum {
                    let s = String(oldNum)
                    let w = Float(ctx.atlas.measureWidth(text: s, role: .mono, sizePt: CGFloat(10.5 * textScale)))
                    ctx.drawText(s, xPt: Float(vpRect.minX) + oldGutterW - w - 6, yPt: y + 4 * textScale, role: .mono, sizePt: CGFloat(10.5 * textScale),
                                 color: palette.textSecondary.withAlpha(0.75), clipPt: gutterArea, layer: .baseChrome)
                }
                if let newNum {
                    let s = String(newNum)
                    let w = Float(ctx.atlas.measureWidth(text: s, role: .mono, sizePt: CGFloat(10.5 * textScale)))
                    ctx.drawText(s, xPt: Float(vpRect.minX) + oldGutterW + newGutterW - w - 6, yPt: y + 4 * textScale, role: .mono, sizePt: CGFloat(10.5 * textScale),
                                 color: palette.textSecondary.withAlpha(0.75), clipPt: gutterArea, layer: .baseChrome)
                }
                if marker != " " {
                    ctx.drawText(marker, xPt: Float(vpRect.minX) + oldGutterW + newGutterW + 5, yPt: y + 2.5 * textScale,
                                 role: .mono, sizePt: monoSz, color: markerColor, clipPt: codeClip, layer: .cards)
                }

                let textX = Float(vpRect.minX) + leftChromeW + 4 - horizontalOffset
                if let inlineTint, !changedRanges.isEmpty {
                    let ns = text as NSString
                    for r in changedRanges where r.location + r.length <= ns.length && r.length > 0 {
                        let pre = ns.substring(to: r.location)
                        let sub = ns.substring(with: r)
                        let x0 = textX + Float(ctx.atlas.measureWidth(text: pre, role: .mono, sizePt: monoSz))
                        let w0 = max(3, Float(ctx.atlas.measureWidth(text: sub, role: .mono, sizePt: monoSz)))
                        ctx.addRect(CGRect(x: CGFloat(x0), y: CGFloat(y + 1), width: CGFloat(w0), height: CGFloat(rowH - 2)),
                                    radiusPt: 2, fill: inlineTint, clipPt: codeClip, layer: .cards)
                    }
                }
                if let rowMatches = matchesByRow[idx] {
                    let ns = text as NSString
                    for (mi, r) in rowMatches where r.location + r.length <= ns.length {
                        let pre = ns.substring(to: r.location)
                        let sub = ns.substring(with: r)
                        let x0 = textX + Float(ctx.atlas.measureWidth(text: pre, role: .mono, sizePt: monoSz))
                        let w0 = max(4, Float(ctx.atlas.measureWidth(text: sub, role: .mono, sizePt: monoSz)))
                        let fill = (mi == currentMatchIndex) ? palette.synNumber.withAlpha(0.45) : palette.synNumber.withAlpha(0.22)
                        ctx.addRect(CGRect(x: CGFloat(x0), y: CGFloat(y + 1), width: CGFloat(w0), height: CGFloat(rowH - 2)),
                                    radiusPt: 2, fill: fill, clipPt: codeClip, layer: .cardOverlays)
                    }
                }

                let spans = ZeroKitCodeHighlighter.highlight(lines: [text], language: document.languageId).first ?? [ZeroKitCodeHighlighter.Span(role: .plain, text: text)]
                ctx.drawCodeLine(spans, xPt: textX, yPt: y + 2.5 * textScale, role: .mono, sizePt: monoSz, clipPt: codeClip, layer: .cards) {
                    palette.syntaxColor(for: $0)
                }

                let mw = max(20.0, Float(ctx.atlas.measureWidth(text: text, role: .mono, sizePt: monoSz)))
                textSelection.register(SelectableLine(blockID: "viewer-udiff", blockIndex: 0, lineOrdinal: idx,
                                                      blockUTF16Start: lineRanges[idx]?.location ?? 0, text: text,
                                                      rectPt: CGRect(x: CGFloat(textX), y: CGFloat(y), width: CGFloat(mw), height: CGFloat(rowH)),
                                                      role: .mono, sizePt: monoSz))
                selectableTextZones.append(codeArea)
            }
        }
    }

    private func drawSplitDiffView(
        ctx: RenderContext,
        vpRect: CGRect,
        palette: ZeroKitViewerPalette,
        tabId: String,
        document: ZeroKitDiffEngine.DiffDocument,
        projection: ZeroKitDiffEngine.Projection,
        wrapLines: Bool,
        findMatches: [ZeroKitSearchMatch],
        currentMatchIndex: Int,
        hoveredID: String?
    ) {
        _ = wrapLines
        let rows = projection.splitRows
        let rowH: Float = 21.0 * textScale
        rowStep = rowH
        let monoSz = CGFloat(12.0 * textScale)
        let gutterW: Float = 42.0
        let halfW = Float(vpRect.width) * 0.5
        let leftPane = CGRect(x: vpRect.minX, y: vpRect.minY, width: CGFloat(halfW), height: vpRect.height)
        let rightPane = CGRect(x: vpRect.minX + CGFloat(halfW), y: vpRect.minY, width: vpRect.width - CGFloat(halfW), height: vpRect.height)

        let contentH = Float(max(1, rows.count)) * rowH + 28.0
        updateScrollExtents(content: contentH, viewport: max(40, Float(vpRect.height)))
        clampScrollOffset()
        // Each column is its own selectable text: block 0 the old side, block 1 the new side.
        useSelectionTexts(key: "split|\(tabId)|\(rows.count)") {
            [ZeroKitViewerSelectionText(rows: rows.map { row -> String? in
                if case let .line(_, left, _, _, _) = row { return left?.text }
                return nil
            }), ZeroKitViewerSelectionText(rows: rows.map { row -> String? in
                if case let .line(_, _, right, _, _) = row { return right?.text }
                return nil
            })]
        }

        let paneAvail = max(90, halfW - gutterW - 14)
        let maxSideW = Float(rows.prefix(1500).compactMap { row -> CGFloat? in
            if case let .line(_, left, right, _, _) = row {
                let lw = left.map { ctx.atlas.measureWidth(text: $0.text, role: .mono, sizePt: monoSz) } ?? 0
                let rw = right.map { ctx.atlas.measureWidth(text: $0.text, role: .mono, sizePt: monoSz) } ?? 0
                return max(lw, rw)
            }
            return nil
        }.max() ?? 0)
        maxHorizontalOffset = max(0, maxSideW - paneAvail + 20)
        clampHorizontalOffset()

        // Gutters + center divider
        let leftGutter = CGRect(x: leftPane.minX, y: leftPane.minY, width: CGFloat(gutterW), height: vpRect.height)
        let rightGutter = CGRect(x: rightPane.minX, y: rightPane.minY, width: CGFloat(gutterW), height: vpRect.height)
        gutterRects.append(contentsOf: [leftGutter, rightGutter])
        ctx.addRect(leftGutter, fill: palette.codeBg.withAlpha(0.32), clipPt: leftPane, layer: .baseChrome)
        ctx.addRect(rightGutter, fill: palette.codeBg.withAlpha(0.32), clipPt: rightPane, layer: .baseChrome)
        ctx.addRect(CGRect(x: rightPane.minX, y: vpRect.minY, width: 1, height: vpRect.height),
                    fill: palette.line.withAlpha(0.8), clipPt: vpRect, layer: .cards)

        var matchesBySideRow: [String: [(Int, NSRange)]] = [:]
        for (mi, m) in findMatches.enumerated() {
            matchesBySideRow["\(m.isRightSide ? "R" : "L"):\(m.rowIndex)", default: []].append((mi, m.utf16Range))
        }

        let firstIdx = max(0, Int(floor((scroll.offset - 8) / rowH)))
        let lastIdx = min(rows.count - 1, firstIdx + Int(ceil(Float(vpRect.height) / rowH)) + 3)
        guard firstIdx <= lastIdx else { return }

        let leftCodeClip = CGRect(x: leftPane.minX + CGFloat(gutterW) + 1, y: vpRect.minY, width: max(1, leftPane.width - CGFloat(gutterW) - 1), height: vpRect.height)
        let rightCodeClip = CGRect(x: rightPane.minX + CGFloat(gutterW) + 1, y: vpRect.minY, width: max(1, rightPane.width - CGFloat(gutterW) - 1), height: vpRect.height)

        for idx in firstIdx...lastIdx {
            let y = Float(vpRect.minY) + 8.0 + Float(idx) * rowH - scroll.offset
            let fullRow = CGRect(x: vpRect.minX, y: CGFloat(y), width: vpRect.width, height: CGFloat(rowH))
            switch rows[idx] {
            case let .fold(fid, hiddenCount, _, _):
                let hitId = "fold:\(tabId):\(fid)"
                let hovered = (hoveredID == hitId)
                ctx.addRect(fullRow, fill: hovered ? palette.codeHover : palette.codeBg.withAlpha(0.55), clipPt: vpRect, layer: .cards)
                let label = "⋯  Show \(hiddenCount) unchanged lines"
                let lw = Float(ctx.atlas.measureWidth(text: label, role: .medium, sizePt: CGFloat(11.5 * textScale)))
                ctx.drawText(label, xPt: Float(vpRect.midX) - lw * 0.5, yPt: y + 3.5 * textScale, role: .medium, sizePt: CGFloat(11.5 * textScale), color: palette.link, clipPt: vpRect, layer: .cards)
                foldToggleIds[hitId] = fid
                interactiveHitIds.insert(hitId)
                registerFoldRow(ctx, HitRegion(id: hitId, rectPt: fullRow, clipRectPt: vpRect, zOrder: 5, role: .button, label: label),
                                ink: palette.textPrimary)

            case let .line(_, left, right, leftKind, rightKind):
                drawSplitSide(
                    cell: left,
                    kind: leftKind,
                    paneRect: CGRect(x: leftPane.minX, y: CGFloat(y), width: leftPane.width, height: CGFloat(rowH)),
                    codeClip: leftCodeClip,
                    gutterW: gutterW,
                    languageId: document.languageId,
                    matches: matchesBySideRow["L:\(idx)"] ?? [],
                    currentMatchIndex: currentMatchIndex,
                    side: 0,
                    rowIdx: idx,
                    y: y,
                    rowH: rowH,
                    monoSz: monoSz,
                    ctx: ctx,
                    palette: palette
                )
                drawSplitSide(
                    cell: right,
                    kind: rightKind,
                    paneRect: CGRect(x: rightPane.minX, y: CGFloat(y), width: rightPane.width, height: CGFloat(rowH)),
                    codeClip: rightCodeClip,
                    gutterW: gutterW,
                    languageId: document.languageId,
                    matches: matchesBySideRow["R:\(idx)"] ?? [],
                    currentMatchIndex: currentMatchIndex,
                    side: 1,
                    rowIdx: idx,
                    y: y,
                    rowH: rowH,
                    monoSz: monoSz,
                    ctx: ctx,
                    palette: palette
                )
            }
        }
    }

    private func drawSplitSide(
        cell: ZeroKitDiffEngine.DiffSideCell?,
        kind: ZeroKitDiffEngine.DiffLineKind?,
        paneRect: CGRect,
        codeClip: CGRect,
        gutterW: Float,
        languageId: String,
        matches: [(Int, NSRange)],
        currentMatchIndex: Int,
        side: Int,
        rowIdx: Int,
        y: Float,
        rowH: Float,
        monoSz: CGFloat,
        ctx: RenderContext,
        palette: ZeroKitViewerPalette
    ) {
        guard let cell else {
            ctx.addRect(paneRect, fill: palette.codeBg.withAlpha(0.18), clipPt: paneRect, layer: .baseChrome)
            return
        }
        let bg: SIMD4<Float>?
        let inlineTint: SIMD4<Float>?
        switch kind {
        case .added:
            bg = palette.diffAddBg.withAlpha(0.42)
            inlineTint = palette.diffAddBg.withAlpha(0.88)
        case .removed:
            bg = palette.diffRemoveBg.withAlpha(0.42)
            inlineTint = palette.diffRemoveBg.withAlpha(0.88)
        case .conflictStart, .conflictMid, .conflictEnd:
            bg = palette.synNumber.withAlpha(0.20)
            inlineTint = nil
        default:
            bg = nil
            inlineTint = nil
        }
        if let bg {
            ctx.addRect(paneRect, fill: bg, clipPt: paneRect, layer: .baseChrome)
        }
        if let ln = cell.lineNumber {
            let s = String(ln)
            let w = Float(ctx.atlas.measureWidth(text: s, role: .mono, sizePt: CGFloat(10.5 * textScale)))
            ctx.drawText(s, xPt: Float(paneRect.minX) + gutterW - w - 6, yPt: y + 4 * textScale, role: .mono, sizePt: CGFloat(10.5 * textScale),
                         color: palette.textSecondary.withAlpha(0.75), clipPt: paneRect, layer: .baseChrome)
        }
        let textX = Float(paneRect.minX) + gutterW + 8 - horizontalOffset
        if let inlineTint, !cell.changedRanges.isEmpty {
            let ns = cell.text as NSString
            for r in cell.changedRanges where r.location + r.length <= ns.length && r.length > 0 {
                let pre = ns.substring(to: r.location)
                let sub = ns.substring(with: r)
                let x0 = textX + Float(ctx.atlas.measureWidth(text: pre, role: .mono, sizePt: monoSz))
                let w0 = max(3, Float(ctx.atlas.measureWidth(text: sub, role: .mono, sizePt: monoSz)))
                ctx.addRect(CGRect(x: CGFloat(x0), y: CGFloat(y + 1), width: CGFloat(w0), height: CGFloat(rowH - 2)),
                            radiusPt: 2, fill: inlineTint, clipPt: codeClip, layer: .cards)
            }
        }
        if !matches.isEmpty {
            let ns = cell.text as NSString
            for (mi, r) in matches where r.location + r.length <= ns.length {
                let pre = ns.substring(to: r.location)
                let sub = ns.substring(with: r)
                let x0 = textX + Float(ctx.atlas.measureWidth(text: pre, role: .mono, sizePt: monoSz))
                let w0 = max(4, Float(ctx.atlas.measureWidth(text: sub, role: .mono, sizePt: monoSz)))
                let fill = (mi == currentMatchIndex) ? palette.synNumber.withAlpha(0.45) : palette.synNumber.withAlpha(0.22)
                ctx.addRect(CGRect(x: CGFloat(x0), y: CGFloat(y + 1), width: CGFloat(w0), height: CGFloat(rowH - 2)),
                            radiusPt: 2, fill: fill, clipPt: codeClip, layer: .cardOverlays)
            }
        }

        let spans = ZeroKitCodeHighlighter.highlight(lines: [cell.text], language: languageId).first ?? [ZeroKitCodeHighlighter.Span(role: .plain, text: cell.text)]
        ctx.drawCodeLine(spans, xPt: textX, yPt: y + 2.5 * textScale, role: .mono, sizePt: monoSz, clipPt: codeClip, layer: .cards) {
            palette.syntaxColor(for: $0)
        }
        // The line ends at its column's edge, so a press in the other column never lands on it.
        let mw = max(20.0, min(Float(ctx.atlas.measureWidth(text: cell.text, role: .mono, sizePt: monoSz)), Float(codeClip.maxX) - textX))
        let start = side < selectionTexts.count ? selectionTexts[side].rowRanges[rowIdx]?.location ?? 0 : 0
        textSelection.register(SelectableLine(blockID: "viewer-sdiff", blockIndex: side, lineOrdinal: rowIdx, blockUTF16Start: start,
                                              text: cell.text,
                                              rectPt: CGRect(x: CGFloat(textX), y: CGFloat(y), width: CGFloat(mw), height: CGFloat(rowH)),
                                              role: .mono, sizePt: monoSz))
        selectableTextZones.append(CGRect(x: codeClip.minX, y: CGFloat(y), width: codeClip.width, height: CGFloat(rowH)))
    }

    // MARK: - Markdown Preview

    private struct MarkdownBlockLayout {
        let block: ZeroKitMarkdown.Block
        let lines: [String]
        let height: Float
    }

    private func drawMarkdownPreview(
        ctx: RenderContext,
        vpRect: CGRect,
        palette: ZeroKitViewerPalette,
        tab: ZeroKitViewerTab,
        blocks: [ZeroKitMarkdown.Block]
    ) {
        rowStep = 20 * textScale
        let maxColW = min(Float(vpRect.width) - 48, 860)
        let colX = Float(vpRect.minX) + max(24, (Float(vpRect.width) - maxColW) * 0.5)
        let widthInt = Int(maxColW.rounded())
        let tabKey = "\(tab.id)|\(tab.revision ?? "-")|\(blocks.count)|\(palette.isLight)"

        let laidOut: [MarkdownBlockLayout]
        let totalH: Float
        if let cached = cachedMarkdownLayout, cached.tabKey == tabKey, cached.widthInt == widthInt {
            laidOut = cached.blocks
            totalH = cached.height
        } else {
            var built: [MarkdownBlockLayout] = []
            var ySum: Float = 20
            for block in blocks {
                let (lines, h) = measureMarkdownBlock(block, maxWidth: maxColW, atlas: ctx.atlas, isDark: !palette.isLight, colorHex: palette.textPrimaryHex)
                built.append(MarkdownBlockLayout(block: block, lines: lines, height: h))
                ySum += h + 12
            }
            let finalH = ySum + 24
            cachedMarkdownLayout = (tabKey, widthInt, finalH, built)
            laidOut = built
            totalH = finalH
        }

        updateScrollExtents(content: totalH, viewport: max(40, Float(vpRect.height)))
        clampScrollOffset()
        maxHorizontalOffset = 0
        horizontalOffset = 0
        // The selectable blocks are the headings and paragraphs, one line each in the selectable text.
        useSelectionTexts(key: "markdown|\(tab.id)|\(tab.revision ?? "-")|\(blocks.count)") {
            [ZeroKitViewerSelectionText(rows: blocks.map { block -> String? in
                switch block {
                case .heading(_, let inlines), .paragraph(let inlines):
                    let text = inlinesPlainText(inlines)
                    return text.isEmpty ? nil : text
                default:
                    return nil
                }
            })]
        }

        var y = Float(vpRect.minY) + 20 - scroll.offset
        var bIdx = 0
        for item in laidOut {
            let h = item.height
            defer {
                y += h + 12
                bIdx += 1
            }
            if y + h < Float(vpRect.minY) || y > Float(vpRect.maxY) { continue }
            drawMarkdownBlock(
                item,
                x: colX,
                y: y,
                width: maxColW,
                blockIdx: bIdx,
                ctx: ctx,
                vpRect: vpRect,
                palette: palette,
                tab: tab
            )
        }
    }

    private func measureMarkdownBlock(
        _ block: ZeroKitMarkdown.Block,
        maxWidth: Float,
        atlas: GlyphAtlas,
        isDark: Bool,
        colorHex: String
    ) -> ([String], Float) {
        switch block {
        case .heading(let level, let inlines):
            let text = inlinesPlainText(inlines)
            let sz = CGFloat(textScale) * (level == 1 ? 21 : (level == 2 ? 17.5 : 15))
            let lines = wrapProseLine(text, role: .semibold, sizePt: sz, maxWidthPt: maxWidth, atlas: atlas)
            let lh = Float(sz) * 1.35
            return (lines, Float(lines.count) * lh + 4)

        case .paragraph(let inlines):
            let text = inlinesPlainText(inlines)
            let lines = wrapProseLine(text, role: .regular, sizePt: 13.5 * CGFloat(textScale), maxWidthPt: maxWidth, atlas: atlas)
            return (lines, Float(lines.count) * 20.5 * textScale)

        case .codeBlock(_, let rawLines, _):
            return (rawLines, Float(max(1, rawLines.count)) * 18.5 * textScale + 22)

        case .referenced:
            // Only a chat message holds a body by reference; a file's Markdown never does.
            return ([], 0)

        case .quote(_, let inner):
            let text = inlinesPlainText(inner)
            let lines = wrapProseLine(text, role: .regular, sizePt: CGFloat(13.0 * textScale), maxWidthPt: maxWidth - 20, atlas: atlas)
            return (lines, Float(max(1, lines.count)) * 19.5 * textScale + 10)

        case .listItem(let indent, let marker, _, let inlines, let column):
            let text = inlinesPlainText(inlines)
            let textX = listItemLayout(indent: indent, marker: marker, column: column, atlas: atlas).text
            let lines = wrapProseLine(text, role: .regular, sizePt: 13.5 * CGFloat(textScale), maxWidthPt: max(80, maxWidth - textX), atlas: atlas)
            return (lines, Float(max(1, lines.count)) * 20.0 * textScale)

        case .thematicBreak:
            return ([], 10)

        case .pathTiles:
            return ([], 0)

        case .table(let headers, _, let rows):
            let rowCount = 1 + rows.count
            return ([headers.map { inlinesPlainText($0) }.joined(separator: " | ")], Float(rowCount) * 26.0 * textScale + 8)

        case .mathBlock(let tex):
            let st = ZeroKitRichBlockRasterizer.shared.mathState(tex: tex, display: true, colorHex: colorHex, fontSizePt: 14) { [weak self] in
                self?.cachedMarkdownLayout = nil
                self?.requestRender()
            }
            if case .ready(let asset) = st {
                return ([tex], Float(min(280, max(36, asset.pointSize.height + 16))))
            }
            return ([tex], 38)

        case .mermaid(let source):
            let st = ZeroKitRichBlockRasterizer.shared.mermaidState(source: source, isDark: isDark, maxWidthPt: maxWidth) { [weak self] in
                self?.cachedMarkdownLayout = nil
                self?.requestRender()
            }
            if case .ready(let asset) = st {
                let scale = min(1.0, maxWidth / max(1, Float(asset.pointSize.width)))
                return ([source], Float(asset.pointSize.height) * scale + 16)
            }
            return ([source], 54)

        case .image(let source, _):
            let st = ZeroKitImageStore.shared.state(for: source, machineId: viewer?.activeTab?.file.machineId ?? "", paneId: "", session: nil, model: viewer?.model) { [weak self] in
                self?.cachedMarkdownLayout = nil
                self?.requestRender()
            }
            if case .ready(let asset) = st {
                let scale = min(1.0, maxWidth / max(1, Float(asset.pointSize.width)))
                return ([""], min(420, Float(asset.pointSize.height) * scale) + 10)
            }
            return ([""], 48)
        }
    }

    private func drawMarkdownBlock(
        _ item: MarkdownBlockLayout,
        x: Float,
        y: Float,
        width: Float,
        blockIdx: Int,
        ctx: RenderContext,
        vpRect: CGRect,
        palette: ZeroKitViewerPalette,
        tab: ZeroKitViewerTab
    ) {
        switch item.block {
        case .heading(let level, _):
            let sz = CGFloat(textScale) * (level == 1 ? 21 : (level == 2 ? 17.5 : 15))
            let lh = Float(sz) * 1.35
            var cy = y
            var cursor = 0
            for (li, line) in item.lines.enumerated() {
                ctx.drawText(line, xPt: x, yPt: cy, role: .semibold, sizePt: sz, color: palette.textPrimary, maxWidthPt: CGFloat(width), clipPt: vpRect, layer: .cards)
                let mw = Float(ctx.atlas.measureWidth(text: line, role: .semibold, sizePt: sz))
                registerMarkdownLine(line, blockIdx: blockIdx, lineOrdinal: li, cursor: &cursor,
                                     rectPt: CGRect(x: CGFloat(x), y: CGFloat(cy), width: CGFloat(min(width, mw)), height: CGFloat(lh)),
                                     role: .semibold, sizePt: sz)
                cy += lh
            }

        case .paragraph(let inlines):
            var cy = y
            var cursor = 0
            for (li, line) in item.lines.enumerated() {
                ctx.drawText(line, xPt: x, yPt: cy, role: .regular, sizePt: 13.5 * CGFloat(textScale), color: palette.textPrimary, maxWidthPt: CGFloat(width), clipPt: vpRect, layer: .cards)
                let mw = Float(ctx.atlas.measureWidth(text: line, role: .regular, sizePt: 13.5 * CGFloat(textScale)))
                registerMarkdownLine(line, blockIdx: blockIdx, lineOrdinal: li, cursor: &cursor,
                                     rectPt: CGRect(x: CGFloat(x), y: CGFloat(cy), width: CGFloat(min(width, mw)), height: CGFloat(20.5 * textScale)),
                                     role: .regular, sizePt: 13.5 * CGFloat(textScale))
                cy += 20.5 * textScale
            }
            // Register first link hit region if paragraph carries an inline link
            if let href = firstLinkHref(in: inlines) {
                let hitId = "md-link:\(blockIdx)"
                let r = CGRect(x: CGFloat(x), y: CGFloat(y), width: CGFloat(width), height: CGFloat(item.height))
                actionLinks[hitId] = href
                interactiveHitIds.insert(hitId)
                ctx.registerHit(HitRegion(id: hitId, rectPt: r, clipRectPt: vpRect, zOrder: 2, role: .link, label: href))
            }

        case .codeBlock(let lang, let rawLines, _):
            let box = CGRect(x: CGFloat(x), y: CGFloat(y), width: CGFloat(width), height: CGFloat(item.height))
            ctx.addRect(box, radiusPt: Float(DesignTokens.Radius.codeBlock), fill: palette.codeBg, border: palette.line.withAlpha(0.75), borderWidthPt: 0.75, clipPt: vpRect, layer: .cards)
            let hl = ZeroKitCodeHighlighter.highlight(lines: item.lines, language: lang ?? "text")
            var cy = y + 10
            for (li, line) in item.lines.enumerated() {
                let spans = li < hl.count ? hl[li] : [ZeroKitCodeHighlighter.Span(role: .plain, text: line)]
                ctx.drawCodeLine(spans, xPt: x + 12, yPt: cy, role: .mono, sizePt: CGFloat(12.0 * textScale), clipPt: box.intersection(vpRect), layer: .cards) {
                    palette.syntaxColor(for: $0)
                }
                cy += 18.5 * textScale
            }
            let copyId = "md-copy-code:\(blockIdx)"
            let copyBtn = CGRect(x: box.maxX - 30, y: box.minY + 6, width: 22, height: 20)
            ctx.addRect(copyBtn, radiusPt: 5, fill: palette.codeHover.withAlpha(0.75), clipPt: vpRect, layer: .cards)
            _ = ctx.drawSymbol("doc.on.doc", centerXPt: Float(copyBtn.midX), centerYPt: Float(copyBtn.midY), pointSize: 10.5, role: .medium, color: palette.textSecondary, opacity: 1.0, clipPt: vpRect, layer: .cards)
            actionCommands[copyId] = "copy-snippet:\(rawLines.joined(separator: "\n"))"
            interactiveHitIds.insert(copyId)
            ctx.registerButton(HitRegion(id: copyId, rectPt: copyBtn, clipRectPt: vpRect, zOrder: 8, role: .button, label: "Copy code"),
                               radiusPt: 5, ink: palette.textPrimary)

        case .quote(let depth, _):
            let indentPt = Float(max(0, min(3, depth - 1))) * 10.0
            let bar = CGRect(x: CGFloat(x + indentPt), y: CGFloat(y + 2), width: 3, height: CGFloat(item.height - 4))
            ctx.addRect(bar, radiusPt: 1.5, fill: palette.link.withAlpha(0.7), clipPt: vpRect, layer: .cards)
            var cy = y + 4
            for line in item.lines {
                ctx.drawText(line, xPt: x + indentPt + 14, yPt: cy, role: .regular, sizePt: CGFloat(13.0 * textScale), color: palette.textSecondary, maxWidthPt: CGFloat(width - 20), clipPt: vpRect, layer: .cards)
                cy += 19.5 * textScale
            }

        case .listItem(let indent, let marker, let task, _, let column):
            let bullet: String
            if let task {
                bullet = (task == .checked) ? "☑" : "☐"
            } else {
                bullet = marker.isEmpty ? "•" : marker
            }
            let layout = listItemLayout(indent: indent, marker: bullet, column: column, atlas: ctx.atlas)
            let bw = Float(ctx.atlas.measureWidth(text: bullet, role: .medium, sizePt: 13.5 * CGFloat(textScale)))
            ctx.drawText(bullet, xPt: x + layout.markerRight - bw, yPt: y, role: .medium, sizePt: 13.5 * CGFloat(textScale), color: palette.textSecondary, clipPt: vpRect, layer: .cards)
            var cy = y
            for line in item.lines {
                ctx.drawText(line, xPt: x + layout.text, yPt: cy, role: .regular, sizePt: 13.5 * CGFloat(textScale), color: palette.textPrimary, maxWidthPt: CGFloat(max(80, width - layout.text)), clipPt: vpRect, layer: .cards)
                cy += 20.0 * textScale
            }

        case .pathTiles:
            break

        case .thematicBreak:
            ctx.addRect(CGRect(x: CGFloat(x), y: CGFloat(y + 4), width: CGFloat(width), height: 0.75), fill: palette.line, clipPt: vpRect, layer: .cards)

        case .table(let headers, _, let rows):
            let colCount = max(1, headers.count)
            let colW = width / Float(colCount)
            let tRect = CGRect(x: CGFloat(x), y: CGFloat(y), width: CGFloat(width), height: CGFloat(item.height))
            ctx.addRect(tRect, radiusPt: Float(DesignTokens.Radius.codeBlock), fill: palette.codeBg.withAlpha(0.28), border: palette.line, borderWidthPt: 0.6, clipPt: vpRect, layer: .cards)
            for (ci, h) in headers.enumerated() {
                ctx.drawText(inlinesPlainText(h), xPt: x + Float(ci) * colW + 8, yPt: y + 6 * textScale, role: .semibold, sizePt: CGFloat(12.0 * textScale),
                             color: palette.textPrimary, maxWidthPt: CGFloat(colW - 14), clipPt: tRect.intersection(vpRect), layer: .cards)
            }
            for (ri, r) in rows.enumerated() {
                let ry = y + Float(ri + 1) * 26.0 * textScale
                ctx.addRect(CGRect(x: CGFloat(x), y: CGFloat(ry), width: CGFloat(width), height: 0.5), fill: palette.line.withAlpha(0.5), clipPt: tRect.intersection(vpRect), layer: .cards)
                for (ci, cell) in r.prefix(colCount).enumerated() {
                    ctx.drawText(inlinesPlainText(cell), xPt: x + Float(ci) * colW + 8, yPt: ry + 5 * textScale, role: .regular, sizePt: CGFloat(12.0 * textScale),
                                 color: palette.textPrimary, maxWidthPt: CGFloat(colW - 14), clipPt: tRect.intersection(vpRect), layer: .cards)
                }
            }

        case .mathBlock(let tex):
            let box = CGRect(x: CGFloat(x), y: CGFloat(y), width: CGFloat(width), height: CGFloat(item.height))
            ctx.addRect(box, radiusPt: 8, fill: palette.codeBg.withAlpha(0.45), border: palette.line.withAlpha(0.55), borderWidthPt: 0.5, clipPt: vpRect, layer: .cards)
            if case .ready(let asset) = ZeroKitRichBlockRasterizer.shared.mathState(tex: tex, display: true, colorHex: palette.textPrimaryHex, fontSizePt: 14, onReady: {}),
               let t = texture(forKey: "vmath:\(palette.isLight):\(tex.hashValue)", asset: asset) {
                let w = min(width - 20, Float(asset.pointSize.width))
                let h = min(item.height - 8, Float(asset.pointSize.height))
                let dest = CGRect(x: CGFloat(x) + (CGFloat(width) - CGFloat(w)) * 0.5, y: box.midY - CGFloat(h) * 0.5, width: CGFloat(w), height: CGFloat(h))
                ctx.addIconSprite(dest, texture: t, opacity: 1.0, clipPt: box.intersection(vpRect), layer: .cards)
            } else {
                ctx.drawText(tex, xPt: x + 10, yPt: y + 10, role: .mono, sizePt: 12.5, color: palette.textPrimary, maxWidthPt: CGFloat(width - 20), clipPt: vpRect, layer: .cards)
            }

        case .mermaid(let source):
            let box = CGRect(x: CGFloat(x), y: CGFloat(y), width: CGFloat(width), height: CGFloat(item.height))
            ctx.addRect(box, radiusPt: Float(DesignTokens.Radius.codeBlock), fill: palette.codeBg, border: palette.line, borderWidthPt: 0.75, clipPt: vpRect, layer: .cards)
            if case .ready(let asset) = ZeroKitRichBlockRasterizer.shared.mermaidState(source: source, isDark: !palette.isLight, maxWidthPt: width, onReady: {}),
               let t = texture(forKey: "vmmd:\(palette.isLight):\(source.hashValue)", asset: asset) {
                let scale = min(1.0, (width - 16) / max(1, Float(asset.pointSize.width)))
                let dw = Float(asset.pointSize.width) * scale
                let dh = Float(asset.pointSize.height) * scale
                let dest = CGRect(x: CGFloat(x) + (CGFloat(width) - CGFloat(dw)) * 0.5, y: CGFloat(y + 8), width: CGFloat(dw), height: CGFloat(dh))
                ctx.addIconSprite(dest, texture: t, opacity: 1.0, clipPt: box.intersection(vpRect), layer: .cards)
            } else {
                ctx.drawText("Rendering diagram…", xPt: x + 12, yPt: y + 16, role: .regular, sizePt: 12.5, color: palette.textSecondary, clipPt: vpRect, layer: .cards)
            }

        case .referenced:
            break

        case .image(let source, _):
            if case .ready(let asset) = ZeroKitImageStore.shared.state(for: source, machineId: tab.file.machineId, paneId: "", session: nil, model: viewer?.model, onReady: {}),
               let t = texture(forKey: "vimg:\(asset.suggestedName):\(asset.cgImage.width)x\(asset.cgImage.height)", asset: asset) {
                let scale = min(1.0, min(width / max(1, Float(asset.pointSize.width)), 400.0 / max(1, Float(asset.pointSize.height))))
                let dw = Float(asset.pointSize.width) * scale
                let dh = Float(asset.pointSize.height) * scale
                let dest = CGRect(x: CGFloat(x), y: CGFloat(y), width: CGFloat(dw), height: CGFloat(dh))
                ctx.addCard(dest, radiusPt: Float(DesignTokens.Radius.image), border: palette.line, borderWidthPt: 0.75,
                            tint: .zero, shadowStrength: 0.12, rgbaTexture: t, uvRectOverride: SIMD4<Float>(0, 0, 1, 1),
                            opacity: 1, clipPt: vpRect, layer: .cards)
            }
        }
    }

    /// Registers drawn line `text` of Markdown block `blockIdx` where it continues the block in the selectable text
    /// (at or after `cursor`, a position in the block that it advances), so a paragraph wrapped on screen copies as
    /// one line, the spaces at its wrap points kept.
    private func registerMarkdownLine(_ text: String, blockIdx: Int, lineOrdinal: Int, cursor: inout Int,
                                      rectPt: CGRect, role: FontRole, sizePt: CGFloat) {
        guard let doc = selectionTexts.first, blockIdx < doc.rowRanges.count, let block = doc.rowRanges[blockIdx] else { return }
        let len = (text as NSString).length
        var start = block.location + min(cursor, block.length)
        if len > 0 {
            let found = doc.text.range(of: text, options: .literal, range: NSRange(location: start, length: NSMaxRange(block) - start))
            if found.location != NSNotFound { start = found.location }
        }
        cursor = min(block.length, start - block.location + len)
        textSelection.register(SelectableLine(blockID: "md-\(blockIdx)", blockIndex: 0, lineOrdinal: lineOrdinal, blockUTF16Start: start,
                                              text: text, rectPt: rectPt, role: role, sizePt: sizePt))
    }

    // MARK: - Image & Image Diff Views

    private func drawImageView(
        ctx: RenderContext,
        vpRect: CGRect,
        palette: ZeroKitViewerPalette,
        tabId: String,
        asset: ZeroKitRasterAsset,
        sizeBytes: UInt64,
        mime: String
    ) {
        let pad: Float = 24
        let availW = max(60, Float(vpRect.width) - pad * 2)
        let availH = max(60, Float(vpRect.height) - pad * 2 - 28)
        let scale = min(1.0, min(availW / max(1, Float(asset.pointSize.width)), availH / max(1, Float(asset.pointSize.height))))
        let dw = Float(asset.pointSize.width) * scale
        let dh = Float(asset.pointSize.height) * scale
        let dest = CGRect(x: vpRect.midX - CGFloat(dw) * 0.5, y: vpRect.midY - CGFloat(dh) * 0.5 - 10, width: CGFloat(dw), height: CGFloat(dh))
        if let tex = texture(forKey: "viewer-img:\(tabId):\(asset.cgImage.width)x\(asset.cgImage.height)", asset: asset) {
            ctx.addCard(dest, radiusPt: Float(DesignTokens.Radius.image), border: palette.line, borderWidthPt: 0.75,
                        tint: .zero, shadowStrength: 0.18, rgbaTexture: tex, uvRectOverride: SIMD4<Float>(0, 0, 1, 1),
                        opacity: 1, clipPt: vpRect, layer: .cards)
        }
        let meta = "\(asset.cgImage.width) × \(asset.cgImage.height) · \(ByteCountFormatter.string(fromByteCount: Int64(sizeBytes), countStyle: .file)) · \(mime)"
        let mw = Float(ctx.atlas.measureWidth(text: meta, role: .regular, sizePt: 11.5))
        ctx.drawText(meta, xPt: Float(vpRect.midX) - mw * 0.5, yPt: Float(dest.maxY) + 10, role: .regular, sizePt: 11.5,
                     color: palette.textSecondary, clipPt: vpRect, layer: .baseChrome)
    }

    private func drawImageDiffView(
        ctx: RenderContext,
        vpRect: CGRect,
        palette: ZeroKitViewerPalette,
        tabId: String,
        oldAsset: ZeroKitRasterAsset?,
        newAsset: ZeroKitRasterAsset?,
        status: String,
        oldDetail: String?,
        newDetail: String?
    ) {
        let halfW = Float(vpRect.width) * 0.5
        let panels: [(title: String, asset: ZeroKitRasterAsset?, detail: String?, rect: CGRect)] = [
            ("Before", oldAsset, oldDetail ?? (status == "added" || status == "untracked" ? "Absent" : nil),
             CGRect(x: vpRect.minX + 12, y: vpRect.minY + 12, width: CGFloat(halfW - 18), height: vpRect.height - 24)),
            ("After", newAsset, newDetail ?? (status == "deleted" ? "Deleted" : nil),
             CGRect(x: vpRect.minX + CGFloat(halfW) + 6, y: vpRect.minY + 12, width: CGFloat(halfW - 18), height: vpRect.height - 24)),
        ]
        for (idx, p) in panels.enumerated() {
            ctx.addRect(p.rect, radiusPt: 8, fill: palette.codeBg.withAlpha(0.35), border: palette.line.withAlpha(0.7), borderWidthPt: 0.75, clipPt: vpRect, layer: .cards)
            ctx.drawText(p.title, xPt: Float(p.rect.minX) + 12, yPt: Float(p.rect.minY) + 10, role: .semibold, sizePt: 12, color: palette.textSecondary, clipPt: vpRect, layer: .cards)
            if let asset = p.asset, let tex = texture(forKey: "vdiffimg:\(tabId):\(idx):\(asset.cgImage.width)x\(asset.cgImage.height)", asset: asset) {
                let availW = max(40, Float(p.rect.width) - 24)
                let availH = max(40, Float(p.rect.height) - 62)
                let sc = min(1.0, min(availW / max(1, Float(asset.pointSize.width)), availH / max(1, Float(asset.pointSize.height))))
                let dw = Float(asset.pointSize.width) * sc
                let dh = Float(asset.pointSize.height) * sc
                let dest = CGRect(x: p.rect.midX - CGFloat(dw) * 0.5, y: p.rect.midY - CGFloat(dh) * 0.5 + 4, width: CGFloat(dw), height: CGFloat(dh))
                ctx.addCard(dest, radiusPt: 6, border: palette.line, borderWidthPt: 0.6, tint: .zero, shadowStrength: 0.14,
                            rgbaTexture: tex, uvRectOverride: SIMD4<Float>(0, 0, 1, 1), opacity: 1, clipPt: p.rect, layer: .cards)
            } else if let d = p.detail {
                let dw = Float(ctx.atlas.measureWidth(text: d, role: .regular, sizePt: 12))
                ctx.drawText(d, xPt: Float(p.rect.midX) - dw * 0.5, yPt: Float(p.rect.midY) - 7, role: .regular, sizePt: 12, color: palette.textSecondary, clipPt: p.rect, layer: .cards)
            }
        }
    }

    // MARK: - Loading / Error / Empty Screens

    private func drawLoadingScreen(ctx: RenderContext, vpRect: CGRect, palette: ZeroKitViewerPalette, detail: String) {
        let midY = Float(vpRect.midY) - 10
        let tw = Float(ctx.atlas.measureWidth(text: detail, role: .medium, sizePt: 13))
        ctx.drawText(detail, xPt: Float(vpRect.midX) - min(tw, Float(vpRect.width - 40)) * 0.5, yPt: midY,
                     role: .medium, sizePt: 13, color: palette.textSecondary, maxWidthPt: vpRect.width - 40, clipPt: vpRect, layer: .baseChrome)
    }

    /// Where the host's player goes for a media tab (`ViewerMedia.frame`, in the view's points from its top left): the
    /// room above what lies over the viewer's bottom (by touch the safe area's bottom), inset as the state screens are.
    static func mediaStage(room: CGRect) -> CGRect { room.insetBy(dx: 12, dy: 12) }

    private func drawMessageScreen(
        ctx: RenderContext,
        vpRect: CGRect,
        palette: ZeroKitViewerPalette,
        title: String,
        detail: String?,
        canRetry: Bool,
        canOpenExternal: Bool,
        isClean: Bool
    ) {
        let midX = Float(vpRect.midX)
        let midY = Float(vpRect.midY) - 18
        let tw = Float(ctx.atlas.measureWidth(text: title, role: .semibold, sizePt: 15))
        ctx.drawText(title, xPt: midX - min(tw, Float(vpRect.width - 40)) * 0.5, yPt: midY, role: .semibold, sizePt: 15,
                     color: isClean ? palette.success : palette.textPrimary, maxWidthPt: vpRect.width - 40, clipPt: vpRect, layer: .baseChrome)
        var btnY = midY + 26
        if let detail, !detail.isEmpty {
            let sw = Float(ctx.atlas.measureWidth(text: detail, role: .regular, sizePt: 12.5))
            ctx.drawText(detail, xPt: midX - min(sw, Float(vpRect.width - 48)) * 0.5, yPt: btnY, role: .regular, sizePt: 12.5,
                         color: palette.textSecondary, maxWidthPt: vpRect.width - 48, clipPt: vpRect, layer: .baseChrome)
            btnY += 28
        }
        var btns: [(id: String, label: String, cmd: String)] = []
        if canRetry { btns.append(("viewer-msg-retry", "Retry", "retry")) }
        if canOpenExternal {
            btns.append(("viewer-msg-ext", "Open Externally", "openExternal"))
            btns.append(("viewer-msg-reveal", "Reveal in Finder", "revealInFinder"))
        }
        if !btns.isEmpty {
            // Finger sized by touch.
            let touch = inputIdiom == .touch
            let btnH: Float = touch ? Float(ZeroKitTouchTargets.minimumSide) : 26
            let labelSz: CGFloat = touch ? 15 : 11.5
            let padX: Float = touch ? 20 : 10
            let radius: Float = touch ? 10 : 6
            let widths = btns.map { Float(ctx.atlas.measureWidth(text: $0.label, role: .medium, sizePt: labelSz)) + padX * 2 }
            let totalW = widths.reduce(0, +) + Float(max(0, btns.count - 1)) * 8
            var bx = midX - totalW * 0.5
            if touch { btnY += 6 }
            for (b, bw) in zip(btns, widths) {
                let pill = CGRect(x: CGFloat(bx), y: CGFloat(btnY), width: CGFloat(bw), height: CGFloat(btnH))
                ctx.addRect(pill, radiusPt: radius, fill: palette.codeBg, border: palette.line, borderWidthPt: 0.75, clipPt: vpRect, layer: .cards)
                ctx.drawText(b.label, xPt: bx + padX, yPt: btnY + (btnH - Float(labelSz) * 1.2) * 0.5, role: .medium, sizePt: labelSz,
                             color: palette.textPrimary, clipPt: vpRect, layer: .cards)
                actionCommands[b.id] = b.cmd
                interactiveHitIds.insert(b.id)
                ctx.registerButton(HitRegion(id: b.id, rectPt: pill, clipRectPt: vpRect, zOrder: 10, role: .button, label: b.label),
                                   radiusPt: radius, ink: palette.textPrimary)
                bx += bw + 8
            }
        }
    }

    // MARK: - Scrollbar

    private func drawScrollbarIfNeeded(ctx: RenderContext, vpRect: CGRect, palette: ZeroKitViewerPalette) {
        guard scroll.maxOffset > 2, scrollbarAlpha > 0.01 else {
            lastScrollbarTrack = .zero
            lastScrollbarThumb = .zero
            return
        }
        let vpH = max(1, Float(vpRect.height))
        let totalH = vpH + scroll.maxOffset
        let thumbH = max(26, min(vpH - 8, (vpH / totalH) * (vpH - 8)))
        let travel = max(1, vpH - 8 - thumbH)
        let frac = max(0, min(1, scroll.offset / scroll.maxOffset))
        let thumbY = Float(vpRect.minY) + 4 + frac * travel
        let track = CGRect(x: vpRect.maxX - 9, y: vpRect.minY + 4, width: 6, height: vpRect.height - 8)
        let thumb = CGRect(x: vpRect.maxX - 8, y: CGFloat(thumbY), width: 4.5, height: CGFloat(thumbH))
        lastScrollbarTrack = track
        lastScrollbarThumb = thumb
        ctx.addRect(thumb, radiusPt: 2.25, fill: palette.textSecondary.withAlpha(0.55 * scrollbarAlpha), clipPt: vpRect, layer: .cardOverlays)
    }

    // MARK: - Pointer, Scroll, Keyboard & Context Menu

    public func handleAction(id: String, pointPt: CGPoint, modifiers: KeyModifiers, clickCount: Int) {
        _ = pointPt
        _ = modifiers
        _ = clickCount
        if let fid = foldToggleIds[id] {
            viewer?.toggleFold(id: fid)
            return
        }
        if let cmd = actionCommands[id] {
            if cmd.hasPrefix("copy-snippet:") {
                let code = String(cmd.dropFirst("copy-snippet:".count))
                YahuiPasteboard.copy(code)
            } else {
                viewer?.command(cmd)
            }
            return
        }
        if let href = actionLinks[id] {
            if href.hasPrefix("http://") || href.hasPrefix("https://"), let url = URL(string: href) {
                #if os(macOS)
                NSWorkspace.shared.open(url)
                #else
                UIApplication.shared.open(url)
                #endif
            } else if let tab = viewer?.activeTab, let viewer {
                let (termId, convId): (String?, String?) = {
                    if case .link(let t, let c) = tab.file.scope { return (t, c) }
                    return (nil, nil)
                }()
                Task { @MainActor in
                    await viewer.model?.openFileLink(
                        machineId: tab.file.machineId,
                        link: href,
                        workspaceId: tab.file.scope.workspaceId,
                        terminalId: termId,
                        conversationId: convId,
                        line: nil
                    )
                }
            }
        }
    }

    #if os(macOS)
    // The Mac's pointer, scroll wheel and cursor (touch has its own host).

    public func handlePointerDown(pointPt: CGPoint, clickCount: Int, modifiers: KeyModifiers) -> Bool {
        if lastScrollbarThumb.height > 1 && lastScrollbarThumb.insetBy(dx: -5, dy: -4).contains(pointPt) {
            isDraggingScrollbar = true
            scrollbarGrabOffsetY = pointPt.y - lastScrollbarThumb.minY
            scrollbarHoldRemaining = 0.7
            updatePointer(at: pointPt, hoveredID: nil)
            return true
        }
        if lastScrollbarTrack.height > 1 && lastScrollbarTrack.insetBy(dx: -4, dy: 0).contains(pointPt) {
            let ratio = max(0, min(1, Float((pointPt.y - lastScrollbarTrack.minY) / max(1, lastScrollbarTrack.height))))
            scrollbarHoldRemaining = 0.7
            scroll.animateTo(ratio * scroll.maxOffset)
            requestRender(immediateWake: true)
            return true
        }
        if let hit = canvasHost?.lastScene?.hitTest(pointPt: pointPt), interactiveHitIds.contains(hit.id) {
            return false
        }
        guard let atlas = lastAtlas else {
            textSelection.clear()
            return false
        }
        if clickCount >= 2, textSelection.selectWord(at: pointPt, atlas: atlas) != nil {
            isSelectingText = false
            requestRender()
            return true
        }
        let inGutter = gutterRects.contains { $0.contains(pointPt) }
        // Shift-click: the selection goes from its anchor to here (and on with a drag), in the anchor's text.
        if modifiers.contains(.shift), let anchor = textSelection.anchor,
           let target = inGutter ? pointPt : textSelection.nearestTextPoint(to: pointPt, inBlock: anchor.blockIndex) {
            textSelection.isDragging = true
            textSelection.updateDrag(at: target, atlas: atlas)
            isSelectingText = true
            dragBlock = anchor.blockIndex
            updatePointer(at: pointPt, hoveredID: nil)
            requestRender()
            return true
        }
        // A press on blank space starts at the nearest text position; in a line-number gutter only a press on
        // text does.
        let target = inGutter ? pointPt : (textSelection.nearestTextPoint(to: pointPt) ?? pointPt)
        if textSelection.beginDrag(at: target, atlas: atlas) {
            isSelectingText = true
            dragBlock = textSelection.anchor?.blockIndex
            updatePointer(at: pointPt, hoveredID: nil)
            requestRender()
            return true
        }
        textSelection.clear()
        requestRender()
        return false
    }

    public func handlePointerDrag(pointPt: CGPoint) {
        if isDraggingScrollbar {
            let travel = max(1, Float(lastScrollbarTrack.height - lastScrollbarThumb.height))
            let newThumbY = Float(pointPt.y - scrollbarGrabOffsetY - lastScrollbarTrack.minY)
            let frac = max(0, min(1, newThumbY / travel))
            scrollbarHoldRemaining = 0.7
            scroll.snapTo(frac * scroll.maxOffset)
            requestRender(immediateWake: true)
            return
        }
        if isSelectingText, let atlas = lastAtlas, let target = textSelection.nearestTextPoint(to: pointPt, inBlock: dragBlock) {
            textSelection.updateDrag(at: target, atlas: atlas)
            requestRender()
        }
    }

    public func handlePointerUp(pointPt: CGPoint) {
        let wasDragging = isDraggingScrollbar || isSelectingText
        isDraggingScrollbar = false
        if isSelectingText {
            isSelectingText = false
            textSelection.endDrag()
            requestRender()
        }
        if wasDragging {
            updatePointer(at: pointPt, hoveredID: canvasHost?.lastScene?.hitTest(pointPt: pointPt)?.id)
        }
    }

    public func handleHover(id: String?, pointerPt: CGPoint?) {
        lastPointerPt = pointerPt
        updatePointer(at: pointerPt, hoveredID: id)
        requestRender()
    }

    private func updatePointer(at pointPt: CGPoint?, hoveredID: String?) {
        guard let pointPt else {
            pointer.update(.plain)
            return
        }
        pointer.update(ZeroKitPointerKind(preferredCursor(for: hoveredID, pointPt: pointPt)))
    }

    public func handleVerticalScroll(deltaY: Float, isPrecise: Bool, began: Bool, ended: Bool, viewportPt: CGSize) {
        let curEvent = NSApp.currentEvent
        let isMomentum = isPrecise && (curEvent?.type == .scrollWheel) && (curEvent?.momentumPhase != [])
        handleVerticalScroll(deltaY: deltaY, isPrecise: isPrecise, began: began, ended: ended, isMomentum: isMomentum,
                             isStatelessPrecise: false, viewportPt: viewportPt)
    }

    /// The canvas's call: momentum arrives marked as such, each event not ended (the glide is in motion until its end).
    public func handleVerticalScroll(deltaY: Float, isPrecise: Bool, began: Bool, ended: Bool, isMomentum: Bool,
                                     isStatelessPrecise: Bool, viewportPt: CGSize) {
        _ = viewportPt
        pacing.scrollEvent(momentum: isPrecise && isMomentum)
        if began {
            isDirectTouchGestureActive = isPrecise && !isMomentum
            isMomentumScrollActive = false
        }
        if isPrecise && isMomentum {
            isMomentumScrollActive = !ended
            lastMomentumEventTime = CACurrentMediaTime()
        } else if !isPrecise {
            isMomentumScrollActive = false
        }
        if isPrecise {
            let next = max(0, min(scroll.maxOffset, scroll.offset + deltaY))
            scroll.snapTo(next)
        } else {
            let target = max(0, min(scroll.maxOffset, scroll.offset + deltaY))
            scroll.animateTo(target)
        }
        if ended && isPrecise {
            isDirectTouchGestureActive = false
            isMomentumScrollActive = false
        }
        scrollbarHoldRemaining = 0.7
        requestRender(immediateWake: true)
    }

    public func handleHorizontalScroll(zoneID: String, deltaX: Float, isPrecise: Bool, began: Bool, ended: Bool, viewportPt: CGSize) {
        _ = isPrecise
        _ = began
        _ = ended
        _ = viewportPt
        guard zoneID == Self.horizontalScrollZoneID, maxHorizontalOffset > 0.5 else { return }
        let next = max(0, min(maxHorizontalOffset, horizontalOffset + deltaX))
        if abs(next - horizontalOffset) > 0.01 {
            horizontalOffset = next
            requestRender(immediateWake: true)
        }
    }

    public func preferredCursor(for hoveredID: String?, pointPt: CGPoint) -> NSCursor? {
        if isDraggingScrollbar { return .arrow }
        if isSelectingText { return .iBeam }
        if let hoveredID, interactiveHitIds.contains(hoveredID) { return .pointingHand }
        if selectableTextZones.contains(where: { $0.contains(pointPt) }) { return .iBeam }
        return .arrow
    }
    #endif

    // MARK: - Selection & Copy

    /// Makes the texts `build` gives the selectable texts of the view, building them only when `key` changes. A
    /// selection made in other text is dropped: its offsets would point elsewhere.
    private func useSelectionTexts(key: String, _ build: () -> [ZeroKitViewerSelectionText]) {
        guard key != selectionTextsKey else { return }
        let built = build()
        if built.map(\.text) != selectionTexts.map(\.text) {
            textSelection.clear()
        }
        selectionTexts = built
        selectionTextsKey = key
    }

    /// The selected part of the selectable text; a selection over both columns of a split diff joins its two
    /// parts with a newline.
    func selectedText() -> String {
        guard let a = textSelection.anchor, let h = textSelection.head, a != h else { return "" }
        let lo = min(a, h)
        let hi = max(a, h)
        var pieces: [String] = []
        for b in lo.blockIndex...hi.blockIndex where b >= 0 && b < selectionTexts.count {
            let text = selectionTexts[b].text
            let s = b == lo.blockIndex ? max(0, min(text.length, lo.utf16Offset)) : 0
            let e = b == hi.blockIndex ? max(0, min(text.length, hi.utf16Offset)) : text.length
            if e > s { pieces.append(text.substring(with: NSRange(location: s, length: e - s))) }
        }
        return pieces.joined(separator: "\n")
    }

    /// What the selection highlights, exactly what copy gives: the selected characters of each drawn line, and a
    /// narrow mark after a line whose line break is selected (at the start of an empty line), as editors draw a
    /// selected line end.
    func selectionHighlightRects(atlas: GlyphAtlas) -> [CGRect] {
        var rects = textSelection.selectionRects(atlas: atlas)
        guard let a = textSelection.anchor, let h = textSelection.head, a != h else { return rects }
        let lo = min(a, h)
        let hi = max(a, h)
        for line in textSelection.lines {
            guard let start = line.blockUTF16Start, line.blockIndex >= 0, line.blockIndex < selectionTexts.count else { continue }
            let text = selectionTexts[line.blockIndex].text
            let len = (line.text as NSString).length
            let lineBreak = TextSelectionAnchor(blockIndex: line.blockIndex, utf16Offset: start + len)
            guard start + len < text.length, text.character(at: start + len) == 10, lo <= lineBreak, lineBreak < hi else { continue }
            let x = line.rectPt.minX + atlas.xOffset(in: line.text, utf16Index: len, role: line.role, sizePt: line.sizePt)
            let w = max(4, atlas.measureWidth(text: " ", role: line.role, sizePt: line.sizePt))
            rects.append(CGRect(x: x, y: line.rectPt.minY, width: w, height: line.rectPt.height))
        }
        return rects
    }

    /// ⌘A: the whole selectable text of the view: the file (the lines not drawn too), a side-by-side diff's column
    /// (the one the selection or the last click is in), a unified diff's text, a Markdown preview's text.
    func selectAll() {
        // The texts of the view drawn last; none for an image or a message, or before the shown view is drawn.
        switch viewer?.activeTab?.content {
        case .text?, .markdown?, .diff?: break
        default: return
        }
        guard !selectionTexts.isEmpty, !selectionTextsKey.isEmpty else { return }
        let block = min(max(0, textSelection.anchor?.blockIndex ?? 0), selectionTexts.count - 1)
        textSelection.anchor = TextSelectionAnchor(blockIndex: block, utf16Offset: 0)
        textSelection.head = TextSelectionAnchor(blockIndex: block, utf16Offset: selectionTexts[block].text.length)
        textSelection.isDragging = false
        isSelectingText = false
        requestRender()
    }

    /// The selected text when it is on one line (a find query); nil for none or more than one line.
    func selectedSingleLineText() -> String? {
        let t = selectedText()
        return t.isEmpty || t.contains("\n") ? nil : t
    }

    /// Where the selection starts: its text (a diff's column) and the row of the view its line is on.
    func selectionStartRow() -> (block: Int, row: Int)? {
        guard let a = textSelection.anchor, let h = textSelection.head else { return nil }
        let lo = min(a, h)
        guard lo.blockIndex >= 0, lo.blockIndex < selectionTexts.count else { return nil }
        let row = selectionTexts[lo.blockIndex].rowRanges.firstIndex { r in
            r.map { lo.utf16Offset >= $0.location && lo.utf16Offset <= $0.location + $0.length } ?? false
        }
        return row.map { (lo.blockIndex, $0) }
    }

    /// Gives the canvas the keyboard (a bar of the viewer closed with Esc).
    func takeKeyboard() {
        #if os(macOS)
        guard let canvasView = canvasHost as? ZeroKitCanvasView, let window = canvasView.window else { return }
        window.makeFirstResponder(canvasView)
        #endif
    }

    #if os(macOS)

    // MARK: - Keyboard

    /// The read-only view's keys while the canvas has the keyboard: ↑/↓ a row; Page Up/Down and Space/⇧Space a page
    /// less a row; Home/End and ⌘↑/⌘↓ the top and the bottom; ←/→ a few characters sideways while a line is wider
    /// than the pane. The canvas also offers ⌘ keys here while another view has the keyboard: those are not taken.
    public func handleKeyDown(_ event: KeyEvent) -> Bool {
        guard let canvasView = canvasHost as? ZeroKitCanvasView, canvasView.window?.firstResponder === canvasView else { return false }
        let mods = event.modifiers
        let page = max(rowStep, Float(lastViewportPt.height) - rowStep)
        switch event.keyCode {
        case 126 where mods.isEmpty: scrollByKey(to: scroll.offset - rowStep)
        case 125 where mods.isEmpty: scrollByKey(to: scroll.offset + rowStep)
        case 126 where mods == .command, 115 where mods.isEmpty: scrollByKey(to: 0)
        case 125 where mods == .command, 119 where mods.isEmpty: scrollByKey(to: scroll.maxOffset)
        case 116 where mods.isEmpty, 49 where mods == .shift: scrollByKey(to: scroll.offset - page)
        case 121 where mods.isEmpty, 49 where mods.isEmpty: scrollByKey(to: scroll.offset + page)
        case 123 where mods.isEmpty: scrollSidewaysByKey(-1)
        case 124 where mods.isEmpty: scrollSidewaysByKey(1)
        default: return false
        }
        return true
    }

    private func scrollByKey(to offset: Float) {
        scroll.snapTo(offset)
        scrollbarHoldRemaining = 0.7
        requestRender(immediateWake: true)
    }

    /// Four characters of the source text sideways (a read-only view takes ← and → also with nothing to scroll).
    private func scrollSidewaysByKey(_ direction: Float) {
        guard maxHorizontalOffset > 0.5 else { return }
        let step = Float(lastAtlas?.measureWidth(text: "0000", role: .mono, sizePt: 12.5) ?? 30)
        horizontalOffset = max(0, min(maxHorizontalOffset, horizontalOffset + direction * step))
        requestRender(immediateWake: true)
    }
    #endif

    /// Edit › Copy, ⌘C and the context menu's Copy reach the canvas view, which asks these two.
    public func canCopyReadOnlySelection() -> Bool {
        textSelection.hasSelection
    }

    @discardableResult
    public func copyReadOnlySelection() -> Bool {
        let txt = selectedText()
        guard !txt.isEmpty else { return false }
        YahuiPasteboard.copy(txt)
        return true
    }

    #if os(macOS)
    public func contextMenu(at pointPt: CGPoint, hit: HitRegion?, defaultMenu: NSMenu?) -> NSMenu? {
        _ = pointPt
        _ = hit
        _ = defaultMenu
        guard let viewer, let tab = viewer.activeTab else { return nil }
        let menu = NSMenu(title: "Viewer")
        if textSelection.hasSelection {
            let copyItem = NSMenuItem(title: "Copy", action: #selector(ZeroKitCanvasView.copy(_:)), keyEquivalent: "c")
            copyItem.target = canvasHost as? ZeroKitCanvasView
            menu.addItem(copyItem)
            menu.addItem(.separator())
        }
        let copyPath = NSMenuItem(title: "Copy Path", action: #selector(menuCommand(_:)), keyEquivalent: "")
        copyPath.representedObject = "copyPath"
        copyPath.target = self
        menu.addItem(copyPath)

        if tab.preview {
            let pin = NSMenuItem(title: "Keep Open", action: #selector(menuCommand(_:)), keyEquivalent: "")
            pin.representedObject = "keepOpen"
            pin.target = self
            menu.addItem(pin)
        }
        if tab.isDiff {
            let patch = NSMenuItem(title: "Copy Patch", action: #selector(menuCommand(_:)), keyEquivalent: "")
            patch.representedObject = "copyPatch"
            patch.target = self
            menu.addItem(patch)
            let openF = NSMenuItem(title: "Open File", action: #selector(menuCommand(_:)), keyEquivalent: "")
            openF.representedObject = "openFile"
            openF.target = self
            menu.addItem(openF)
        } else {
            let wrap = NSMenuItem(title: viewer.wrapLines ? "Disable Word Wrap" : "Enable Word Wrap", action: #selector(menuCommand(_:)), keyEquivalent: "")
            wrap.representedObject = "toggleWrap"
            wrap.target = self
            menu.addItem(wrap)
        }
        if viewer.model?.isThisMac(tab.file.machineId) == true {
            menu.addItem(.separator())
            let rev = NSMenuItem(title: "Reveal in Finder", action: #selector(menuCommand(_:)), keyEquivalent: "")
            rev.representedObject = "revealInFinder"
            rev.target = self
            menu.addItem(rev)
            let ext = NSMenuItem(title: "Open Externally", action: #selector(menuCommand(_:)), keyEquivalent: "")
            ext.representedObject = "openExternal"
            ext.target = self
            menu.addItem(ext)
        }
        return menu
    }

    @objc private func menuCommand(_ sender: NSMenuItem) {
        if let cmd = sender.representedObject as? String {
            viewer?.command(cmd)
        }
    }
    #endif

    // MARK: - Helpers

    private func resolveTexturePool() -> TexturePool? {
        if let existing = texturePool { return existing }
        guard let comp = canvasHost?.compositor else { return nil }
        let pool = TexturePool(device: comp.device, commandQueue: comp.commandQueue, maxBudgetMB: 128)
        texturePool = pool
        return pool
    }

    private func texture(forKey key: String, asset: ZeroKitRasterAsset) -> MTLTexture? {
        guard let pool = resolveTexturePool() else { return nil }
        if let existing = pool.texture(forKey: key) { return existing }
        return pool.uploadCGImage(asset.cgImage, forKey: key, generateMipmaps: true)
    }

    private func wrapMonoLine(_ line: String, sizePt: CGFloat, maxWidthPt: Float, atlas: GlyphAtlas) -> [String] {
        guard !line.isEmpty else { return [""] }
        let fullW = Float(atlas.measureWidth(text: line, role: .mono, sizePt: sizePt))
        if fullW <= maxWidthPt { return [line] }
        var result: [String] = []
        var cur = ""
        for ch in line {
            let candidate = cur + String(ch)
            if !cur.isEmpty && Float(atlas.measureWidth(text: candidate, role: .mono, sizePt: sizePt)) > maxWidthPt {
                result.append(cur)
                cur = String(ch)
            } else {
                cur = candidate
            }
        }
        if !cur.isEmpty { result.append(cur) }
        return result.isEmpty ? [""] : result
    }

    /// A list item's marker edge and text edge, in the markers' face.
    private func listItemLayout(indent: Int, marker: String, column: [String], atlas: GlyphAtlas) -> (markerRight: Float, text: Float) {
        ZeroKitMarkdown.listLayout(indent: indent, marker: marker, column: column) {
            Float(atlas.measureWidth(text: $0, role: .medium, sizePt: 13.5 * CGFloat(textScale)))
        }
    }

    private func wrapProseLine(_ line: String, role: FontRole, sizePt: CGFloat, maxWidthPt: Float, atlas: GlyphAtlas) -> [String] {
        guard !line.isEmpty else { return [""] }
        let words = line.split(separator: " ", omittingEmptySubsequences: false).map(String.init)
        var out: [String] = []
        var cur = ""
        for w in words {
            let cand = cur.isEmpty ? w : (cur + " " + w)
            if !cur.isEmpty && Float(atlas.measureWidth(text: cand, role: role, sizePt: sizePt)) > maxWidthPt {
                out.append(cur)
                cur = w
            } else {
                cur = cand
            }
        }
        if !cur.isEmpty { out.append(cur) }
        return out.isEmpty ? [""] : out
    }

    /// The spans of one wrapped segment (`utf16Range` of the logical line), each keeping its own role.
    static func sliceSpans(_ spans: [ZeroKitCodeHighlighter.Span], utf16Range: NSRange) -> [ZeroKitCodeHighlighter.Span] {
        var out: [ZeroKitCodeHighlighter.Span] = []
        var pos = 0
        for span in spans {
            let ns = span.text as NSString
            let a = max(utf16Range.location, pos)
            let b = min(NSMaxRange(utf16Range), pos + ns.length)
            if b > a {
                out.append(ZeroKitCodeHighlighter.Span(role: span.role, text: ns.substring(with: NSRange(location: a - pos, length: b - a))))
            }
            pos += ns.length
        }
        return out
    }

    private func inlinesPlainText(_ inlines: [ZeroKitMarkdown.InlineNode]) -> String {
        inlines.map(\.plainText).joined()
    }

    private func firstLinkHref(in inlines: [ZeroKitMarkdown.InlineNode]) -> String? {
        for n in inlines {
            if case .text(_, let style) = n, case .link(let url)? = style.target { return url }
        }
        return nil
    }
}

#if os(macOS)
extension ZeroKitViewerCanvasController: ZeroKitPageController {}
#endif
