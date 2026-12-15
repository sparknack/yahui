#if os(iOS)
import AppState
import DesignSystem
import SharedUI
import SwiftUI

// The sub-agent view on touch (the iPhone's pane, the iPad's chat plate): a tap on a sub-agent in a
// chat (a launch or finished row's Open) presents a native sheet, like the file sheet (a sub-agent row
// of the message box's tasks sheet is pushed inside that sheet instead, TaskSheet.swift):
// its title bar names the sub-agent with a status chip and Read-only, Done closes it, a swipe down
// dismisses it. Medium and large detents on the iPhone (opens large; pulled to medium the main
// conversation shows behind), a form sheet on the iPad. The content is the sub-agent's conversation
// drawn by the chat page (no composer, the page's read-only note at the end), live while it runs. A
// sub-agent opened inside it is pushed with a native back button. Hosted once per window
// (`SubagentSheetHost`).

struct SubagentSheet: View {
    let model: AppModel
    @State private var path: [String] = []
    @State private var detent: PresentationDetent = .large
    @Environment(\.theme) private var theme

    private var sheets: SubagentSheets { SubagentSheets.shared }

    var body: some View {
        let stack = sheets.stack
        NavigationStack(path: $path) {
            Group {
                if let root = stack.first { level(root) } else { Color.clear }
            }
            .navigationDestination(for: String.self) { id in
                if let e = stack.first(where: { $0.conversationId == id }) { level(e) }
            }
        }
        .presentationDetents([.medium, .large], selection: $detent)
        .presentationDragIndicator(.visible)
        .presentationBackgroundInteraction(.enabled(upThrough: .medium))
        .accessibilityIdentifier("subagentSheet")
        .touchSheet(swipe: .closes) { sheets.closeAll() }
        // What a link in the sub-agent's chat opens: over this sheet, or this sheet closes first.
        .modifier(ChatSheetFiles(model: model) { sheets.closeAll() })
        .onChange(of: stack.map(\.conversationId)) { _, ids in path = Array(ids.dropFirst()) }
        .onChange(of: path) { _, p in
            // The back button popped a level: the store follows.
            if let first = stack.first { sheets.trim(to: [first.conversationId] + p) }
        }
        .onAppear { path = Array(stack.dropFirst().map(\.conversationId)) }
    }

    private func level(_ e: SubagentSheets.Entry) -> some View {
        SubagentLevel(model: model, entry: e) { sheets.closeAll() }
    }
}

/// One sub-agent's conversation in a sheet's navigation stack: its chat page, read-only, its name, state and
/// Read-only in the title bar, Done. Also a level of the message box's tasks sheet (TaskSheet).
struct SubagentLevel: View {
    let model: AppModel
    let entry: SubagentSheets.Entry
    let done: () -> Void
    @Environment(\.theme) private var theme

    private var sheets: SubagentSheets { SubagentSheets.shared }

    var body: some View {
        let e = entry
        // A conversation that cannot be watched: its page says why (not "Loading…" forever).
        let session = sheets.session(e, model: model)
        ChatPhoneView(controller: ChatViewRegistry.shared.controller(machineId: e.machineId, paneId: e.paneKey, model: model),
                      session: session,
                      metaJSON: SubagentSheets.metaJSON(e, model: model),
                      themeId: theme.id,
                      failure: session == nil ? sheets.failure(e) : nil)
            .ignoresSafeArea(.container, edges: .bottom)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .principal) { titleBar(e) }
                ToolbarItem(placement: .confirmationAction) {
                    Button(L10n.t("composer.done"), action: done).accessibilityIdentifier("subagentSheet.done")
                }
            }
            .accessibilityIdentifier("subagentSheet.chat")
    }

    private func titleBar(_ e: SubagentSheets.Entry) -> some View {
        HStack(spacing: 6) {
            Text(e.title).font(.headline).lineLimit(1).truncationMode(.middle)
                .accessibilityIdentifier("subagentSheet.title")
            if let s = SubagentSheets.stateText(e.state) {
                Text(s).font(.caption.weight(.semibold))
                    .padding(.horizontal, 7).padding(.vertical, 2)
                    .background(Capsule().fill(SubagentSheets.chipColor(e.state).opacity(0.16)))
                    .foregroundStyle(SubagentSheets.chipColor(e.state))
                    .accessibilityIdentifier("subagentSheet.state")
            }
            Text("Read-only").font(.caption).foregroundStyle(.secondary)
        }
    }
}

/// The sub-agent sheet, once per window (the iPhone's pane screen, the iPad's window): shown while a chat
/// asked to show a sub-agent.
public struct SubagentSheetHost: ViewModifier {
    let model: AppModel

    public init(model: AppModel) { self.model = model }

    public func body(content: Content) -> some View {
        let sheets = SubagentSheets.shared
        // Read here, in the body, so the view follows the store (a getter alone is not observed).
        let shown = sheets.isShown && !sheets.inTasks
        content.sheet(isPresented: Binding(get: { shown }, set: { if !$0 { sheets.closeAll() } })) {
            SubagentSheet(model: model)
        }
    }
}
#endif

#if os(iOS)
/// How a chat sheet (the tasks sheet, the sub-agent sheet) shows a file a link in it opens: the window's
/// file sheet over it (the iPhone's pane screen sets it); unset where the window shows files itself (the
/// iPad's file plate).
public struct ChatSheetFileHost: Sendable {
    let wrap: @MainActor @Sendable (AnyView) -> AnyView
    public init(_ wrap: @escaping @MainActor @Sendable (AnyView) -> AnyView) { self.wrap = wrap }
}

extension EnvironmentValues {
    @Entry public var chatSheetFiles: ChatSheetFileHost? = nil
}

/// What a link in a chat sheet opens is never left behind the sheet. A file (a link, an attachment, Show
/// Changes): in the window's file sheet over it where the window has one (`chatSheetFiles`); where the
/// window shows files itself (the iPad's viewer), the sheet closes as the file opens there. A forwarded
/// page (`ForwardStore.webSheet`, presented by the window, which cannot present it over the sheet): the
/// sheet closes first and the page is presented once the sheet is gone.
struct ChatSheetFiles: ViewModifier {
    let model: AppModel
    /// Closes the sheet.
    let close: () -> Void
    @Environment(\.chatSheetFiles) private var files
    /// The forwarded page asked for while the sheet was up.
    @State private var heldPage: ForwardStore.WebSheet?

    func body(content: Content) -> some View {
        Group {
            if let files { files.wrap(AnyView(content)) } else { content }
        }
        .onChange(of: model.filePanel.opened) { _, _ in
            if files == nil { close() }
        }
        .onChange(of: model.forwards.webSheet) { _, page in
            guard let page else { return }
            heldPage = page
            model.forwards.webSheet = nil
            close()
        }
        .onDisappear {
            if let heldPage { model.forwards.webSheet = heldPage }
            heldPage = nil
        }
    }
}
#endif
