import AppState
import DesignSystem
import PaneLayout
import SwiftUI

/// One button of the sidebar's filter row (docs/01-overview/01.08 › Mac sidebar): a segment of the strip,
/// or (with Workspace Groups offered) a group's button or `+` in the line under it.
struct SidebarFilterButton: Equatable, Identifiable {
    enum Kind: Equatable {
        case filter(SidebarFilter)
        /// New Workspace Group.
        case add
    }

    var kind: Kind
    var title: String
    /// Needs You: how many agents wait (nil when none).
    var count: Int?
    /// A group whose store cannot be reached (its last snapshot).
    var offline = false

    var id: String {
        switch kind {
        case .filter(let f): f.key
        case .add: "add"
        }
    }

    func isSelected(_ current: SidebarFilter) -> Bool { kind == .filter(current) }
}

/// The filter row's buttons and the strip's geometry (pure; tested).
enum SidebarFilterRow {
    /// The strip's segments: All, Recent, Needs You (with its count).
    static func segments(needsYou: Int) -> [SidebarFilterButton] {
        SidebarFilter.row.map { f in
            switch f {
            case .recent: SidebarFilterButton(kind: .filter(f), title: L10n.t("sidebar.filter.recent"))
            case .needsYou: SidebarFilterButton(kind: .filter(f), title: L10n.t("sidebar.filter.needsYou"),
                                                count: needsYou > 0 ? needsYou : nil)
            default: SidebarFilterButton(kind: .filter(f), title: L10n.t("sidebar.filter.all"))
            }
        }
    }

    /// The line under the strip while Workspace Groups are offered (`offered`): `+`, then one per group in the
    /// projection's order. Not offered: nothing.
    static func groupButtons(groups: [SidebarGroupRow], offered: Bool) -> [SidebarFilterButton] {
        guard offered else { return [] }
        return [SidebarFilterButton(kind: .add, title: L10n.t("sidebar.filter.newGroup"))]
            + groups.map { SidebarFilterButton(kind: .filter(.group($0.id)), title: $0.name, offline: $0.offline) }
    }

    /// The capsule's frame in a strip `width` wide and `height` high: the chosen one of `count` equal segments
    /// (`index`), inset by `inset` on every side. Nil when no segment is chosen (a group's list is shown) or the
    /// strip is not laid out yet (no room for a capsule).
    static func capsule(index: Int?, count: Int, width: CGFloat, height: CGFloat, inset: CGFloat) -> CGRect? {
        guard let index, (0..<count).contains(index) else { return nil }
        let w = width / CGFloat(count)
        guard w > 2 * inset, height > 2 * inset else { return nil }
        return CGRect(x: w * CGFloat(index), y: 0, width: w, height: height).insetBy(dx: inset, dy: inset)
    }

    /// The buttons' lines, as indices in order: a button goes on the current line while it fits
    /// in `maxWidth`, else it starts the next one. A button wider than the whole width has a line
    /// of its own (and is drawn truncated); none is dropped.
    static func lines(widths: [CGFloat], maxWidth: CGFloat, spacing: CGFloat) -> [[Int]] {
        var out: [[Int]] = []
        var x: CGFloat = 0
        for (i, w) in widths.enumerated() {
            if !out.isEmpty, x + spacing + w <= maxWidth {
                out[out.count - 1].append(i)
                x += spacing + w
            } else {
                out.append([i])
                x = w
            }
        }
        return out
    }

    /// The list's identity for the selection capsule: a new filter or search is a new list, where
    /// the capsule is placed without travel.
    static func listKey(filter: SidebarFilter, search: String) -> String { filter.key + "\n" + search }

    /// A filter chosen: only the list changes (the window's selection and content stay).
    @MainActor static func choose(_ filter: SidebarFilter, model: AppModel) {
        model.window.setSidebarFilter(filter)
    }

    static let spacing: CGFloat = 6
    static let lineSpacing: CGFloat = 6
    static let buttonHeight: CGFloat = 24
    static let buttonPadding: CGFloat = 10
    /// Between the strip's edge and the capsule on it.
    static let capsuleInset: CGFloat = 2
}

/// Lays its subviews in lines, wrapping when the width runs out (`SidebarFilterRow.lines`).
struct SidebarFlowLayout: Layout {
    var spacing: CGFloat
    var lineSpacing: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let maxWidth = proposal.width ?? .infinity
        let (sizes, lines) = arrange(subviews, maxWidth: maxWidth)
        let heights = lines.map { $0.map { sizes[$0].height }.max() ?? 0 }
        let widths = lines.map { l in l.map { sizes[$0].width }.reduce(0, +) + spacing * CGFloat(max(l.count - 1, 0)) }
        let height = heights.reduce(0, +) + lineSpacing * CGFloat(max(lines.count - 1, 0))
        return CGSize(width: proposal.width ?? (widths.max() ?? 0), height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let (sizes, lines) = arrange(subviews, maxWidth: bounds.width)
        var y = bounds.minY
        for line in lines {
            let h = line.map { sizes[$0].height }.max() ?? 0
            var x = bounds.minX
            for i in line {
                subviews[i].place(at: CGPoint(x: x, y: y + (h - sizes[i].height) / 2), anchor: .topLeading,
                                  proposal: ProposedViewSize(sizes[i]))
                x += sizes[i].width + spacing
            }
            y += h + lineSpacing
        }
    }

    /// Each subview at its ideal size, at most the whole width.
    private func arrange(_ subviews: Subviews, maxWidth: CGFloat) -> ([CGSize], [[Int]]) {
        let sizes = subviews.map { s -> CGSize in
            let ideal = s.sizeThatFits(.unspecified)
            guard maxWidth.isFinite, ideal.width > maxWidth else { return ideal }
            return CGSize(width: maxWidth, height: s.sizeThatFits(ProposedViewSize(width: maxWidth, height: nil)).height)
        }
        return (sizes, SidebarFilterRow.lines(widths: sizes.map(\.width), maxWidth: maxWidth, spacing: spacing))
    }
}

/// The sidebar's header: the search field (not in the peek, whose list never takes the keyboard)
/// and the filter row.
///
/// Full screen (the Mac): the panel has no titlebar strip above its content, so Toggle Sidebar ends
/// the header's first row, after the search field (in the peek, after nothing), where it lies over
/// nothing; while the menu bar is revealed and the traffic lights lie over that row, the field
/// starts after them (`TopRow.leadingRoom`), shorter by as much: nothing below the row moves, and
/// with the menu bar kept shown the field stays usable.
struct SidebarHeader: View {
    let shell: Shell
    let floating: Bool
    /// The first row's frame in the window, in full screen (for the traffic lights' room).
    @State private var row = CGRect.zero

    var body: some View {
        let _ = PerfProbe.count("SidebarHeader")
        let topRow = Platform.isMac && shell.windowFullScreen
        VStack(alignment: .leading, spacing: 8) {
            if !floating || topRow {
                HStack(spacing: DesignTokens.Layout.macTabbarSpacing) {
                    if !floating {
                        SidebarSearchField(shell: shell)
                            .padding(.leading, topRow ? TopRow.leadingRoom(row: row, lights: shell.fullScreenLights) : 0)
                    } else {
                        Spacer(minLength: 0)
                    }
                    if topRow {
                        SidebarToggle(placement: .sidebar,
                                      visibility: Binding(get: { shell.model.window.sidebarVisible ? .all : .detailOnly },
                                                          set: { shell.model.window.sidebarVisible = $0 != .detailOnly }),
                                      chord: shell.model.shortcuts.chord(.toggleSidebar)?.display)
                    }
                }
                .onGeometryChange(for: CGRect.self) { topRow && !floating ? $0.frame(in: .global) : .zero } action: { row = $0 }
            }
            SidebarFilterBar(model: shell.model)
        }
        .padding(.horizontal, SidebarMetrics.listInset)
        // Full screen: the row on the line the toggle had in the strip (centred in the tab row's height),
        // in the peek below its glass's top inset (its content starts at the window's top).
        .padding(.top, topRow ? (DesignTokens.Layout.macTabCapsuleHeight - DesignTokens.Layout.macSidebarToggle) / 2
                 + (floating ? DesignTokens.Layout.macSidebarInset : 0) : 4)
        .padding(.bottom, 6)
        .debugFrame(floating ? "peek-sidebar-header" : "sidebar-header")
    }
}

/// The search field: with text in it the list holds the hits of a search over everything, whatever filter is
/// selected (`AppModel.sidebarItems`); ↓ moves into the list, Return opens its first line, Escape clears it.
struct SidebarSearchField: View {
    let shell: Shell
    @FocusState private var focused: Bool
    @Environment(\.theme) private var theme

    var body: some View {
        let text = Binding(get: { shell.sidebarSearch }, set: { shell.sidebarSearch = $0 })
        HStack(spacing: 6) {
            Image(systemName: "magnifyingglass")
                .font(.system(size: 11, weight: .medium))
                .foregroundStyle(theme.color(.nativeTertiary))
                .accessibilityHidden(true)
            TextField(L10n.t("sidebar.search"), text: text)
                .textFieldStyle(.plain)
                .font(.yahui(.macBody))
                .focused($focused)
                .onEscape { shell.sidebarSearch = "" }
                .onKeyPress(.downArrow) { shell.sidebarListRequest = .first; return .handled }
                .onSubmit { shell.sidebarListRequest = .openFirst }
                .onChange(of: focused) { _, f in
                    // The keyboard is in the sidebar while the field has it (not the panes').
                    if f { shell.model.focusArea = .sidebar }
                }
                .debugFrame("sidebar-search-field")
            if !shell.sidebarSearch.isEmpty {
                Button { shell.sidebarSearch = "" } label: {
                    Image(systemName: "xmark.circle.fill")
                        .foregroundStyle(theme.color(.nativeTertiary))
                        .frame(width: Platform.touch(16, pad: 32), height: Platform.touch(16, pad: 32))
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(L10n.t("sidebar.clearSearch"))
                .help(L10n.t("sidebar.clearSearch"))
                .debugFrame("sidebar-search-clear")
            }
        }
        .padding(.horizontal, 10)
        .frame(height: Platform.touch(SidebarMetrics.rowHeight, pad: 36))
        .yahuiSurface(.tabCapsule, in: Capsule())
        .debugFrame("sidebar-search")
    }
}

/// The filter row: one strip as wide as the header, its three filters equal segments, a capsule under the chosen
/// one that slides to the next chosen. While Workspace Groups are offered, their buttons and `+` wrap in lines
/// under it.
struct SidebarFilterBar: View {
    let model: AppModel

    var body: some View {
        let _ = PerfProbe.count("SidebarFilterBar")
        let tree = model.sidebar.shape
        let current = model.sidebarFilter
        let groupButtons = SidebarFilterRow.groupButtons(groups: tree.groups, offered: model.sidebar.groupsOffered)
        VStack(alignment: .leading, spacing: SidebarFilterRow.lineSpacing) {
            SidebarFilterStrip(buttons: SidebarFilterRow.segments(needsYou: NeedsYou.count(model: model)), current: current) {
                SidebarFilterRow.choose($0, model: model)
            }
            if !groupButtons.isEmpty {
                GlassEffectContainer(spacing: DesignTokens.Layout.macPlateGlassSpacing) {
                    SidebarFlowLayout(spacing: SidebarFilterRow.spacing, lineSpacing: SidebarFilterRow.lineSpacing) {
                        ForEach(groupButtons) { b in
                            switch b.kind {
                            case .add:
                                SidebarNewGroupButton(model: model, button: b, groupHome: tree.groupHome)
                            case .filter(.group(let id)):
                                if let group = tree.group(id) {
                                    SidebarGroupChip(model: model, button: b, group: group, selected: b.isSelected(current))
                                }
                            case .filter:
                                EmptyView()
                            }
                        }
                    }
                }
            }
        }
        .debugFrame("sidebar-filters")
    }
}

/// The strip: the search field's capsule look, three equal segments, the chosen one's label raised over the
/// sidebar's selection capsule (`.sidebarSelection`), which travels to a newly chosen segment (with Reduce Motion
/// it is placed). Each segment is a button: a click, or Space with the keyboard in it, chooses it; its help tag
/// is its label.
struct SidebarFilterStrip: View {
    let buttons: [SidebarFilterButton]
    let current: SidebarFilter
    let choose: (SidebarFilter) -> Void
    @State private var width: CGFloat = 0
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let height = Platform.touch(SidebarFilterRow.buttonHeight, pad: 36)
        let index = buttons.firstIndex { $0.isSelected(current) }
        let capsule = SidebarFilterRow.capsule(index: index, count: buttons.count, width: width, height: height,
                                               inset: SidebarFilterRow.capsuleInset)
        HStack(spacing: 0) {
            ForEach(buttons) { b in
                SidebarFilterSegment(button: b, selected: b.isSelected(current)) {
                    if case .filter(let f) = b.kind { choose(f) }
                }
            }
        }
        .frame(maxWidth: .infinity)
        .frame(height: height)
        .background(alignment: .topLeading) {
            if let capsule {
                Color.clear
                    .frame(width: capsule.width, height: capsule.height)
                    .yahuiSurface(.sidebarSelection, in: Capsule())
                    .yahuiShadow(.sidebarSelection)
                    .offset(x: capsule.minX, y: capsule.minY)
                    .animation(reduceMotion ? nil : SidebarSelectionMotion.travelAnimation, value: index)
                    .debugFrame("sidebar-filter-capsule")
            }
        }
        .yahuiSurface(.tabCapsule, in: Capsule())
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        .debugFrame("sidebar-filter-strip")
    }
}

/// One segment of the strip: its name (Needs You its count after it in the attention colour), semibold while chosen.
struct SidebarFilterSegment: View {
    let button: SidebarFilterButton
    let selected: Bool
    let action: () -> Void
    @Environment(\.theme) private var theme

    private var label: String {
        if let n = button.count { return L10n.t("sidebar.filter.needsYouCount", n) }
        return button.title
    }

    var body: some View {
        Button(action: action) {
            HStack(spacing: 4) {
                Text(button.title).lineLimit(1).truncationMode(.tail)
                if let n = button.count {
                    Text("\(n)").monospacedDigit().foregroundStyle(theme.color(.attention))
                }
            }
            .font(.yahui(.macCaption))
            .fontWeight(selected ? .semibold : .regular)
            .foregroundStyle(theme.color(selected ? .nativeText : .nativeSecondary))
            .padding(.horizontal, 4)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .help(label)
        .accessibilityLabel(label)
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
        .debugFrame("filter:\(button.id)")
    }
}

/// `+`: a new Workspace Group, kept on the group home, named in a popover (Mac and iPad); selected
/// when its snapshot arrives. Disabled while no reachable machine keeps groups or this device can
/// only view the group home; the help tag says why.
struct SidebarNewGroupButton: View {
    let model: AppModel
    let button: SidebarFilterButton
    let groupHome: String?
    @State private var naming = false
    @State private var name = ""
    @State private var submitting = false

    var body: some View {
        let availability = GroupEditing.newGroup(groupHome: groupHome) { model.connection.machine($0) }
        SidebarFilterChip(button: button, selected: false, help: availability.reason) {
            name = ""
            naming = true
        }
        .disabled(!availability.isEnabled)
        .popover(isPresented: $naming, arrowEdge: .bottom) {
            GroupNameForm(name: $name, primary: L10n.t("sheet.group.create"), submitting: submitting) { n in
                submitting = true
                Task {
                    let ok = await model.createGroup(named: n)
                    submitting = false
                    if ok { naming = false }
                }
            }
            .presentationCompactAdaptation(.popover)
            .yahuiThemeRoot()
        }
    }
}

/// A group's button: the filter, and its menu (right-click on the Mac, long-press or right-click on
/// the iPad): Rename…, Remove Closed Workspaces (N) while N > 0, Delete Group…. Disabled while the
/// group is not editable; the help tag says why.
struct SidebarGroupChip: View {
    let model: AppModel
    let button: SidebarFilterButton
    let group: SidebarGroupRow
    let selected: Bool

    var body: some View {
        SidebarFilterChip(button: button, selected: selected, help: GroupEditing.availability(group).reason) {
            SidebarFilterRow.choose(.group(group.id), model: model)
        }
        .contextMenu { GroupButtonMenu(model: model, group: group) }
    }
}

struct GroupButtonMenu: View {
    let model: AppModel
    let group: SidebarGroupRow

    var body: some View {
        let edit = GroupEditing.availability(group)
        ActionItem(L10n.t("menu.group.rename"), edit) { model.beginRenameGroup(group) }
        if let closed = GroupEditing.closedToRemove(group) {
            ActionItem(L10n.t("menu.group.removeClosed", closed.count), edit) {
                Task { await model.sidebar.removeFromGroup(group, closed) }
            }
        }
        Divider()
        ActionItem(L10n.t("menu.group.delete"), edit, role: .destructive) { model.beginDeleteGroup(group) }
    }
}

/// A group's name and the primary beside it (`+`'s popover). Return confirms; the line under the
/// field shows only for a name the protocol refuses.
struct GroupNameForm: View {
    @Binding var name: String
    let primary: String
    let submitting: Bool
    let submit: (String) -> Void
    @FocusState private var focused: Bool
    @Environment(\.theme) private var theme

    var body: some View {
        let check = GroupName.check(name)
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                TextField(L10n.t("sheet.group.name"), text: $name)
                    .textFieldStyle(.roundedBorder)
                    .frame(width: Platform.touch(200, pad: 240))
                    .focused($focused)
                    .disabled(submitting)
                    .debugFrame("group-name-field")
                PrimaryButton(title: primary, submitting: submitting, enabled: check.isOK) {
                    if case .ok(let n) = check { submit(n) }
                }
                .debugFrame("group-name-primary")
            }
            if check == .invalid {
                Text(L10n.t("sheet.group.invalidName"))
                    .font(.yahui(.macCaption))
                    .foregroundStyle(theme.color(.danger))
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(12)
        .onAppear { focused = true }
        .debugFrame("group-name-form")
    }
}

extension GroupName.Check {
    var isOK: Bool { if case .ok = self { return true }; return false }
}

/// One capsule of the filter row.
struct SidebarFilterChip: View {
    let button: SidebarFilterButton
    let selected: Bool
    /// The help tag when it is not the button's own label (why it is disabled).
    var help: String? = nil
    let action: () -> Void
    @Environment(\.theme) private var theme
    @Environment(\.isEnabled) private var isEnabled

    private var label: String {
        if let n = button.count { return L10n.t("sidebar.filter.needsYouCount", n) }
        if button.offline { return L10n.t("sidebar.group.offline", button.title) }
        return button.title
    }

    var body: some View {
        Button(action: action) {
            HStack(spacing: 5) {
                if button.kind == .add {
                    Image(systemName: "plus").font(.system(size: 11, weight: .semibold))
                } else {
                    Text(button.title).lineLimit(1).truncationMode(.tail)
                    if let n = button.count {
                        Text("\(n)").monospacedDigit().foregroundStyle(theme.color(.attention))
                    }
                    if button.offline {
                        Circle().fill(theme.color(.nativeTertiary))
                            .frame(width: DesignTokens.Layout.macStatusDot, height: DesignTokens.Layout.macStatusDot)
                    }
                }
            }
            .font(.yahui(.macCaption))
            .fontWeight(selected ? .semibold : .regular)
            .foregroundStyle(theme.color(!isEnabled ? .nativeTertiary : selected ? .nativeText : .nativeSecondary))
            .padding(.horizontal, button.kind == .add ? 0 : SidebarFilterRow.buttonPadding)
            .frame(minWidth: Platform.touch(SidebarFilterRow.buttonHeight, pad: 36),
                   minHeight: Platform.touch(SidebarFilterRow.buttonHeight, pad: 36))
            .background {
                if selected {
                    Color.clear.yahuiSurface(.tabSelected, in: Capsule()).yahuiShadow(.tabSelected)
                }
            }
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .yahuiSurface(.roundButton, in: Capsule())
        .help(help ?? label)
        .accessibilityLabel(label)
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
        .debugFrame("filter:\(button.id)")
    }
}
