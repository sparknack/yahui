#if os(iOS)
import DesignSystem
import SwiftUI
import UIKit

/// Find in a ZeroKit chat or file viewer on touch: whether it is open, the text searched for, and the current match
/// and the count as the controller's search reports them. The controller holds it (`touchFind`); the pane menu or the
/// sheet's menu opens it.
@MainActor @Observable public final class ZeroKitTouchFind {
    public private(set) var isOpen = false
    var query = ""
    var current = 0
    var total = 0

    public init() {}

    public func open() { isOpen = true }

    func close() {
        isOpen = false
        query = ""
        current = 0
        total = 0
    }
}

/// What the find bar searches: the chat, or the file viewer.
@MainActor protocol ZeroKitTouchFindTarget: AnyObject {
    var touchFind: ZeroKitTouchFind { get }
    func updateSearchQuery(_ query: String, jumpToFirst: Bool)
    func stepSearchMatch(delta: Int)
    /// Told the current match (from 1) and the count as they change.
    var onSearchStateChanged: ((Int, Int) -> Void)? { get set }
    /// The keyboard or the screen's turn has ended its motion.
    func searchBandSettled(animated: Bool)
}

extension ZeroKitChatController: ZeroKitTouchFindTarget {}

extension ZeroKitViewerController: ZeroKitTouchFindTarget {
    public func updateSearchQuery(_ query: String, jumpToFirst: Bool) {
        updateFindQuery(query, jumpToFirst: jumpToFirst)
    }

    /// The next or previous match (they wrap), scrolled into view.
    public func stepSearchMatch(delta: Int) {
        stepFindMatch(delta: delta)
    }

    /// The keyboard came or went: the current match back above the bar and the keyboard if it went under them.
    public func searchBandSettled(animated: Bool) {
        guard findMatches.indices.contains(findMatchIndex) else { return }
        canvasController.keepSearchMatchInView(findMatches[findMatchIndex])
    }
}

/// The find bar in place of the message box, above the keyboard while it is up and at the bottom of the safe area
/// while it is down (the pane lays it out as it lays out the box): the field, the match count, previous and next
/// (they wrap), and Done. The search runs as the text is typed; the current match is kept between the bars as the
/// keyboard comes and goes and the screen turns. Done, or the bar swiped down, closes it and clears the
/// highlights; the conversation stays where it is.
public struct ZeroKitTouchFindBar: View {
    /// The clear margin over the bar's glass: what the bar covers starts below it.
    public static let topMargin: CGFloat = 4
    /// The glass's height; its controls are as high, so the bar's own frame is the glass's.
    static let rowHeight: CGFloat = 52

    let controller: any ZeroKitTouchFindTarget
    let prompt: String
    @Bindable var find: ZeroKitTouchFind
    @FocusState private var focused: Bool
    /// How far a finger has pulled the bar down.
    @State private var pull: CGFloat = 0
    @Environment(\.theme) private var theme

    public init(controller: ZeroKitChatController) {
        self.controller = controller
        prompt = "Find in Chat"
        _find = Bindable(controller.touchFind)
    }

    /// The bar over the file viewer's bottom (the sheet lays it out over the viewer's bottom inset).
    public init(viewer: ZeroKitViewerController) {
        controller = viewer
        prompt = "Find"
        _find = Bindable(viewer.touchFind)
    }

    public var body: some View {
        HStack(spacing: 0) {
            Image(systemName: "magnifyingglass")
                .font(.system(size: 15, weight: .medium))
                .foregroundStyle(theme.color(.secondary))
                .padding(.leading, 16)
                .padding(.trailing, 8)
                .accessibilityHidden(true)
            TextField(text: $find.query, prompt: Text(prompt).foregroundStyle(theme.color(.secondary))) {
                Text(prompt)
            }
            .focused($focused)
            .submitLabel(.search)
            .autocorrectionDisabled()
            .textInputAutocapitalization(.never)
            .frame(maxWidth: .infinity, minHeight: Self.rowHeight)
            .accessibilityIdentifier("find.field")
            if !find.query.isEmpty {
                Text(find.total > 0 ? "\(find.current) of \(find.total)" : "No matches")
                    .font(.footnote.monospacedDigit())
                    .foregroundStyle(find.total > 0 ? theme.color(.secondary) : theme.color(.danger))
                    .lineLimit(1)
                    .fixedSize()
                    .padding(.horizontal, 6)
                    .accessibilityIdentifier("find.count")
            }
            step("chevron.up", "Previous Match", id: "find.previous", by: -1)
            step("chevron.down", "Next Match", id: "find.next", by: 1)
            Button(action: close) {
                Text("Done").font(.body.weight(.semibold)).foregroundStyle(theme.color(.link))
                    .frame(minWidth: 44, minHeight: Self.rowHeight)
                    .padding(.leading, 6)
                    .padding(.trailing, 12)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("find.done")
        }
        .glassEffect(.regular, in: RoundedRectangle(cornerRadius: 26, style: .continuous))
        .padding(.horizontal, 10)
        .padding(.top, Self.topMargin)
        .padding(.bottom, 6)
        .offset(y: pull)
        // A swipe down closes it: the bar follows the finger down (up only a little) and goes past a short way or
        // a quick flick; short of it, it springs back.
        .simultaneousGesture(DragGesture(minimumDistance: 12, coordinateSpace: .global)
            .onChanged { v in
                let dy = v.translation.height
                pull = dy > 0 ? dy : dy / 6
            }
            .onEnded { v in
                if v.translation.height > 44 || v.predictedEndTranslation.height > 140 {
                    close()
                } else {
                    withAnimation(.spring(duration: 0.3)) { pull = 0 }
                }
            })
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("find.bar")
        .onChange(of: find.query) { _, q in controller.updateSearchQuery(q, jumpToFirst: true) }
        .onAppear {
            controller.onSearchStateChanged = { [find] current, total in
                find.current = current
                find.total = total
            }
        }
        // The field takes the keyboard as the bar comes in: asked again each frame or so until it has it (a focus
        // asked for while the bar's transition inserts it does not take).
        .task {
            for _ in 0..<12 {
                focused = true
                try? await Task.sleep(for: .milliseconds(50))
                if focused { break }
            }
        }
        // Gone without Done (the pane left or became a neighbour of the tab pager): closed all the same.
        .onDisappear {
            guard find.isOpen else { return }
            controller.updateSearchQuery("", jumpToFirst: false)
            find.close()
        }
        // The keyboard came or went, or the screen turned: once the motion has ended, the current match back
        // between the bars if it was between them before and went under one (`searchBandSettled`).
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardDidShowNotification)) { _ in
            controller.searchBandSettled(animated: true)
        }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardDidHideNotification)) { _ in
            controller.searchBandSettled(animated: true)
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { _ in
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { [controller] in controller.searchBandSettled(animated: true) }
        }
    }

    private func step(_ symbol: String, _ label: String, id: String, by delta: Int) -> some View {
        Button { controller.stepSearchMatch(delta: delta) } label: {
            Image(systemName: symbol).font(.system(size: 17, weight: .semibold))
                .foregroundStyle(theme.color(.link))
                .frame(width: 44, height: Self.rowHeight)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(find.total == 0)
        .opacity(find.total == 0 ? 0.35 : 1)
        .accessibilityLabel(label)
        .accessibilityIdentifier(id)
    }

    private func close() {
        focused = false
        controller.updateSearchQuery("", jumpToFirst: false)
        withAnimation(.spring(duration: 0.32)) {
            find.close()
            pull = 0
        }
    }
}
#endif
