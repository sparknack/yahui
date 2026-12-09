#if os(iOS)
import AppState
import ChatHost
import DesignSystem
import PhoneState
import SwiftUI

// The iPhone's sub-agent view: a tap on a sub-agent in a chat (a launch or
// finished row's Open) presents a native bottom sheet, like the file sheet (a sub-agent row of the
// message box's tasks sheet is pushed inside that sheet instead, TaskSheet.swift):
// its title bar names the sub-agent with a status chip and Read-only, Done closes it, a swipe down
// dismisses it. Medium and large detents (opens large; pulled to medium the main conversation shows
// behind). The content is the sub-agent's conversation drawn by the chat page (phone layout, no
// composer, the page's read-only note at the end), live while it runs. A sub-agent opened inside it
// is pushed with a native back button. The iPad keeps the page's side view.

struct SubagentSheet: View {
    let env: PhoneEnvironment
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
        // A file link in the sub-agent's chat: the file sheet over this one.
        .modifier(PhoneFileSheetHost(env: env, active: { true }))
        .onChange(of: stack.map(\.conversationId)) { _, ids in path = Array(ids.dropFirst()) }
        .onChange(of: path) { _, p in
            // The back button popped a level: the store follows.
            if let first = stack.first { sheets.trim(to: [first.conversationId] + p) }
        }
        .onAppear { path = Array(stack.dropFirst().map(\.conversationId)) }
    }

    private func level(_ e: SubagentSheets.Entry) -> some View {
        SubagentLevel(env: env, entry: e) { sheets.closeAll() }
    }
}

/// One sub-agent's conversation in a sheet's navigation stack: its chat page, read-only, its name, state and
/// Read-only in the title bar, Done. Also a level of the message box's tasks sheet (TaskSheet).
struct SubagentLevel: View {
    let env: PhoneEnvironment
    let entry: SubagentSheets.Entry
    let done: () -> Void
    @Environment(\.theme) private var theme

    private var sheets: SubagentSheets { SubagentSheets.shared }

    var body: some View {
        let e = entry, model = env.model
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
                    Button(PL10n.t("pane.done"), action: done).accessibilityIdentifier("subagentSheet.done")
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
                    .background(Capsule().fill(chipColor(e.state).opacity(0.16)))
                    .foregroundStyle(chipColor(e.state))
                    .accessibilityIdentifier("subagentSheet.state")
            }
            Text("Read-only").font(.caption).foregroundStyle(.secondary)
        }
    }

    private func chipColor(_ s: String?) -> Color {
        switch s {
        case "failed": .red
        case "completed": .green
        default: .accentColor
        }
    }
}

/// The sheet on the pane screen: shown while a chat asked to show a sub-agent.
struct SubagentSheetHost: ViewModifier {
    let env: PhoneEnvironment

    func body(content: Content) -> some View {
        let sheets = SubagentSheets.shared
        // Read here, in the body, so the view follows the store (a getter alone is not observed).
        let shown = sheets.isShown && !sheets.inTasks
        content.sheet(isPresented: Binding(get: { shown }, set: { if !$0 { sheets.closeAll() } })) {
            SubagentSheet(env: env)
        }
    }
}
#endif
