import AppState
import DesignSystem
import SwiftUI

/// A control of the plate header, for fitting them into a narrow pane.
public enum HeaderControl: CaseIterable, Sendable {
    case mode, copy, splitRight, splitDown, maximize, close

    /// Kept longest first: Close and the chat/terminal switch stay until only the menu fits.
    public static let keepOrder: [HeaderControl] = [.close, .mode, .maximize, .splitRight, .splitDown, .copy]

    /// Which of the `present` controls a header of `width` shows, and whether it needs the "…"
    /// menu for the rest (narrow layouts). The title keeps `titleMin` first; then
    /// controls go by `keepOrder`; at the smallest only the title's start and "…" remain.
    public static func fit(present: [HeaderControl], width: Double, titleMin: Double = 36) -> (shown: [HeaderControl], overflow: Bool) {
        typealias L = DesignTokens.Layout
        let slot = Double(L.macPaneControl + L.macPaneControlSpacing)
        // Leading and trailing insets, the provider mark, two spacings and the title's minimum.
        let fixed = Double(L.macPlateHeaderLeading + L.macPlateHeaderTrailing + L.macProviderMark + 2 * L.macPlateHeaderSpacing) + titleMin
        let room = max(0, width - fixed)
        if Double(present.count) * slot <= room { return (present, false) }
        let n = max(0, Int((room - slot) / slot))   // one slot goes to "…"
        let keep = Set(keepOrder.filter(present.contains).prefix(n))
        return (present.filter(keep.contains), true)
    }
}

/// The plate header: the provider mark, the title (inline rename on
/// double-click), status and pending marks, and Split Right, Split Down,
/// Maximize and Close Pane. Controls on any plate focus that plate and act
/// at once; entries the runtime cannot do are hidden, transient reasons
/// disable them with the reason. Dragging the header moves or swaps
/// the pane.
struct PlateHeader: View {
    let model: AppModel
    let tab: TabInfo
    let paneId: String
    let pane: PaneInfo?
    let terminal: TerminalInfo?
    let maximized: Bool
    let focused: Bool
    /// The pointer is over the plate: an unfocused plate shows its controls.
    var hovered = false
    /// The plate's width: below `subtitleMinWidth` the subtitle is dropped.
    var width: Double = .infinity
    let drag: PaneDragHandler
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    static let subtitleMinWidth: Double = 240

    private typealias Layout = DesignTokens.Layout
    private var machineId: String { model.window.selectedWorkspace?.machineId ?? "" }

    private var title: String { model.paneName(paneId, machineId: machineId) }

    private var subtitle: String? {
        var parts: [String] = []
        if let s = StatusMark.aggregate(terminal.map { [$0] } ?? []), s.state != .idle { parts.append(s.text) }
        if let cwd = terminal?.cwd { parts.append(model.displayPath(cwd, machineId: machineId)) }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    private var renaming: Bool { model.dialogs.rename.map { $0.object == .pane && $0.id == paneId } ?? false }

    var body: some View {
        let _ = PerfProbe.count("PlateHeader")
        let shortcuts = model.shortcuts
        HStack(spacing: Layout.macPlateHeaderSpacing) {
            // An agent being started (a pending pane's too): its launcher's mark until the agent is known.
            AgentMark(kind: terminal?.agentKind ?? model.paneLaunch(machineId, paneId)?.agent,
                      size: Layout.macProviderMark, tint: .nativeSecondary)
            if renaming {
                InlineRenameField(model: model, placeholder: L10n.t("rename.placeholder.pane"), font: .yahui(.macPaneTitle))
                    .frame(maxWidth: 220)
            } else {
                // Titles outrank subtitles: the subtitle truncates first, the title keeps 40 pt.
                Text(title).font(.yahui(.macPaneTitle)).foregroundStyle(theme.color(.nativeText)).lineLimit(1)
                    .frame(minWidth: min(40, max(16, width - 90)), alignment: .leading)
                    .layoutPriority(2)
                    .onTapGesture(count: 2) { model.beginRename(.pane, machineId: machineId, id: paneId) }
                    .debugFrame("pane-title:\(paneId)")
                if let subtitle, width >= Self.subtitleMinWidth {
                    Text(subtitle).font(.yahui(.macPaneSubtitle)).foregroundStyle(theme.color(.nativeSecondary)).lineLimit(1)
                        .truncationMode(.middle)
                }
            }
            StatusMarkView(StatusMark.aggregate(terminal.map { [$0] } ?? []))
            PendingMark(busy: model.isBusy(.pane, paneId, machineId: machineId),
                        unconfirmed: model.isUnconfirmed(.pane, paneId, machineId: machineId))
            if pane?.writeGateCleaning == true, let t = model.commands.tracked.first(where: { $0.intent.target.id == paneId && $0.state == .unknown }) {
                Button(L10n.t("menu.checkAgain")) { Task { await model.commands.checkAgain(t.id) } }
                    .linkButtonStyle().controlSize(.small)
            }
            Spacer(minLength: 0)
            let fit = HeaderControl.fit(present: presentControls, width: width.isFinite ? width : 10_000)
            let shown = Set(fit.shown)
            HStack(spacing: Layout.macPaneControlSpacing) {
                // The chat/terminal mode toggle: the first control of an agent pane (Pane plates).
                let chat = model.paneMode(machineId, paneId) == .chat
                if shown.contains(.mode) {
                PaneControl(symbol: chat ? "terminal" : "bubble.left.and.text.bubble.right", command: .toggleChatTerminal, store: shortcuts,
                            availability: model.canToggleChat(machineId, paneId),
                            title: L10n.t(chat ? "menu.showTerminal" : "menu.showChat"), id: "mode:\(paneId)") {
                    model.togglePaneMode(machineId, paneId)
                }
                }
                // Copy Herdr Address: the icon turns into a check for `copyFeedback`.
                if shown.contains(.copy) {
                    CopyAddressControl(address: model.herdrAddress(machineId, paneId), id: "copy-address:\(paneId)")
                }
                if shown.contains(.splitRight) {
                PaneControl(symbol: "rectangle.split.2x1", command: .splitRight, store: shortcuts,
                            availability: model.canSplit(machineId, paneId), id: "split-right:\(paneId)") {
                    Task { await model.split(machineId, paneId, .right) }
                }
                }
                if shown.contains(.splitDown) {
                PaneControl(symbol: "rectangle.split.1x2", command: .splitDown, store: shortcuts,
                            availability: model.canSplit(machineId, paneId), id: "split-down:\(paneId)") {
                    Task { await model.split(machineId, paneId, .down) }
                }
                }
                if shown.contains(.maximize) {
                PaneControl(symbol: maximized ? "arrow.down.right.and.arrow.up.left" : "arrow.up.left.and.arrow.down.right",
                            command: .toggleMaximize, store: shortcuts, availability: model.canMaximize(machineId, paneId),
                            title: L10n.t(maximized ? "menu.restore" : "menu.maximize"), id: "maximize:\(paneId)") {
                    model.toggleMaximize(machineId, paneId)
                }
                }
                if fit.overflow {
                    // The controls that do not fit: the pane menu, from "…".
                    Menu {
                        PaneMenu(model: model, machineId: machineId, tab: tab, paneId: paneId, maximized: maximized)
                    } label: {
                        Image(systemName: "ellipsis")
                            .font(.yahui(.macPaneControlGlyph))
                            .foregroundStyle(theme.color(.nativeSecondary))
                            .frame(width: Layout.macPaneControl, height: Layout.macPaneControl)
                            .contentShape(Circle())
                    }
                    .menuStyle(.borderlessButton)
                    .menuIndicator(.hidden)
                    .fixedSize()
                    .help(L10n.t("menu.more"))
                    .accessibilityLabel(L10n.t("menu.more"))
                    .debugFrame("more:\(paneId)")
                }
                if shown.contains(.close) {
                PaneControl(symbol: "xmark", command: .closePane, store: shortcuts,
                            availability: model.canClosePane(machineId, paneId), id: "close:\(paneId)") {
                    Task { await model.requestClosePane(machineId, paneId, endTerminal: Platform.optionKeyHeld) }
                }
                }
            }
            .simultaneousGesture(TapGesture().onEnded { focusPlate() })
            // Unfocused plates are quieter: their controls appear on hover. They
            // stay clickable (a click lands where they are) and in the accessibility tree.
            .opacity(focused || hovered ? 1 : 0)
            .animation(reduceMotion ? nil : .timingCurve(DesignTokens.Easing.easeStandard, duration: DesignTokens.Motion.durFast),
                       value: focused || hovered)
            .layoutPriority(3)
        }
        .padding(.leading, Layout.macPlateHeaderLeading)
        .padding(.trailing, Layout.macPlateHeaderTrailing)
        .frame(height: Layout.macPlateHeaderHeight)
        // Never wider than the pane, whatever its width (the controls were fitted above).
        .frame(maxWidth: width.isFinite ? width : .infinity, alignment: .leading)
        .clipped()
        .contentShape(Rectangle())
        .gesture(DragGesture(minimumDistance: 8, coordinateSpace: .global)
            .onChanged { v in drag.changed(paneId, v.location) }
            .onEnded { v in drag.ended(paneId, v.location) },
                 including: renaming ? .subviews : .all)
        .contextMenu { PaneMenu(model: model, machineId: machineId, tab: tab, paneId: paneId, maximized: maximized) }
        .debugFrame("header:\(paneId)")
    }

    /// The header controls this pane can show (hidden ones take no room).
    private var presentControls: [HeaderControl] {
        var out: [HeaderControl] = []
        if !model.canToggleChat(machineId, paneId).isHidden { out.append(.mode) }
        if model.herdrAddress(machineId, paneId) != nil { out.append(.copy) }
        if !model.canSplit(machineId, paneId).isHidden { out += [.splitRight, .splitDown] }
        if !model.canMaximize(machineId, paneId).isHidden { out.append(.maximize) }
        if !model.canClosePane(machineId, paneId).isHidden { out.append(.close) }
        return out
    }

    private func focusPlate() {
        model.window.focusPane(paneId, in: tab.id)
        model.focusArea = .panes
    }
}

/// The pane menu: the plate header's context menu and the menu bar's Pane menu.
public struct PaneMenu: View {
    let model: AppModel
    let machineId: String
    let tab: TabInfo
    let paneId: String
    let maximized: Bool

    public init(model: AppModel, machineId: String, tab: TabInfo, paneId: String, maximized: Bool) {
        self.model = model; self.machineId = machineId; self.tab = tab; self.paneId = paneId; self.maximized = maximized
    }

    public var body: some View {
        let c = model.catalog.catalog(machineId)
        let title = c?.pane(paneId)?.title ?? ""
        let target = MenuTarget(machineId: machineId, workspaceId: tab.workspaceId, tabId: tab.id, paneId: paneId)
        CommandItem(.splitRight, model, on: target)
        CommandItem(.splitDown, model, on: target)
        // An idle shell pane: start an agent in it (the agent choice without Shell).
        ActionItem(L10n.t("menu.startAgent"), model.canStartAgent(machineId, paneId)) { model.openStartAgent(machineId, paneId) }
        Divider()
        // Rename…, Swap ▸, Move ▸, Maximize · Copy · Close.
        CommandItem(.renamePane, model, on: target, title: L10n.t("menu.rename"))
        if !title.isEmpty {
            ActionItem(L10n.t("menu.clearName"), model.canRenamePane(machineId, paneId)) {
                model.beginRename(.pane, machineId: machineId, id: paneId, draft: "")
                Task { await model.commitRename() }
            }
        }
        let swap = model.canSwapPane(machineId, paneId)
        if !swap.isHidden {
            Menu(L10n.t("menu.swapWith")) {
                ForEach(tab.paneIds.filter { $0 != paneId }, id: \.self) { other in
                    Button(model.paneName(other, machineId: machineId)) { Task { await model.swapPane(machineId, paneId, with: other) } }
                }
            }
            .disabled(!swap.isEnabled)
            .help(swap.reason ?? "")
        }
        let move = model.canMovePane(machineId, paneId)
        if !move.isHidden {
            Menu(L10n.t("menu.moveToTab")) {
                ForEach((c?.tabs(of: tab.workspaceId) ?? []).filter { $0.id != tab.id }) { t in
                    Button(model.tabName(t)) { Task { await model.movePane(machineId, paneId, to: .tab(t.id)) } }
                        .disabled(!model.canMovePane(machineId, paneId, toTab: t.id).isEnabled)
                }
                Divider()
                Button(L10n.t("menu.moveToNewTab")) { Task { await model.movePane(machineId, paneId, to: .newTab) } }
                Button(L10n.t("menu.moveToNewWorkspace")) { Task { await model.movePane(machineId, paneId, to: .newWorkspace) } }
            }
            .disabled(!move.isEnabled)
            .help(move.reason ?? "")
        }
        CommandItem(.toggleMaximize, model, on: target, title: L10n.t(maximized ? "menu.restore" : "menu.maximize"))
        Divider()
        // Show Terminal / Show Chat (Context menus: the pane menu).
        CommandItem(.toggleChatTerminal, model, on: target,
                    title: L10n.t(model.paneMode(machineId, paneId) == .chat ? "menu.showTerminal" : "menu.showChat"))
        CommandItem(.toggleComposer, model, on: target)
        // An agent pane without chat: the remedy's command, to copy (the user runs it).
        if let cmd = model.chatRemedyCommand(machineId, paneId), !model.canToggleChat(machineId, paneId).isHidden {
            ActionItem(L10n.t("menu.copyRemedyCommand", cmd), .enabled) {
                Platform.copy(cmd)
            }
        }
        if let address = model.herdrAddress(machineId, paneId) {
            ActionItem(L10n.t("menu.copyHerdrAddress"), .enabled) { Platform.copy(address) }
        }
        CommandItem(.copyWorkingDirectory, model, on: target)
        ActionItem(L10n.t("menu.hidePane"), model.canHidePane(machineId, paneId)) { Task { await model.hidePane(machineId, paneId) } }
        Divider()
        CommandItem(.closePane, model, on: target, role: .destructive)
        CommandItem(.closePaneEndTerminal, model, on: target, role: .destructive)
    }
}

/// Copy Herdr Address in the header: hidden where the pane has none; after
/// a click its icon is a check for `DesignTokens.Motion.copyFeedback`.
private struct CopyAddressControl: View {
    let address: String?
    let id: String
    @State private var copiedAt: Date?
    @State private var hovered = false
    @Environment(\.theme) private var theme

    var body: some View {
        if let address {
            let copied = copiedAt != nil
            Button {
                Platform.copy(address)
                DebugFrames.shared.event("copy herdr address")
                let at = Date()
                copiedAt = at
                DispatchQueue.main.asyncAfter(deadline: .now() + DesignTokens.Motion.copyFeedback) {
                    if copiedAt == at { copiedAt = nil; DebugFrames.shared.event("copy herdr address: icon back") }
                }
            } label: {
                // The chat page's copy icon, drawn the same.
                CopyGlyph(copied: copied)
                    .foregroundStyle(theme.color(copied ? .success : hovered ? .nativeText : .nativeSecondary))
                    .frame(width: DesignTokens.Layout.macPaneControl, height: DesignTokens.Layout.macPaneControl)
                    .padding(Platform.isMac ? 0 : 5)
                    .background { if hovered { Circle().fill(theme.color(.nativeHoverFill)) } }
                    .contentShape(Circle())
            }
            .buttonStyle(.plain)
            .onHover { hovered = $0 }
            .help(copied ? L10n.t("menu.herdrAddressCopied") : "\(L10n.t("menu.copyHerdrAddress")) · \(address)")
            .accessibilityLabel(copied ? L10n.t("menu.herdrAddressCopied") : L10n.t("menu.copyHerdrAddress"))
            .accessibilityValue(copied ? "copied" : "")
            .debugFrame(copied ? id + ":copied" : id)
        }
    }
}

/// One header control: hidden without the capability, disabled with the reason (shown at once on hover).
private struct PaneControl: View {
    let symbol: String
    let command: ShortcutCommand
    let store: ShortcutStore
    let availability: Availability
    var title: String?
    let id: String
    let action: () -> Void
    @State private var hovered = false
    @Environment(\.theme) private var theme

    var body: some View {
        if !availability.isHidden {
            let enabled = availability.isEnabled
            let label = title ?? command.title
            Button(action: action) {
                Image(systemName: symbol)
                    .font(.yahui(.macPaneControlGlyph))
                    .foregroundStyle(theme.color(!enabled ? .nativeTertiary : hovered ? .nativeText : .nativeSecondary))
                    .frame(width: DesignTokens.Layout.macPaneControl, height: DesignTokens.Layout.macPaneControl)
                    // iPad: a 36 pt touch target in the 40 pt header.
                    .padding(Platform.isMac ? 0 : 5)
                    .background { if hovered && enabled { Circle().fill(theme.color(.nativeHoverFill)) } }
                    .contentShape(Circle())
            }
            .buttonStyle(.plain)
            .disabled(!enabled)
            .onHover { hovered = $0 }
            // Why it is disabled shows at once (`hoverTip`); the name and shortcut are the system tooltip.
            .hoverTip(availability.reason)
            .help(availability.reason == nil ? [label, store.chord(command)?.display].compactMap { $0 }.joined(separator: " ") : "")
            .accessibilityLabel(label)
            .debugFrame(id)
        }
    }
}
