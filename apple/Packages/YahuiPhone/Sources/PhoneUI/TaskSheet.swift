#if os(iOS)
import ChatHost
import DesignSystem
import PhoneState
import SwiftUI

/// The message box's tasks sheet (its tasks button): every task of the conversation, in sections that open
/// and close on their own, Running (open), No Further Messages (closed, only while there is one; "may have
/// ended") and Finished (closed; the latest first, a page at a time with Load more). Each row has its kind's mark, its name, and its kind, state and time under it. A
/// sub-agent's row pushes its conversation inside this sheet (the native back returns to the list); a
/// command's or a shell's row only says what it is. No row offers to stop a task. The sheet's own glass
/// shows through the list.
struct TaskSheet: View {
    let env: PhoneEnvironment
    let model: ComposerBoxModel
    let link: ChatComposerLink
    @State private var path: [String] = []
    @State private var detent: PresentationDetent = .medium
    @State private var runningOpen = true
    @State private var quietOpen = false
    @State private var finishedOpen = false
    @State private var finishedShown = ComposerBox.Tasks.pageSize
    @Environment(\.dismiss) private var dismiss
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var sheets: SubagentSheets { SubagentSheets.shared }
    private var tasks: ComposerBox.Tasks { model.box.tasks ?? .empty }

    var body: some View {
        let stack = sheets.stack
        NavigationStack(path: $path) {
            list
                .navigationTitle(PL10n.t("tasks.title"))
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button(role: .close) { dismiss() }.accessibilityIdentifier("taskSheet.close")
                    }
                }
                .navigationDestination(for: String.self) { id in
                    if let e = stack.first(where: { $0.conversationId == id }) {
                        SubagentLevel(env: env, entry: e) { dismiss() }
                    }
                }
        }
        .presentationDetents([.medium, .large], selection: $detent)
        .presentationDragIndicator(.visible)
        .accessibilityIdentifier("taskSheet")
        // A file link in a sub-agent's chat: the file sheet over this one.
        .modifier(PhoneFileSheetHost(env: env, active: { true }))
        // A sub-agent row asks the page, which asks the app to show it (`SubagentSheets`): pushed here.
        .onChange(of: stack.map(\.conversationId)) { _, ids in
            path = ids
            if !ids.isEmpty { detent = .large }
        }
        // The back button popped a level: the store follows (its watch ends).
        .onChange(of: path) { _, p in sheets.trim(to: p) }
        .onAppear { sheets.inTasks = true }
        .onDisappear {
            sheets.closeAll()
            sheets.inTasks = false
        }
    }

    private var list: some View {
        let running = tasks.runningRows
        let quiet = tasks.quietRows
        let finished = tasks.finished(shown: finishedShown)
        let finishedCount = tasks.finishedRows.count
        return List {
            if !running.isEmpty {
                Section {
                    if runningOpen { ForEach(running) { row($0) } }
                } header: {
                    header(PL10n.t("tasks.running"), count: running.count, open: $runningOpen, id: "taskSheet.running")
                }
            }
            if !quiet.isEmpty {
                Section {
                    if quietOpen { ForEach(quiet) { row($0) } }
                } header: {
                    header(PL10n.t("tasks.quiet"), count: quiet.count, open: $quietOpen, id: "taskSheet.quiet", note: PL10n.t("tasks.quietNote"))
                }
            }
            if finishedCount > 0 {
                Section {
                    if finishedOpen {
                        ForEach(finished.rows) { row($0) }
                    }
                } header: {
                    header(PL10n.t("tasks.finished"), count: finishedCount, open: $finishedOpen, id: "taskSheet.finished")
                } footer: {
                    if finishedOpen && finished.more {
                        Button(PL10n.t("tasks.more")) { finishedShown += ComposerBox.Tasks.pageSize }
                            .buttonStyle(.glass)
                            .frame(maxWidth: .infinity)
                            .padding(.top, 8)
                            .accessibilityIdentifier("taskSheet.more")
                    }
                }
            }
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
    }

    /// "Running 6 ⌄": the section's name and count, and under them `note` where the name needs one; a tap opens
    /// or closes it. A tap gesture, not a Button: a
    /// Button in a section header of this sheet's list got no tap (iOS 26.3).
    private func header(_ title: String, count: Int, open: Binding<Bool>, id: String, note: String? = nil) -> some View {
        let toggle = {
            withAnimation(reduceMotion ? nil : .default) { open.wrappedValue.toggle() }
        }
        return HStack(spacing: 6) {
            VStack(alignment: .leading, spacing: 1) {
                HStack(spacing: 6) {
                    Text(title)
                    Text(verbatim: "\(count)").monospacedDigit()
                    Image(systemName: open.wrappedValue ? "chevron.down" : "chevron.right")
                        .font(.footnote.weight(.semibold))
                        .accessibilityHidden(true)
                }
                if let note { Text(note).font(.footnote).foregroundStyle(.tertiary) }
            }
            Spacer(minLength: 0)
        }
        .font(.subheadline)
        .foregroundStyle(.secondary)
        .frame(minHeight: 44)
        .contentShape(Rectangle())
        .onTapGesture(perform: toggle)
        .textCase(nil)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isButton)
        .accessibilityAction { toggle() }
        .accessibilityValue(open.wrappedValue ? "expanded" : "collapsed")
        .accessibilityIdentifier(id)
    }

    @ViewBuilder private func row(_ r: ComposerBox.Tasks.Row) -> some View {
        if r.opensConversation {
            Button { link.task(r.id) } label: { TaskRowLabel(row: r, opens: true) }
                .buttonStyle(.plain)
                .accessibilityIdentifier("taskSheet.row.\(r.id)")
        } else {
            TaskRowLabel(row: r, opens: false)
                .accessibilityIdentifier("taskSheet.row.\(r.id)")
        }
    }
}

/// A task: its kind's mark, its name, and its kind, state and time under it; a chevron where it opens a
/// conversation. A running one's time is counted as it runs.
private struct TaskRowLabel: View {
    let row: ComposerBox.Tasks.Row
    let opens: Bool

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Image(systemName: row.symbol)
                .font(.body)
                .foregroundStyle(.secondary)
                .frame(width: 22)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 3) {
                HStack(alignment: .firstTextBaseline, spacing: 4) {
                    Text(row.name).lineLimit(4).truncationMode(.middle)
                    if opens {
                        Image(systemName: "chevron.right")
                            .font(.footnote.weight(.semibold))
                            .foregroundStyle(.tertiary)
                            .accessibilityHidden(true)
                    }
                }
                detail
                    .font(.subheadline)
                    .foregroundStyle(row.state == "failed" ? Color.red : Color.secondary)
            }
            Spacer(minLength: 0)
        }
        .frame(minHeight: 44)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(opens ? .isButton : [])
    }

    @ViewBuilder private var detail: some View {
        if row.done || row.since == nil {
            Text(row.detail(now: Date()))
        } else {
            TimelineView(.periodic(from: .now, by: 1)) { ctx in Text(row.detail(now: ctx.date)).monospacedDigit() }
        }
    }
}
#endif
