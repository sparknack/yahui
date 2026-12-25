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

/// The plate header: the provider mark, the title, status and pending marks,
/// then the controls.
///
/// With a pointer (the Mac, an iPad with a trackpad): Split Right, Split Down,
/// Maximize and Close Pane, shown on the focused plate and on hover; hidden
/// controls take no clicks. A double-click on the title renames; dragging the
/// header moves or swaps the pane, unless the press was on one of its controls
/// (`headerControl`: the press is that control's).
///
/// By touch: every plate, folded ones too, shows ••• (the pane menu, Close
/// Pane… with its confirmation included), quieter on a plate that is not
/// focused; the focused plate also shows the chat/terminal switch. ••• lies
/// over the header, outside the plate's tap, so it opens that pane's menu and
/// leaves the focus where it is. A tap elsewhere on the header focuses the
/// plate (`tapped`); a double tap maximizes or restores (a selection tick); a
/// long press lifts the whole plate and nothing else, and any move from there
/// carries it (`PlateHandle`, behind the header's content; the buttons never
/// lift it). Rename… asks for the name in an alert (`RenameAlert`).
///
/// Controls but the touch ••• focus their plate and act at once; entries the
/// runtime cannot do are hidden, transient reasons disable them with the
/// reason (by touch the menu item's subtitle, with a pointer its help tag).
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
    /// The pane is folded to this line: no controls, a chevron (a tap on the plate opens it).
    var folded = false
    var metrics: PlateMetrics = .pointer
    let drag: PaneDragHandler
    /// A tap on the header (but on the touch •••): the plate's own tap, which focuses it.
    let tapped: () -> Void
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.plateLift) private var lift

    static let subtitleMinWidth: Double = 240

    /// The title's ink. On the Mac the focused plate is told by its glass (more opaque, deeper
    /// shadow) and every title is full ink. On a touch screen the plates are opaque, so the
    /// unfocused ones draw their title in the secondary ink (with a pointer attached too).
    static func titleInk(focused: Bool, touchScreen: Bool) -> ColorToken {
        touchScreen && !focused ? .nativeSecondary : .nativeText
    }

    private typealias Layout = DesignTokens.Layout
    private var machineId: String { model.window.selectedWorkspace?.machineId ?? "" }

    private var title: String { model.paneName(paneId, machineId: machineId) }

    private var subtitle: String? {
        var parts: [String] = []
        // A muted pane keeps its state's words ("Needs you").
        if let s = StatusMark.pane(terminal), s.state != .idle { parts.append(s.text) }
        if let cwd = terminal?.cwd { parts.append(model.displayPath(cwd, machineId: machineId)) }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    private var renaming: Bool { model.dialogs.rename.map { $0.object == .pane && $0.id == paneId } ?? false }

    private var target: MenuTarget { MenuTarget(machineId: machineId, workspaceId: tab.workspaceId, tabId: tab.id, paneId: paneId) }

    var body: some View {
        let _ = PerfProbe.count("PlateHeader")
        // The Focus shortcuts that lead here from the focused pane while modifiers are held (`ShortcutHints`).
        let hints = model.shortcutHintsHeld.map { held in
            model.shortcutHints(held: held) { model.entry($0, on: model.currentMenuTarget).availability.isEnabled }.panes[paneId] ?? []
        } ?? []
        let subtitle = width >= Self.subtitleMinWidth ? self.subtitle : nil
        HStack(spacing: Layout.macPlateHeaderSpacing) {
            // An agent being started (a pending pane's too): its launcher's mark until the agent is known.
            AgentMark(kind: terminal?.agentKind ?? model.paneLaunch(machineId, paneId)?.agent,
                      size: Layout.macProviderMark, tint: .nativeSecondary)
                .allowsHitTesting(!metrics.touch)
            // By touch the name is asked in an alert (`RenameAlert`); with a pointer, in place.
            if renaming && !metrics.touch {
                InlineRenameField(model: model, placeholder: L10n.t("rename.placeholder.pane"), font: .yahui(.macPaneTitle))
                    .frame(maxWidth: 220)
            } else {
                // Titles outrank subtitles: the subtitle truncates first, the title keeps 40 pt.
                Text(title).font(.yahui(.macPaneTitle))
                    .foregroundStyle(theme.color(Self.titleInk(focused: focused, touchScreen: !Platform.isMac))).lineLimit(1)
                    .frame(minWidth: min(40, max(16, width - 90)), alignment: .leading)
                    .layoutPriority(2)
                    // A double-click on the title renames (pointer); by touch a double tap maximizes.
                    .modifier(DoubleTapRename(enabled: !metrics.touch) { model.beginRename(.pane, machineId: machineId, id: paneId) })
                    .allowsHitTesting(!metrics.touch)
                    // The focused plate, told by its title (by touch ••• is on every plate).
                    .accessibilityAddTraits(focused ? .isSelected : [])
                    .debugFrame("pane-title:\(paneId)")
                    .keyHints(after: subtitle == nil ? hints : [], id: "pane-hint:\(paneId)")
                    .layoutPriority(2)
                if let subtitle {
                    Text(subtitle).font(.yahui(.macPaneSubtitle)).foregroundStyle(theme.color(.nativeSecondary)).lineLimit(1)
                        .truncationMode(.middle)
                        .allowsHitTesting(!metrics.touch)
                        .keyHints(after: hints, id: "pane-hint:\(paneId)")
                }
            }
            // By touch only the buttons take touches: the rest of the header is the handle behind it.
            // A muted pane: the muted glyph in the mark's place.
            StatusMarkView(StatusMark.pane(terminal))
                .allowsHitTesting(!metrics.touch)
                .debugFrame("status-mark:\(paneId)")
            PendingMark(busy: model.isBusy(.pane, paneId, machineId: machineId),
                        unconfirmed: model.isUnconfirmed(.pane, paneId, machineId: machineId))
                .allowsHitTesting(!metrics.touch)
            if !folded, pane?.writeGateCleaning == true,
               let t = model.commands.tracked.first(where: { $0.intent.target.id == paneId && $0.state == .unknown }) {
                Button(L10n.t("menu.checkAgain")) { Task { await model.commands.checkAgain(t.id) } }
                    .linkButtonStyle().controlSize(.small)
                    .headerControl()
            }
            Spacer(minLength: 0)
            if folded {
                Image(systemName: "chevron.down")
                    .font(.yahui(metrics.glyph))
                    .foregroundStyle(theme.color(.nativeSecondary))
                    .frame(width: metrics.control, height: metrics.control)
                    .allowsHitTesting(!metrics.touch)
                    .accessibilityHidden(true)
            }
            if metrics.touch {
                touchControls
            } else if !folded {
                pointerControls
            }
        }
        .padding(.leading, Layout.macPlateHeaderLeading)
        .padding(.trailing, Layout.macPlateHeaderTrailing)
        .frame(height: metrics.header)
        // Never wider than the pane, whatever its width (the controls were fitted above).
        .frame(maxWidth: width.isFinite ? width : .infinity, alignment: .leading)
        .clipped()
        .modifier(PointerHeaderGestures(enabled: !metrics.touch, renaming: renaming, paneId: paneId, drag: drag) {
            PaneMenu(model: model, machineId: machineId, tab: tab, paneId: paneId, maximized: maximized)
        })
        #if os(iOS)
        .background { if metrics.touch { touchHandle } }
        #endif
        .simultaneousGesture(TapGesture().onEnded { tapped() })
        .accessibilityHint(folded ? L10n.t("plate.showPane") : "")
        // Over the header, after its tap: a tap on ••• does not focus the plate.
        .overlay(alignment: .trailing) { if metrics.touch { touchMore } }
        .debugFrame("header:\(paneId)")
    }

    #if os(iOS)
    /// By touch: the header's double tap, long press and drag (`PlateHandle`).
    private var touchHandle: some View {
        let (model, machineId, tab, paneId, maximized, target) = (model, machineId, tab, paneId, maximized, target)
        return PlateHandle(paneId: paneId, title: title, lift: lift,
                           menu: { model.paneMenu(machineId, tab: tab, paneId: paneId, maximized: maximized) },
                           run: { model.run($0, machineId: machineId, tab: tab, paneId: paneId) },
                           maximize: {
                               PlateMotion.tick()
                               model.window.focusPane(paneId, in: tab.id)
                               model.focusArea = .panes
                               model.perform(.toggleMaximize, on: target)
                           })
    }
    #endif

    /// By touch: the chat/terminal switch on the focused plate, then the room for ••• (`touchMore`, drawn
    /// over it), which every plate has. The title truncates first.
    @ViewBuilder private var touchControls: some View {
        HStack(spacing: Layout.macPaneControlSpacing) {
            if focused, !model.canToggleChat(machineId, paneId).isHidden { modeControl }
            Color.clear
                .frame(width: metrics.controlHit, height: metrics.controlHit)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
        }
        .layoutPriority(3)
    }

    /// By touch, on every plate: ••• opens this pane's menu, its entries acting on this pane. In the secondary
    /// ink on the focused plate, the tertiary on the others.
    private var touchMore: some View {
        Menu {
            PaneMenu(model: model, machineId: machineId, tab: tab, paneId: paneId, maximized: maximized)
        } label: {
            Image(systemName: "ellipsis")
                .font(.yahui(metrics.glyph))
                .foregroundStyle(theme.color(focused ? .nativeSecondary : .nativeTertiary))
                .frame(width: metrics.control, height: metrics.control)
                .frame(width: metrics.controlHit, height: metrics.controlHit)
                .contentShape(Rectangle())
        }
        .menuIndicator(.hidden)
        .fixedSize()
        .accessibilityLabel(L10n.t("menu.more"))
        .debugFrame("more:\(paneId)")
        .padding(.trailing, Layout.macPlateHeaderTrailing)
    }

    /// With a pointer: the Mac's controls, fitted to the width, shown on the focused plate and on hover.
    @ViewBuilder private var pointerControls: some View {
        let shortcuts = model.shortcuts
        let fit = HeaderControl.fit(present: presentControls, width: width.isFinite ? width : 10_000)
        let shown = Set(fit.shown)
        let visible = focused || hovered
        HStack(spacing: Layout.macPaneControlSpacing) {
            // The renderer switch and the side-by-side comparison: only while they are offered
            // (`offersChatRendererSwitch`) and this pane is in Chat mode.
            // On the iPad Settings › Appearance › Renderer draws every chat plate, as it draws the iPhone's pane.
            #if os(macOS)
            if model.offersChatRendererSwitch, model.paneMode(machineId, paneId) == .chat, shown.contains(.mode) || width >= 180 {
                chatCompareControl
                chatRendererControl
            }
            #endif
            // The chat/terminal mode toggle: the first control of an agent pane (Pane plates).
            if shown.contains(.mode) { modeControl }
            // Copy Herdr Address: the icon turns into a check for `copyFeedback`.
            if shown.contains(.copy) {
                CopyAddressControl(address: model.herdrAddress(machineId, paneId), id: "copy-address:\(paneId)")
            }
            if shown.contains(.splitRight) {
                PaneControl(symbol: "rectangle.split.2x1", command: .splitRight, store: shortcuts,
                            availability: model.canSplit(machineId, paneId), metrics: metrics, id: "split-right:\(paneId)") {
                    Task { await model.split(machineId, paneId, .right) }
                }
            }
            if shown.contains(.splitDown) {
                PaneControl(symbol: "rectangle.split.1x2", command: .splitDown, store: shortcuts,
                            availability: model.canSplit(machineId, paneId), metrics: metrics, id: "split-down:\(paneId)") {
                    Task { await model.split(machineId, paneId, .down) }
                }
            }
            if shown.contains(.maximize) {
                PaneControl(symbol: maximized ? "arrow.down.right.and.arrow.up.left" : "arrow.up.left.and.arrow.down.right",
                            command: .toggleMaximize, store: shortcuts, availability: model.canMaximize(machineId, paneId),
                            title: L10n.t(maximized ? "menu.restore" : "menu.maximize"), metrics: metrics, id: "maximize:\(paneId)") {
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
                            availability: model.canClosePane(machineId, paneId), metrics: metrics, id: "close:\(paneId)") {
                    Task { await model.requestClosePane(machineId, paneId) }
                }
            }
        }
        .simultaneousGesture(TapGesture().onEnded { focusPlate() })
        // Unfocused plates are quieter: their controls appear on hover, and can be
        // clicked only while shown. They stay in the accessibility tree.
        .opacity(visible ? 1 : 0)
        .allowsHitTesting(visible)
        .headerControl(visible)
        .animation(reduceMotion ? nil : .timingCurve(DesignTokens.Easing.easeStandard, duration: DesignTokens.Motion.durFast),
                   value: visible)
        .layoutPriority(3)
    }

    /// The chat/terminal switch: the first control of an agent pane (Pane plates).
    private var modeControl: some View {
        let chat = model.paneMode(machineId, paneId) == .chat
        return PaneControl(symbol: chat ? "terminal" : "bubble.left.and.text.bubble.right", command: .toggleChatTerminal,
                           store: model.shortcuts, availability: model.canToggleChat(machineId, paneId),
                           title: L10n.t(chat ? "menu.showTerminal" : "menu.showChat"),
                           hint: model.chatToggleCheckHint(machineId, paneId), metrics: metrics, id: "mode:\(paneId)") {
            model.togglePaneMode(machineId, paneId)
        }
    }

    #if os(macOS)
    /// Experimental per-pane toggle between existing Web Chat and ZeroKit Metal Chat.
    private var chatRendererControl: some View {
        ChatRendererControl(
            renderer: model.chatRenderer(machineId, paneId),
            metrics: metrics,
            id: "chat-renderer:\(paneId)"
        ) {
            model.toggleChatRenderer(machineId, paneId)
        }
    }

    /// Per-pane side-by-side Web Chat + ZeroKit Metal Chat comparison toggle.
    private var chatCompareControl: some View {
        ChatCompareControl(
            renderer: model.chatRenderer(machineId, paneId),
            metrics: metrics,
            id: "chat-compare:\(paneId)"
        ) {
            model.toggleChatSplitRenderer(machineId, paneId)
        }
    }
    #endif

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

/// A double-click renames (pointer only).
private struct DoubleTapRename: ViewModifier {
    let enabled: Bool
    let rename: () -> Void
    func body(content: Content) -> some View {
        if enabled { content.onTapGesture(count: 2, perform: rename) } else { content }
    }
}

/// With a pointer, the header's own gestures: dragging moves or swaps the
/// pane (it begins the grid's `PaneDragHandler` drag), the context menu is
/// the pane menu. By touch they are `PlateHandle`'s. The drag sees the whole
/// header, its buttons too: it is told where the controls are (`headerControl`)
/// and begins nothing from a press on one.
private struct PointerHeaderGestures<MenuContent: View>: ViewModifier {
    let enabled: Bool
    let renaming: Bool
    let paneId: String
    let drag: PaneDragHandler
    @ViewBuilder let menu: () -> MenuContent

    func body(content: Content) -> some View {
        if enabled {
            let (drag, paneId) = (drag, paneId)
            content
                .contentShape(Rectangle())
                .gesture(DragGesture(minimumDistance: 8, coordinateSpace: .global)
                    .onChanged { v in drag.changed(paneId, v.location, from: v.startLocation) }
                    .onEnded { v in drag.ended(paneId, v.location, from: v.startLocation) },
                         including: renaming ? .subviews : .all)
                .onPreferenceChange(HeaderControls.self) { frames in drag.controls(paneId, at: frames) }
                .contextMenu { menu() }
        } else {
            content
        }
    }
}

/// Where a pointer header's controls are, in the global space (the drag gesture's).
private struct HeaderControls: SwiftUI.PreferenceKey {
    static let defaultValue: [CGRect] = []
    static func reduce(value: inout [CGRect], nextValue: () -> [CGRect]) { value += nextValue() }
}

extension View {
    /// A control of the plate header (a button, a group of them): a press on it is its own, never the start
    /// of a pane drag. `active`: it takes clicks now (an unfocused plate's hidden controls do not).
    fileprivate func headerControl(_ active: Bool = true) -> some View {
        background {
            GeometryReader { g in
                Color.clear.preference(key: HeaderControls.self, value: active ? [g.frame(in: .global)] : [])
            }
        }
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

/// Per-pane Chat GUI renderer switch (Web vs ZeroKit Metal).
private struct ChatRendererControl: View {
    let renderer: ChatRenderer
    var metrics: PlateMetrics = .pointer
    let id: String
    let action: () -> Void
    @State private var hovered = false
    @Environment(\.theme) private var theme

    var body: some View {
        let isZeroKitActive = renderer == .zerokit
        let tip = switch renderer {
        case .zerokit: "ZeroKit Metal · Switch to Web Chat"
        case .web: "Web Chat · Switch to ZeroKit Metal"
        case .split: "Comparing Web & ZeroKit · Switch to ZeroKit Only"
        }
        Button(action: action) {
            Image(systemName: "arrow.left.arrow.right")
                .font(.yahui(metrics.glyph))
                .foregroundStyle(theme.color(isZeroKitActive ? .link : hovered ? .nativeText : .nativeSecondary))
                .frame(width: metrics.control, height: metrics.control)
                .background {
                    if isZeroKitActive {
                        Circle().fill(theme.color(.link).opacity(hovered ? 0.22 : 0.14))
                    } else if hovered {
                        Circle().fill(theme.color(.nativeHoverFill))
                    }
                }
                .frame(width: metrics.controlHit, height: metrics.controlHit)
                .contentShape(metrics.touch ? AnyShape(Rectangle()) : AnyShape(Circle()))
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
        .hoverTip(tip)
        .accessibilityLabel(tip)
        .accessibilityValue(renderer.rawValue)
        .debugFrame(id)
    }
}

/// Per-pane side-by-side comparison toggle (Web Chat left | ZeroKit Metal Chat right).
private struct ChatCompareControl: View {
    let renderer: ChatRenderer
    var metrics: PlateMetrics = .pointer
    let id: String
    let action: () -> Void
    @State private var hovered = false
    @Environment(\.theme) private var theme

    var body: some View {
        let isSplit = renderer == .split
        let tip = isSplit ? "Exit Side-by-Side Compare (Web | ZeroKit)" : "Compare Web & ZeroKit Side by Side"
        Button(action: action) {
            // Not the split's rectangle (Split Right): two squares side by side, compared.
            Image(systemName: "square.and.line.vertical.and.square")
                .font(.yahui(metrics.glyph))
                .foregroundStyle(theme.color(isSplit ? .link : hovered ? .nativeText : .nativeSecondary))
                .frame(width: metrics.control, height: metrics.control)
                .background {
                    if isSplit {
                        Circle().fill(theme.color(.link).opacity(hovered ? 0.22 : 0.14))
                    } else if hovered {
                        Circle().fill(theme.color(.nativeHoverFill))
                    }
                }
                .frame(width: metrics.controlHit, height: metrics.controlHit)
                .contentShape(metrics.touch ? AnyShape(Rectangle()) : AnyShape(Circle()))
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
        .hoverTip(tip)
        .accessibilityLabel(tip)
        .accessibilityValue(isSplit ? "split" : "single")
        .debugFrame(id)
    }
}

/// One header control: hidden without the capability, disabled with the reason (shown at once on hover).
private struct PaneControl: View {
    let symbol: String
    let command: ShortcutCommand
    let store: ShortcutStore
    let availability: Availability
    var title: String?
    /// What a click does when it is not what the title says (shown at once on hover, like the reason).
    var hint: String?
    var metrics: PlateMetrics = .pointer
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
                    .font(.yahui(metrics.glyph))
                    .foregroundStyle(theme.color(!enabled ? .nativeTertiary : hovered ? .nativeText : .nativeSecondary))
                    .frame(width: metrics.control, height: metrics.control)
                    .background { if hovered && enabled { Circle().fill(theme.color(.nativeHoverFill)) } }
                    // Touch: a 44 pt hit area around the 30 pt control.
                    .frame(width: metrics.controlHit, height: metrics.controlHit)
                    .contentShape(metrics.touch ? AnyShape(Rectangle()) : AnyShape(Circle()))
            }
            .buttonStyle(.plain)
            .disabled(!enabled)
            .onHover { hovered = $0 }
            // Why it is disabled, or the hint, shows at once (`hoverTip`); else the name and shortcut are the system tooltip.
            .hoverTip(availability.reason ?? hint)
            .help(availability.reason == nil && hint == nil ? [label, store.chord(command)?.display].compactMap { $0 }.joined(separator: " ") : "")
            .accessibilityLabel(label)
            .debugFrame(id)
        }
    }
}
