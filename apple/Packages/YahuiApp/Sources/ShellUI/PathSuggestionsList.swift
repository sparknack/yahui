import AppState
import DesignSystem
import PaneLayout
import SwiftUI

// The folders under a path field on the Mac (New Workspace › Folder, New Worktree › Options ›
// Folder): a floating list under the field, drawn at the sheet's level over the rest of the sheet,
// from the form's `PathSuggestions`. The list opens on the user's edit of the field or on ↓, and
// closes on Esc, focus loss and submit. Touch draws the same model as rows in its form.

// MARK: - Keys

/// A key the folder list may take from its field.
enum PathListKey: Equatable {
    case down, up, enter, tab, escape

    /// The keys the field offers to the list.
    static var equivalents: Set<KeyEquivalent> { [.downArrow, .upArrow, .return, .tab, .escape] }

    /// nil: not a key of the list (another key, or one held with ⇧ ⌃ ⌥ ⌘: ⇧Tab goes back a field).
    init?(_ key: KeyEquivalent, modifiers: EventModifiers) {
        guard modifiers.intersection([.shift, .control, .option, .command]).isEmpty else { return nil }
        switch key {
        case .downArrow: self = .down
        case .upArrow: self = .up
        case .return: self = .enter
        case .tab: self = .tab
        case .escape: self = .escape
        default: return nil
        }
    }
}

/// What a key does to the folder list.
enum PathListAction: Equatable {
    /// Not taken: the key goes on (the caret, the sheet's Return or Esc, the next field).
    case pass
    /// ↓ while closed: the list opens with its first row highlighted.
    case open
    case move(Int)
    /// Return on the highlighted row (its name).
    case choose(String)
    /// Tab: the field's text completed.
    case complete(String)
    /// Esc: the list closes (the next Esc is the sheet's Cancel).
    case close
}

/// The folder list as its field's keys see it.
struct PathListKeyState: Equatable {
    var open: Bool
    /// It has something to draw: rows, the loading row, the permission note or the checkbox.
    var drawable: Bool
    /// The field holds a path on the machine (`~`, `~/…`, `/…`).
    var hasPath: Bool
    var highlighted: String?
    /// What Tab completes to (`PathSuggestions.completion()`).
    var completion: String?
    /// An input method is composing in the field: every key is its.
    var markedText: Bool

    /// Open and drawn: the list holds the keys.
    var shown: Bool { open && drawable }

    func action(_ key: PathListKey) -> PathListAction {
        if markedText { return .pass }
        switch key {
        case .down: return shown ? .move(1) : !open && hasPath ? .open : .pass
        case .up: return shown ? .move(-1) : .pass
        case .enter: return shown ? highlighted.map(PathListAction.choose) ?? .pass : .pass
        case .tab: return shown ? completion.map(PathListAction.complete) ?? .pass : .pass
        case .escape: return shown ? .close : .pass
        }
    }
}

extension PathListKeyState {
    @MainActor init(_ s: PathSuggestions, markedText: Bool) {
        self.init(open: s.open, drawable: PathSuggestionsList.drawable(s), hasPath: s.query != nil, highlighted: s.highlighted,
                  completion: s.completion(), markedText: markedText)
    }
}

/// Hover highlights a row only once the pointer has moved while the list is shown: a list that
/// appears (or changes directory) under a still pointer highlights nothing.
struct PointerMotion: Equatable {
    /// Where the pointer was (screen) when the list appeared or changed directory; nil: not known.
    private let start: CGPoint?
    private(set) var moved = false

    init(at start: CGPoint?) { self.start = start }

    /// A hover over a row with the pointer at `p` (screen; nil: not known): true once the pointer is
    /// away from where it started. A hover that comes from the list appearing under it is not.
    mutating func saw(_ p: CGPoint?) -> Bool {
        if !moved, p == nil || start == nil || p != start { moved = true }
        return moved
    }
}

// MARK: - Placement

/// Where the list goes: under the field, or above it when the room below is smaller than the list
/// and smaller than the room above; as tall as its content and the room allow.
struct PathListPlacement: Equatable {
    /// The list's top in the container's space.
    let y: CGFloat
    let height: CGFloat
    let above: Bool

    /// `field` in the container's space (the sheet); `content`: the list's own height. The list keeps
    /// `gap` from the field and from the container's edge.
    init(field: CGRect, container: CGSize, content: CGFloat, gap: CGFloat = DesignTokens.Layout.macDirectorySuggestionsGap) {
        let below = container.height - field.maxY - 2 * gap
        let over = field.minY - 2 * gap
        above = below < content && below < over
        height = max(0, min(content, above ? over : below))
        y = above ? field.minY - gap - height : field.maxY + gap
    }
}

// MARK: - The field and the sheet

/// The folder list's bounds key: the path field's bounds.
struct PathFieldAnchorKey: SwiftUI.PreferenceKey {
    static var defaultValue: Anchor<CGRect>? { nil }
    static func reduce(value: inout Anchor<CGRect>?, nextValue: () -> Anchor<CGRect>?) {
        value = value ?? nextValue()
    }
}

extension View {
    /// A path field with a folder list: publishes its bounds for the list and offers it ↓ ↑ Return
    /// Tab Esc. `write`: sets the field's text (a chosen row, a completion).
    func pathField(_ s: PathSuggestions?, write: @escaping (String) -> Void) -> some View {
        anchorPreference(key: PathFieldAnchorKey.self, value: .bounds) { $0 }
            .onKeyPress(keys: PathListKey.equivalents) { press in
                guard let s, let key = PathListKey(press.key, modifiers: press.modifiers) else { return .ignored }
                let action = PathListKeyState(s, markedText: Platform.focusedFieldHasMarkedText()).action(key)
                return PathSuggestionsList.perform(action, on: s, write: write) ? .handled : .ignored
            }
    }

    /// Draws the folder list of the path field inside this view (the sheet) over everything in it,
    /// and closes the list when the field loses the focus (`focused`). `refocus` gives the field the
    /// focus back after a click in the list.
    func pathSuggestionsList(_ s: PathSuggestions?, focused: Bool, refocus: @escaping () -> Void,
                             write: @escaping (String) -> Void) -> some View {
        overlayPreferenceValue(PathFieldAnchorKey.self) { anchor in
            GeometryReader { g in
                if let s, let anchor, s.open, PathSuggestionsList.drawable(s) {
                    let field = g[anchor]
                    let place = PathListPlacement(field: field, container: g.size, content: PathSuggestionsList.contentHeight(s))
                    PathSuggestionsList(suggestions: s, refocus: refocus, write: write)
                        .frame(width: field.width, height: place.height)
                        .offset(x: field.minX, y: place.y)
                }
            }
        }
        .onChange(of: focused) { _, f in if !f, s?.open == true { s?.open = false } }
    }
}

// MARK: - The list

struct PathSuggestionsList: View {
    let suggestions: PathSuggestions
    let refocus: () -> Void
    let write: (String) -> Void
    /// Where the pointer was when the list appeared (a list is made as it shows).
    @State private var motion = PointerMotion(at: Platform.pointerLocation)
    @Environment(\.theme) private var theme

    private typealias Layout = DesignTokens.Layout

    /// The list has something to draw (else it is hidden while open).
    @MainActor static func drawable(_ s: PathSuggestions) -> Bool {
        switch s.status {
        case .loading, .failed: true
        case .idle, .ready: !s.rows.isEmpty || s.offersShowHidden
        }
    }

    /// Open and drawn: the list holds the keys (the sheet's Esc and Cancel are the list's then).
    @MainActor static func shown(_ s: PathSuggestions?) -> Bool {
        guard let s else { return false }
        return s.open && drawable(s)
    }

    /// Return chooses the highlighted row (the sheet's primary does not take it then).
    @MainActor static func takesReturn(_ s: PathSuggestions?) -> Bool { shown(s) && s?.highlighted != nil }

    /// The list's own height: the rows (at most `macDirectorySuggestionsMaxHeight`, then they scroll)
    /// or the one loading or permission row, and the checkbox's footer.
    static func contentHeight(rows: Int, note: Bool, footer: Bool) -> CGFloat {
        let row = Layout.macDirectorySuggestionHeight
        let body = note ? row : min(CGFloat(rows) * row, Layout.macDirectorySuggestionsMaxHeight)
        return body + (footer ? Layout.macSeparator + row : 0)
    }

    @MainActor static func contentHeight(_ s: PathSuggestions) -> CGFloat {
        contentHeight(rows: s.rows.count, note: note(s), footer: s.offersShowHidden)
    }

    /// One row in place of the rows: loading, or the permission note.
    @MainActor private static func note(_ s: PathSuggestions) -> Bool {
        switch s.status {
        case .loading, .failed: true
        case .idle, .ready: false
        }
    }

    /// Does what a key asks; false: the key is not taken.
    @MainActor static func perform(_ action: PathListAction, on s: PathSuggestions, write: (String) -> Void) -> Bool {
        switch action {
        case .pass:
            return false
        case .open:
            s.open = true
            s.moveHighlight(1)
        case .move(let delta):
            s.moveHighlight(delta)
        case .choose(let name):
            guard let row = s.rows.first(where: { $0.name == name }) else { return false }
            write(s.text(choosing: row))
        case .complete(let text):
            write(text)
        case .close:
            s.open = false
        }
        return true
    }

    var body: some View {
        let s = suggestions
        let box = RoundedRectangle(cornerRadius: DesignTokens.Radius.directorySuggestions)
        VStack(spacing: 0) {
            switch s.status {
            case .loading:
                HStack(spacing: Layout.macDirectorySuggestionSpacing) {
                    ProgressView().controlSize(.small)
                    Text(L10n.t("sheet.folders.loading")).font(.yahui(.macSuggestionNote)).foregroundStyle(theme.color(.nativeSecondary))
                    Spacer(minLength: 0)
                }
                .noteRow()
                .debugFrame("folder-loading")
            case .failed:
                Text(L10n.t("files.permission")).font(.yahui(.macSuggestionNote)).foregroundStyle(theme.color(.nativeSecondary))
                    .lineLimit(1).truncationMode(.tail)
                    .noteRow()
                    .debugFrame("folder-permission")
            case .idle, .ready:
                rows(s)
            }
            if s.offersShowHidden {
                Rectangle().fill(theme.color(.nativeSeparator)).frame(height: Layout.macSeparator)
                showHidden(s)
            }
        }
        .background(box.fill(theme.color(.nativeCanvas)))
        .clipShape(box)
        .overlay(box.strokeBorder(theme.color(.nativeDirectorySuggestionsBorder), lineWidth: Layout.macSeparator))
        .yahuiShadow(.directorySuggestions)
        .onChange(of: s.query?.dir) { motion = PointerMotion(at: Platform.pointerLocation) }
        .debugFrame("folder-list")
    }

    private func rows(_ s: PathSuggestions) -> some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(s.rows) { row in
                        rowView(row, highlighted: s.highlighted == row.name).id(row.name)
                    }
                }
            }
            .onChange(of: s.highlighted) { _, h in if let h { proxy.scrollTo(h) } }
        }
    }

    private func rowView(_ row: PathSuggestions.Row, highlighted: Bool) -> some View {
        Button {
            write(suggestions.text(choosing: row))
            refocus()
        } label: {
            HStack(spacing: Layout.macDirectorySuggestionSpacing) {
                Image(systemName: "folder").foregroundStyle(theme.color(.link)).frame(width: 16)
                Text(row.name).font(.yahui(.macBody)).foregroundStyle(theme.color(.nativeText))
                    .lineLimit(1).truncationMode(.middle)
                Spacer(minLength: 0)
            }
            // Dot names dimmed, as in the Files pane; the highlight stays full.
            .opacity(row.hidden ? 0.55 : 1)
            .padding(.horizontal, Layout.macDirectorySuggestionPadding)
            .frame(height: Layout.macDirectorySuggestionHeight)
            .background(highlighted ? theme.color(.nativeDirectorySuggestionSelectedFill) : .clear)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .focusable(false)
        .onContinuousHover { phase in
            guard case .active = phase, motion.saw(Platform.pointerLocation), suggestions.highlighted != row.name else { return }
            suggestions.highlighted = row.name
        }
        .debugFrame("folder-row:\(row.name)")
    }

    private func showHidden(_ s: PathSuggestions) -> some View {
        Toggle(L10n.t("sheet.folders.showHidden"), isOn: Binding(get: { s.showHidden }, set: { s.showHidden = $0; refocus() }))
            #if os(macOS)
            .toggleStyle(.checkbox)
            #endif
            .font(.yahui(.macSuggestionNote))
            .focusable(false)
            .debugFrame("folder-show-hidden")
            .noteRow()
    }
}

private extension View {
    /// A row of the list that is not a folder (loading, the permission note, the checkbox).
    func noteRow() -> some View {
        padding(.horizontal, DesignTokens.Layout.macDirectorySuggestionPadding)
            .frame(maxWidth: .infinity, minHeight: DesignTokens.Layout.macDirectorySuggestionHeight,
                   maxHeight: DesignTokens.Layout.macDirectorySuggestionHeight, alignment: .leading)
    }
}
