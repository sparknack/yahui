#if os(macOS)
import AppKit
#endif
import AppState
import DesignSystem
import ProviderMarks
import SwiftUI

#if os(macOS)
extension Shell {
    /// Search (⇧⌘F): opens the palette, or closes it with the keyboard back where it was.
    func toggleSearch() {
        if searchOpen { closeSearch(restore: true) } else { openSearch() }
    }

    func openSearch() {
        searchReturn = Self.keyboardOwner(window?.firstResponder)
        searchReturnArea = model.focusArea
        searchOpen = true
    }

    /// The view that has the keyboard: a text field while the window's field editor edits it. The palette's field
    /// takes that one field editor, so the editor itself is no place to give the keyboard back to.
    static func keyboardOwner(_ responder: NSResponder?) -> NSResponder? {
        if let editor = responder as? NSTextView, editor.isFieldEditor, let field = editor.delegate as? NSTextField { return field }
        return responder
    }

    /// `restore`: the keyboard goes back to the view and area that had it before the palette opened.
    func closeSearch(restore: Bool) {
        guard searchOpen else { return }
        searchOpen = false
        guard restore else { return }
        if let area = searchReturnArea { model.focusArea = area }
        let back = searchReturn
        searchReturn = nil
        DispatchQueue.main.async { [weak self] in
            guard let self, let w = self.window else { return }
            if let back, (back as? NSView)?.window === w { w.makeFirstResponder(back) } else { self.keyboardToFocusedPane() }
        }
    }

    /// A hit opened (`AppModel.open`): the palette closes; the keyboard goes to the pane shown, or to the sidebar's
    /// list for a row shown there.
    func openSearchHit(_ hit: SearchHit) {
        closeSearch(restore: false)
        searchReturn = nil
        let panes = model.open(hit)
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            if panes { self.keyboardToFocusedPane() } else { self.sidebarListRequest = .focus }
        }
    }
}

/// The palette over the window's content: a click outside it closes it.
struct SearchPaletteOverlay: View {
    let shell: Shell
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        ZStack(alignment: .top) {
            if shell.searchOpen {
                Color.clear
                    .contentShape(Rectangle())
                    .onTapGesture { shell.closeSearch(restore: true) }
                    .debugFrame("search-outside")
                SearchPalettePanel(shell: shell)
                    .padding(.top, 64)
                    .transition(reduceMotion ? .identity : .opacity.combined(with: .scale(scale: 0.97, anchor: .top)))
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .animation(reduceMotion ? nil : .timingCurve(DesignTokens.Easing.easeStandard, duration: DesignTokens.Motion.durFast),
                   value: shell.searchOpen)
    }
}

private struct SearchPalettePanel: View {
    let shell: Shell
    @State private var query = ""
    @State private var highlighted: String?
    /// Where the pointer last was (screen): a line under a pointer that did not move (the list scrolled) takes no
    /// highlight.
    @State private var pointer: CGPoint?
    /// Bumped to give the keyboard back to the field.
    @State private var focus = 0
    @Namespace private var highlight
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private static let width: CGFloat = 640
    private static let rowHeight: CGFloat = 30
    private static let visibleRows = 12

    var body: some View {
        // An empty field shows the chosen list (`SearchList`), text the hits.
        let list = shell.searchList
        let places = query.isEmpty ? shell.model.places(list) : SearchPlaces()
        let lines = query.isEmpty ? places.lines : shell.model.search(query).map { SearchPlaceLine(hit: $0) }
        let ids = lines.map(\.id)
        let start = query.isEmpty ? SearchHighlight.start(list, places) : nil
        let current = SearchHighlight.resolved(ids, highlighted, start: start)
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.plate)
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: 15, weight: .medium))
                    .foregroundStyle(theme.color(.nativeTertiary))
                    .accessibilityHidden(true)
                SearchPaletteField(text: $query, focus: focus,
                                   move: { highlighted = SearchHighlight.move(ids, from: current, $0, page: Self.visibleRows - 1) },
                                   tab: { if let l = SearchHighlight.tab(list, text: query) { choose(l) } },
                                   submit: { if let l = lines.first(where: { $0.id == current }) { shell.openSearchHit(l.hit) } },
                                   cancel: { shell.closeSearch(restore: true) })
                    .debugFrame("search-field")
            }
            .padding(.horizontal, 16)
            .frame(height: 46)
            Rectangle().fill(theme.color(.nativeSeparator)).frame(height: DesignTokens.Layout.macSeparator)
            if query.isEmpty { header(list) }
            if lines.isEmpty {
                Text(L10n.t(!query.isEmpty ? "empty.sidebar.noResults" : list == .recent ? "search.empty.recent" : "empty.sidebar.noWorkspaces"))
                    .font(.yahui(.macBody))
                    .foregroundStyle(theme.color(.nativeTertiary))
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 18)
                    .frame(height: 40)
                    .debugFrame("search-none")
            } else {
                self.list(lines, current: current, center: query.isEmpty ? start : nil)
            }
        }
        .frame(width: Self.width)
        .background {
            Color.clear
                .yahuiSurface(.sidebarPeek, in: shape)
                .overlay(shape.strokeBorder(theme.color(.nativeSeparator), lineWidth: DesignTokens.Layout.macSeparator))
                .yahuiShadow(.toast)
        }
        .clipShape(shape)
        .onChange(of: query.isEmpty) { _, _ in highlighted = nil }
        // A pointer resting where the palette opens is no move: the line under it takes no highlight.
        .onAppear { pointer = NSEvent.mouseLocation }
        .debugFrame("search-palette")
    }

    /// A list chosen (Tab, a click on its name): its highlight starts where it starts; the keyboard stays in the field.
    private func choose(_ l: SearchList) {
        shell.searchList = l
        highlighted = nil
        focus += 1
    }

    /// The two lists' names, the chosen one raised as a chosen filter is, and the key that switches them.
    private func header(_ list: SearchList) -> some View {
        HStack(spacing: 4) {
            ForEach(SearchList.allCases, id: \.self) { l in
                let chosen = l == list
                Button { choose(l) } label: {
                    Text(L10n.t("search.list.\(l.rawValue)"))
                        .font(.yahui(.macCaption))
                        .fontWeight(chosen ? .semibold : .regular)
                        .foregroundStyle(theme.color(chosen ? .nativeText : .nativeSecondary))
                        .padding(.horizontal, SidebarFilterRow.buttonPadding)
                        .frame(minHeight: SidebarFilterRow.buttonHeight)
                        .background {
                            if chosen { Color.clear.yahuiSurface(.tabSelected, in: Capsule()).yahuiShadow(.tabSelected) }
                        }
                        .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(chosen ? .isSelected : [])
                .debugFrame("search-list-\(l.rawValue)")
            }
            SearchKeycap(symbol: "\u{21E5}")
                .padding(.leading, 4)
        }
        .padding(.horizontal, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .frame(height: 36)
        .debugFrame("search-lists")
    }

    /// `center`: the line to keep in the middle when the list is shown (Nearby's current place).
    private func list(_ lines: [SearchPlaceLine], current: String?, center: String?) -> some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(lines) { line in
                        let indent = CGFloat(line.depth) * SidebarMetrics.indent
                        SearchPaletteRow(model: shell.model, hit: line.hit, width: Self.width - 12 - indent)
                            .padding(.leading, indent)
                            .frame(height: Self.rowHeight)
                            .background {
                                if line.id == current {
                                    Color.clear
                                        .yahuiSurface(.sidebarSelection, in: RoundedRectangle(cornerRadius: 7))
                                        .matchedGeometryEffect(id: "highlight", in: highlight)
                                }
                            }
                            .contentShape(Rectangle())
                            .onContinuousHover { phase in
                                guard case .active = phase else { return }
                                let at = NSEvent.mouseLocation
                                if at != pointer { pointer = at; highlighted = line.id }
                            }
                            .onTapGesture { shell.openSearchHit(line.hit) }
                            .id(line.id)
                    }
                }
                .padding(6)
                .animation(reduceMotion ? nil : .timingCurve(DesignTokens.Easing.easeStandard, duration: DesignTokens.Motion.durFast),
                           value: current)
            }
            .frame(height: min(CGFloat(lines.count) * Self.rowHeight + 12, CGFloat(Self.visibleRows) * Self.rowHeight + 12))
            .onChange(of: current) { _, c in if let c { proxy.scrollTo(c) } }
            .onChange(of: center, initial: true) { _, c in
                guard let c else { return }
                DispatchQueue.main.async { proxy.scrollTo(c, anchor: .center) }
            }
        }
        .debugFrame("search-list")
    }
}

/// A key drawn as a key: its symbol in a quiet rounded outline.
private struct SearchKeycap: View {
    let symbol: String
    @Environment(\.theme) private var theme

    var body: some View {
        Text(symbol)
            .font(.system(size: 11, weight: .medium))
            .foregroundStyle(theme.color(.nativeTertiary))
            .frame(minWidth: 22, minHeight: 17)
            .overlay(RoundedRectangle(cornerRadius: 4).strokeBorder(theme.color(.nativeTertiary), lineWidth: 1))
            .accessibilityHidden(true)
    }
}

private struct SearchPaletteRow: View {
    let model: AppModel
    let hit: SearchHit
    let width: CGFloat
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 8) {
            icon.frame(width: 18, height: 18)
            BreadcrumbLine(segments: hit.segments, width: width - 18 - 8 - 20)
        }
        .padding(.horizontal, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(hit.segments.map(\.text).joined(separator: ", "))
        .accessibilityAddTraits(.isButton)
    }

    /// A workspace or a project is led by what leads its sidebar row: its project's picture, its colour block, the
    /// worktree glyph; the other kinds by their kind's symbol (an agent by its brand).
    @ViewBuilder private var icon: some View {
        if hit.kind == .agent {
            SidebarAgentDisc(kind: hit.markKind, diameter: 16)
        } else if let row = model.leadingRow(of: hit) {
            let img = model.projectIcon(row).flatMap(SidebarLabel.image)
            switch SidebarLeading.of(row, ownIcon: img != nil) {
            case .ownIcon:
                img?.resizable().interpolation(.high).aspectRatio(contentMode: .fill)
                    .frame(width: 16, height: 16)
                    .clipShape(RoundedRectangle(cornerRadius: 4, style: .continuous))
                    .accessibilityHidden(true)
                    .debugFrame("search-project-icon:\(row.title)")
            case .block(let hue):
                WorkspaceBlock(hue: hue, dark: theme.appearance == .dark)
                    .debugFrame("search-workspace-block:\(row.title)")
            case .symbol:
                if row.kind == .workspace && row.linkedWorktree {
                    WorktreeIcon(size: 15, color: theme.color(.link))
                } else if row.home {
                    Image(systemName: "house")
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(theme.color(.nativeSecondary))
                } else {
                    symbol
                }
            }
        } else {
            symbol
        }
    }

    private var symbol: some View {
        Image(systemName: Self.symbol(hit.kind))
            .font(.system(size: 12, weight: .medium))
            .foregroundStyle(theme.color(.nativeSecondary))
    }

    static func symbol(_ k: SearchKind) -> String {
        switch k {
        case .project: "square.stack.3d.up"
        case .machine: "desktopcomputer"
        case .group: "rectangle.3.group"
        case .workspace: "folder"
        case .tab: "square.on.square"
        case .pane: "rectangle"
        case .terminal, .agent: "terminal"
        }
    }
}

/// The palette's field. An AppKit field so that ↑ ↓ Return Esc arrive as its commands, which an input method
/// composing (marked text) keeps for itself; the field holds the text, so no character is lost while hits update.
private struct SearchPaletteField: NSViewRepresentable {
    @Binding var text: String
    /// A change gives the keyboard back to the field.
    let focus: Int
    let move: (SearchMove) -> Void
    let tab: () -> Void
    let submit: () -> Void
    let cancel: () -> Void

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> NSTextField {
        let f = NSTextField()
        f.isBordered = false
        f.drawsBackground = false
        f.focusRingType = .none
        f.font = .systemFont(ofSize: 17)
        f.usesSingleLineMode = true
        f.lineBreakMode = .byTruncatingTail
        f.placeholderString = L10n.t("search.field")
        f.setAccessibilityLabel(L10n.t("search.field"))
        f.delegate = context.coordinator
        DispatchQueue.main.async { f.window?.makeFirstResponder(f) }
        return f
    }

    func updateNSView(_ f: NSTextField, context: Context) {
        context.coordinator.parent = self
        guard context.coordinator.focus != focus else { return }
        context.coordinator.focus = focus
        DispatchQueue.main.async {
            guard let w = f.window, (w.firstResponder as? NSText)?.delegate as? NSTextField !== f else { return }
            w.makeFirstResponder(f)
        }
    }

    final class Coordinator: NSObject, NSTextFieldDelegate {
        var parent: SearchPaletteField
        var focus: Int
        init(_ parent: SearchPaletteField) { self.parent = parent; focus = parent.focus }

        func controlTextDidChange(_ n: Notification) {
            guard let f = n.object as? NSTextField else { return }
            // While an input method composes, the text is not the user's yet.
            if (f.currentEditor() as? NSTextView)?.hasMarkedText() == true { return }
            parent.text = f.stringValue
        }

        func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
            if textView.hasMarkedText() { return false }
            // The keyboard never leaves the field: the list's keys arrive here (⌃N ⌃P are ↓ ↑ in the
            // text system's bindings), Tab is never inserted.
            switch selector {
            case #selector(NSResponder.moveDown(_:)): parent.move(.step(1))
            case #selector(NSResponder.moveUp(_:)): parent.move(.step(-1))
            case #selector(NSResponder.scrollPageDown(_:)), #selector(NSResponder.pageDown(_:)): parent.move(.page(1))
            case #selector(NSResponder.scrollPageUp(_:)), #selector(NSResponder.pageUp(_:)): parent.move(.page(-1))
            case #selector(NSResponder.moveToEndOfDocument(_:)): parent.move(.last)
            case #selector(NSResponder.moveToBeginningOfDocument(_:)): parent.move(.first)
            case #selector(NSResponder.insertTab(_:)), #selector(NSResponder.insertBacktab(_:)): parent.tab()
            case #selector(NSResponder.insertNewline(_:)): parent.submit()
            case #selector(NSResponder.cancelOperation(_:)): parent.cancel()
            default: return false
            }
            return true
        }
    }
}
#endif
