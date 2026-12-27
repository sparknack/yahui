#if os(macOS)
import AppKit
import AppState
import AVKit
import DesignSystem
import SwiftUI
import ZeroKitMac

// MARK: - Container NSView (Metal + AVPlayer + Keyboard Shortcuts)

@MainActor public final class ZeroKitViewerContainerView: NSView {
    public let canvasView: ZeroKitCanvasView
    public weak var viewer: ZeroKitViewerController?
    private var playerView: AVPlayerView?
    private var preservedWindowOpaque: Bool?
    private var preservedWindowBackground: NSColor?
    private var endProgrammaticResizeWorkItem: DispatchWorkItem?

    public init(controller: ZeroKitViewerController) throws {
        let view = try ZeroKitCanvasView(frame: .zero)
        view.behindWindowMode = .transparentOverlay
        view.followSystemAppearance = false
        view.controller = controller.canvasController
        self.canvasView = view
        self.viewer = controller
        super.init(frame: .zero)
        wantsLayer = true
        layer?.backgroundColor = nil
        controller.canvasController.canvasClaims.claim(self)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    public override func viewDidMoveToWindow() {
        if let w = window {
            let prevOpaque = w.isOpaque
            let prevBg = w.backgroundColor
            preservedWindowOpaque = prevOpaque
            preservedWindowBackground = prevBg
            if canvasView.superview !== self {
                canvasView.frame = bounds
                addSubview(canvasView)
            }
            super.viewDidMoveToWindow()
            restoreWindowBackdrop(w, opaque: prevOpaque, background: prevBg)
        } else {
            super.viewDidMoveToWindow()
        }
    }

    /// The canvas takes the container's size in the same call that resizes the container, so its synchronous
    /// present lands in the same frame instead of waiting for the next layout pass.
    public override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        syncCanvasFrame()
    }

    public override func layout() {
        super.layout()
        syncCanvasFrame()
        syncMediaOverlay()
        if let w = window, let op = preservedWindowOpaque {
            restoreWindowBackdrop(w, opaque: op, background: preservedWindowBackground)
        }
    }

    private func syncCanvasFrame() {
        if canvasView.frame != bounds {
            if window != nil && !inLiveResize && canvasView.frame.size != bounds.size {
                canvasView.isProgrammaticLiveResize = true
                endProgrammaticResizeWorkItem?.cancel()
                let work = DispatchWorkItem { [weak self] in
                    guard let self else { return }
                    if !self.inLiveResize {
                        self.canvasView.isProgrammaticLiveResize = false
                    }
                }
                endProgrammaticResizeWorkItem = work
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.18, execute: work)
            }
            canvasView.frame = bounds
        }
    }

    public func syncMediaOverlay() {
        guard let shown = viewer?.media.shown else {
            playerView?.player = nil
            playerView?.isHidden = true
            return
        }
        let pv: AVPlayerView
        if let existing = playerView {
            pv = existing
        } else {
            let created = AVPlayerView(frame: .zero)
            created.controlsStyle = .inline
            addSubview(created)
            playerView = created
            pv = created
        }
        if pv.player !== shown.player {
            pv.player = shown.player
        }
        pv.isHidden = false
        let f = shown.frame.isEmpty ? bounds.insetBy(dx: 12, dy: 12) : shown.frame
        // Flip top-down Y into AppKit bottom-up coordinates when non-flipped.
        let flippedY = isFlipped ? f.minY : (bounds.height - f.maxY)
        pv.frame = CGRect(x: f.minX, y: flippedY, width: max(1, f.width), height: max(1, f.height))
    }

    private func restoreWindowBackdrop(_ w: NSWindow, opaque: Bool, background: NSColor?) {
        if w.isOpaque != opaque { w.isOpaque = opaque }
        if w.backgroundColor != background { w.backgroundColor = background }
        if canvasView.metalLayer.isOpaque { canvasView.metalLayer.isOpaque = false }
        if canvasView.metalLayer.backgroundColor != nil { canvasView.metalLayer.backgroundColor = nil }
    }

    public override func performKeyEquivalent(with event: NSEvent) -> Bool {
        guard let v = viewer,
              window?.firstResponder.map({ ($0 as? NSView)?.isDescendant(of: self) ?? false }) == true,
              let cmd = Self.command(for: event) else {
            return super.performKeyEquivalent(with: event)
        }
        v.command(cmd)
        return true
    }

    public override func keyDown(with event: NSEvent) {
        guard let v = viewer else { super.keyDown(with: event); return }
        let mods = event.modifierFlags.intersection([.command, .option, .control, .shift])
        // Esc dismisses overlays first, else closes/restores viewer
        if event.keyCode == 53 && mods.isEmpty {
            if v.findBarVisible { v.findBarVisible = false; return }
            if v.gotoBarVisible { v.gotoBarVisible = false; return }
            v.onCloseRequested?("escape")
            return
        }
        // F7 / Shift+F7 step diff hunks
        if event.keyCode == 98 {
            v.command(mods.contains(.shift) ? "prevHunk" : "nextHunk")
            return
        }
        // J / K step changed files in diff tabs
        if mods.isEmpty, v.activeTab?.isDiff == true {
            let k = event.charactersIgnoringModifiers?.lowercased() ?? ""
            if k == "j" { v.command("nextFile"); return }
            if k == "k" { v.command("prevFile"); return }
        }
        super.keyDown(with: event)
    }

    static func command(for e: NSEvent) -> String? {
        let f = e.modifierFlags.intersection(.deviceIndependentFlagsMask)
        let k = e.charactersIgnoringModifiers?.lowercased() ?? ""
        if f == .command {
            switch k {
            case "w": return "closeTab"
            case "f": return "find"
            case "g": return "findNext"
            case "l": return "gotoLine"
            // The canvas's Select All acts on an editable text only; Edit › Select All's key comes here first.
            case "a": return "selectAll"
            case "e": return "useSelectionForFind"
            default: return nil
            }
        }
        if f == .control && k == "g" { return "gotoLine" }
        if f == .option && k == "z" { return "toggleWrap" }
        if f == [.command, .shift] {
            switch k {
            case "g": return "findPrevious"
            case "v": return "togglePreview"
            default: return nil
            }
        }
        if e.keyCode == 48, f.contains(.control) {
            return f.contains(.shift) ? "previousTab" : "nextTab"
        }
        return nil
    }

    // MARK: Edit › Find

    // The menu's Find items go to the first responder and on: the canvas does not implement them, so they reach
    // its container.
    @objc public func performFindPanelAction(_ sender: Any?) {
        if let c = Self.findCommand(tag: Self.tag(of: sender)) { viewer?.command(c) }
    }

    @objc public override func performTextFinderAction(_ sender: Any?) {
        if let c = Self.findCommand(tag: Self.tag(of: sender)) { viewer?.command(c) }
    }

    private static func tag(of sender: Any?) -> Int {
        (sender as? NSMenuItem)?.tag ?? (sender as? NSControl)?.tag ?? NSTextFinder.Action.showFindInterface.rawValue
    }

    /// The viewer's command for a find item's tag (`NSTextFinder.Action`; the older find panel's tags are the same
    /// numbers); nil for replacing, which a read-only view does not do.
    static func findCommand(tag: Int) -> String? {
        switch NSTextFinder.Action(rawValue: tag) {
        case .showFindInterface?: "find"
        case .nextMatch?: "findNext"
        case .previousMatch?: "findPrevious"
        case .setSearchString?: "useSelectionForFind"
        default: nil
        }
    }
}

extension ZeroKitViewerContainerView: NSMenuItemValidation {
    public func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        switch menuItem.action {
        case #selector(performFindPanelAction(_:)), #selector(performTextFinderAction(_:)):
            guard let viewer, viewer.activeTab != nil, let c = Self.findCommand(tag: menuItem.tag) else { return false }
            return c != "useSelectionForFind" || viewer.canvasController.selectedSingleLineText() != nil
        default:
            return true
        }
    }
}

public struct ZeroKitViewerCanvasRepresentable: NSViewRepresentable {
    let controller: ZeroKitViewerController
    let theme: Theme
    /// The chat's text size in percent, which the viewer's text follows.
    let textZoom: Int
    let mediaShownKey: String?

    public func makeNSView(context: Context) -> ZeroKitViewerContainerView {
        try! ZeroKitViewerContainerView(controller: controller)
    }

    public func updateNSView(_ container: ZeroKitViewerContainerView, context: Context) {
        if container.viewer !== controller {
            container.viewer?.canvasController.canvasClaims.release(container)
            container.viewer = controller
            container.canvasView.controller = controller.canvasController
            controller.canvasController.canvasClaims.claim(container)
        }
        let changed = controller.theme.id != theme.id
        controller.setTheme(theme.id)
        controller.setTextZoom(percent: textZoom)
        container.canvasView.isLightMode = (theme.appearance == .light)
        container.syncMediaOverlay()
        if changed {
            controller.canvasController.requestRender()
        }
        _ = mediaShownKey
    }

    public static func dismantleNSView(_ container: ZeroKitViewerContainerView, coordinator: ()) {
        container.viewer?.canvasController.canvasClaims.release(container)
    }
}

/// One of the views that would draw the viewer (`ZeroKitCanvasClaims`): the newest holds it.
extension ZeroKitViewerContainerView: ZeroKitCanvasClaimant {
    public var claimedCanvas: (any ZeroKitCanvasHost)? { canvasView }
    public func holdChanged(_ holds: Bool) {}
}

// MARK: - ZeroKitViewerPaneView (SwiftUI Chrome + Metal Body)

public struct ZeroKitViewerPaneView: View {
    @Bindable var controller: ZeroKitViewerController
    let onToggleRenderer: (() -> Void)?

    @Environment(\.theme) private var theme
    @FocusState private var findFieldFocused: Bool
    @FocusState private var gotoFieldFocused: Bool

    public init(controller: ZeroKitViewerController, onToggleRenderer: (() -> Void)? = nil) {
        self.controller = controller
        self.onToggleRenderer = onToggleRenderer
    }

    public var body: some View {
        VStack(spacing: 0) {
            topTabBar
            Divider().overlay(theme.color(.line).opacity(0.65))
            if let tab = controller.activeTab {
                subtitleStrip(tab: tab)
                Divider().overlay(theme.color(.line).opacity(0.4))
            }
            if controller.findBarVisible {
                findBar
                Divider().overlay(theme.color(.line).opacity(0.5))
            } else if controller.gotoBarVisible {
                gotoBar
                Divider().overlay(theme.color(.line).opacity(0.5))
            }
            ZeroKitViewerCanvasRepresentable(
                controller: controller,
                theme: theme,
                textZoom: controller.model?.preferences.chatZoomPercent ?? 100,
                mediaShownKey: controller.media.shown.map { "\($0.tabId):\($0.frame.debugDescription)" }
            )
            .zeroKitPointerStyle(controller.canvasController.pointer)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        // Each ⌘F puts the keyboard in the find field, also with the bar shown.
        .onChange(of: controller.findFocusSerial) { _, _ in
            findFieldFocused = true
        }
        .onChange(of: controller.gotoBarVisible) { _, show in
            if show { gotoFieldFocused = true }
        }
    }

    // MARK: - Top Tab Bar & Contextual Controls

    private var topTabBar: some View {
        HStack(spacing: 6) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 4) {
                    ForEach(controller.tabs) { tab in
                        tabChip(tab)
                    }
                }
                .padding(.vertical, 4)
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            HStack(spacing: 4) {
                if let tab = controller.activeTab {
                    contextualToolbar(for: tab)
                }
                if let onToggleRenderer {
                    Button {
                        onToggleRenderer()
                    } label: {
                        Text("ZK")
                            .font(.system(size: 10.5, weight: .semibold))
                            .padding(.horizontal, 6)
                            .padding(.vertical, 3)
                            .background(theme.color(.link).opacity(0.14), in: RoundedRectangle(cornerRadius: 5))
                            .foregroundStyle(theme.color(.link))
                    }
                    .buttonStyle(.plain)
                    .help("Switch File Viewer to Web renderer")
                }
                Button {
                    controller.onToggleMaximize?()
                } label: {
                    Image(systemName: controller.maximized ? "arrow.down.right.and.arrow.up.left" : "arrow.up.left.and.arrow.down.right")
                        .font(.system(size: 11, weight: .medium))
                        .frame(width: 24, height: 22)
                }
                .buttonStyle(.plain)
                .foregroundStyle(theme.color(.secondary))
                .help(controller.maximized ? "Restore" : "Maximize")

                Button {
                    controller.onCloseRequested?("close")
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 11, weight: .medium))
                        .frame(width: 24, height: 22)
                }
                .buttonStyle(.plain)
                .foregroundStyle(theme.color(.secondary))
                .help("Close Viewer")
            }
        }
        .padding(.horizontal, 8)
        .frame(height: 34)
        .background(theme.color(.code).opacity(0.32))
    }

    @ViewBuilder
    private func tabChip(_ tab: ZeroKitViewerTab) -> some View {
        let active = (tab.id == controller.activeTabId)
        HStack(spacing: 5) {
            if let st = tab.diffStatus {
                Text(diffBadgeLetter(st))
                    .font(.system(size: 9.5, weight: .bold, design: .monospaced))
                    .foregroundStyle(diffBadgeColor(st))
            } else {
                Image(systemName: "doc.text")
                    .font(.system(size: 10))
                    .foregroundStyle(theme.color(.secondary))
            }
            Text(tab.title)
                .font(.system(size: 11.5, weight: active ? .semibold : .regular))
                .italic(tab.preview)
                .lineLimit(1)
                .foregroundStyle(active ? theme.color(.text) : theme.color(.secondary))

            Button {
                controller.closeTab(tab.id)
            } label: {
                Image(systemName: "xmark")
                    .font(.system(size: 8.5, weight: .bold))
                    .foregroundStyle(theme.color(.secondary).opacity(0.8))
                    .frame(width: 14, height: 14)
            }
            .buttonStyle(.plain)
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
        .background(
            RoundedRectangle(cornerRadius: 6)
                .fill(active ? theme.color(.code).opacity(0.9) : Color.clear)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 6)
                .stroke(active ? theme.color(.line).opacity(0.75) : Color.clear, lineWidth: 0.75)
        )
        .contentShape(Rectangle())
        .onTapGesture(count: 2) {
            controller.selectTab(tab.id)
            controller.pinTab(tab.id)
        }
        .onTapGesture {
            controller.selectTab(tab.id)
        }
        .contextMenu {
            tabChipContextMenu(tab)
        }
    }

    @ViewBuilder
    private func tabChipContextMenu(_ tab: ZeroKitViewerTab) -> some View {
        if tab.preview {
            Button("Keep Open") { controller.command("keepOpen", tabId: tab.id) }
        }
        Button("Close") { controller.command("closeTab", tabId: tab.id) }
        Button("Close Others") { controller.command("closeOtherTabs", tabId: tab.id) }
        Button("Close All") { controller.command("closeAllTabs", tabId: tab.id) }
        Divider()
        Button("Copy Path") { controller.command("copyPath", tabId: tab.id) }
        if tab.isDiff {
            Button("Copy Patch") { controller.command("copyPatch", tabId: tab.id) }
            Button("Open File") { controller.command("openFile", tabId: tab.id) }
        }
        if controller.model?.isThisMac(tab.file.machineId) == true {
            Divider()
            Button("Reveal in Finder") { controller.command("revealInFinder", tabId: tab.id) }
            Button("Open Externally") { controller.command("openExternal", tabId: tab.id) }
        }
    }

    @ViewBuilder
    private func contextualToolbar(for tab: ZeroKitViewerTab) -> some View {
        if case .markdown = tab.content {
            HStack(spacing: 2) {
                Button("Preview") {
                    if tab.showMarkdownSource { controller.command("togglePreview", tabId: tab.id) }
                }
                .buttonStyle(.plain)
                .font(.system(size: 10.5, weight: !tab.showMarkdownSource ? .semibold : .regular))
                .padding(.horizontal, 6)
                .padding(.vertical, 3)
                .background(!tab.showMarkdownSource ? theme.color(.code) : Color.clear, in: RoundedRectangle(cornerRadius: 4))

                Button("Source") {
                    if !tab.showMarkdownSource { controller.command("togglePreview", tabId: tab.id) }
                }
                .buttonStyle(.plain)
                .font(.system(size: 10.5, weight: tab.showMarkdownSource ? .semibold : .regular))
                .padding(.horizontal, 6)
                .padding(.vertical, 3)
                .background(tab.showMarkdownSource ? theme.color(.code) : Color.clear, in: RoundedRectangle(cornerRadius: 4))
            }
            .foregroundStyle(theme.color(.text))
        }

        if case .diff(let doc, _, _, _, _, _) = tab.content {
            HStack(spacing: 4) {
                if doc.additions > 0 {
                    Text("+\(doc.additions)")
                        .font(.system(size: 10.5, weight: .semibold, design: .monospaced))
                        .foregroundStyle(theme.color(.diffAddText))
                }
                if doc.deletions > 0 {
                    Text("-\(doc.deletions)")
                        .font(.system(size: 10.5, weight: .semibold, design: .monospaced))
                        .foregroundStyle(theme.color(.diffRemoveText))
                }
                Button { controller.command("prevHunk") } label: {
                    Image(systemName: "chevron.up").font(.system(size: 10.5, weight: .medium))
                }
                .buttonStyle(.plain).help("Previous change (⇧F7)")
                Button { controller.command("nextHunk") } label: {
                    Image(systemName: "chevron.down").font(.system(size: 10.5, weight: .medium))
                }
                .buttonStyle(.plain).help("Next change (F7)")

                // Side by side only where the pane has room for it.
                if controller.diffWide {
                    HStack(spacing: 1) {
                        Button("Unified") { controller.setDiffLayout("unified") }
                            .buttonStyle(.plain)
                            .font(.system(size: 10.5, weight: controller.diffLayout == "unified" ? .semibold : .regular))
                            .padding(.horizontal, 5).padding(.vertical, 2)
                            .background(controller.diffLayout == "unified" ? theme.color(.code) : Color.clear, in: RoundedRectangle(cornerRadius: 4))
                        Button("Split") { controller.setDiffLayout("split") }
                            .buttonStyle(.plain)
                            .font(.system(size: 10.5, weight: controller.diffLayout == "split" ? .semibold : .regular))
                            .padding(.horizontal, 5).padding(.vertical, 2)
                            .background(controller.diffLayout == "split" ? theme.color(.code) : Color.clear, in: RoundedRectangle(cornerRadius: 4))
                    }
                }
            }
            .foregroundStyle(theme.color(.secondary))
        }

        Button {
            controller.command("toggleWrap")
        } label: {
            Image(systemName: "text.word.spacing")
                .font(.system(size: 11))
                .foregroundStyle(controller.wrapLines ? theme.color(.link) : theme.color(.secondary))
                .frame(width: 22, height: 22)
        }
        .buttonStyle(.plain)
        .help("Toggle Word Wrap (⌥Z)")

        Button {
            controller.command("find")
        } label: {
            Image(systemName: "magnifyingglass")
                .font(.system(size: 11))
                .foregroundStyle(controller.findBarVisible ? theme.color(.link) : theme.color(.secondary))
                .frame(width: 22, height: 22)
        }
        .buttonStyle(.plain)
        .help("Find (⌘F)")
    }

    // MARK: - Path Strip & Search/Goto Bars

    private func subtitleStrip(tab: ZeroKitViewerTab) -> some View {
        HStack(spacing: 8) {
            Text(tab.file.path)
                .font(.system(size: 11, design: .monospaced))
                .foregroundStyle(theme.color(.secondary))
                .lineLimit(1)
                .truncationMode(.middle)
            Spacer(minLength: 8)
            Text(metaSummary(for: tab))
                .font(.system(size: 11))
                .foregroundStyle(theme.color(.secondary).opacity(0.85))
                .lineLimit(1)
        }
        .padding(.horizontal, 10)
        .frame(height: 24)
        .background(theme.color(.code).opacity(0.18))
    }

    private var findBar: some View {
        HStack(spacing: 6) {
            Image(systemName: "magnifyingglass")
                .font(.system(size: 11))
                .foregroundStyle(theme.color(.secondary))
            TextField("Find in file", text: Binding(
                get: { controller.findQuery },
                set: { controller.updateFindQuery($0, jumpToFirst: true) }
            ))
            .textFieldStyle(.plain)
            .font(.system(size: 12))
            .focused($findFieldFocused)
            .onSubmit { controller.stepFindMatch(delta: 1) }
            .onExitCommand { controller.closeFindBar() }

            if !controller.findQuery.isEmpty {
                let countText = controller.findMatches.isEmpty
                    ? "0 matches"
                    : "\(controller.findMatchIndex + 1) of \(controller.findMatches.count)"
                Text(countText)
                    .font(.system(size: 11))
                    .foregroundStyle(theme.color(.secondary))
            }
            Button { controller.stepFindMatch(delta: -1) } label: {
                Image(systemName: "chevron.up").font(.system(size: 11))
            }.buttonStyle(.plain)
            Button { controller.stepFindMatch(delta: 1) } label: {
                Image(systemName: "chevron.down").font(.system(size: 11))
            }.buttonStyle(.plain)
            Button { controller.findBarVisible = false } label: {
                Image(systemName: "xmark").font(.system(size: 10))
            }.buttonStyle(.plain)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 5)
        .background(theme.color(.code).opacity(0.45))
    }

    private var gotoBar: some View {
        HStack(spacing: 6) {
            Text("Go to line:")
                .font(.system(size: 11.5, weight: .medium))
                .foregroundStyle(theme.color(.secondary))
            TextField("Line number", text: $controller.gotoInput)
                .textFieldStyle(.plain)
                .font(.system(size: 12, design: .monospaced))
                .focused($gotoFieldFocused)
                .onSubmit { controller.jumpToLine(controller.gotoInput) }
                .onExitCommand { controller.closeGotoBar() }
            Button("Go") { controller.jumpToLine(controller.gotoInput) }
                .buttonStyle(.plain)
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(theme.color(.link))
            Button { controller.gotoBarVisible = false } label: {
                Image(systemName: "xmark").font(.system(size: 10))
            }.buttonStyle(.plain)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 5)
        .background(theme.color(.code).opacity(0.45))
    }

    private func metaSummary(for tab: ZeroKitViewerTab) -> String {
        switch tab.content {
        case .loading: return "Loading…"
        case .text(let lines, let lang, let bytes, _, let partial):
            let sz = ByteCountFormatter.string(fromByteCount: Int64(bytes), countStyle: .file)
            return "\(lang.label) · \(lines.count) lines\(partial ? "…" : "") · \(sz)"
        case .markdown(let source, _, let bytes, _):
            let lines = ZeroKitDiffEngine.splitLines(source).count
            let sz = ByteCountFormatter.string(fromByteCount: Int64(bytes), countStyle: .file)
            return "Markdown · \(lines) lines · \(sz)"
        case .diff(let doc, _, _, let status, let section, let lang):
            return "\(lang.label) · \(section) (\(status)) · \(doc.hunkCount) hunks"
        case .image(let asset, let bytes, let mime, _):
            return "\(asset.cgImage.width)×\(asset.cgImage.height) · \(mime) · \(ByteCountFormatter.string(fromByteCount: Int64(bytes), countStyle: .file))"
        case .imageDiff(_, _, let status, _, _):
            return "Image diff · \(status)"
        case .media(let bytes, let mime):
            return "\(mime) · \(ByteCountFormatter.string(fromByteCount: Int64(bytes), countStyle: .file))"
        case .message(_, _, let code, _, _, _):
            return code ?? ""
        }
    }

    private func diffBadgeLetter(_ status: String) -> String {
        switch status.lowercased() {
        case "added", "untracked": return "A"
        case "deleted", "removed": return "D"
        case "renamed", "moved": return "R"
        case "conflicted", "conflict": return "U"
        default: return "M"
        }
    }

    private func diffBadgeColor(_ status: String) -> Color {
        switch status.lowercased() {
        case "added", "untracked": return theme.color(.diffAddText)
        case "deleted", "removed": return theme.color(.diffRemoveText)
        default: return theme.color(.link)
        }
    }
}
#endif
