#if os(iOS)
import AppState
import ChatHost
import DesignSystem
import PhoneState
import SwiftUI

// The iPhone's Changes: the pane button's menu offers
// "Changes…" when the pane's workspace is a repository with changes; a
// bottom sheet lists them (Uncommitted | Branch, the sections) and a tap
// pushes the file's unified diff inside the sheet (the file sheet's viewer,
// drawn by the renderer the settings choose). Done or a swipe down closes it.
// Read-only.

struct PhoneChangesSheet: View {
    let env: PhoneEnvironment
    let ref: WorkspaceRef
    let close: () -> Void
    @State private var path: [ChangedFile] = []
    @Environment(\.theme) private var theme

    private var changes: ChangesModel? { env.model.changesModel(machineId: ref.machineId, workspaceId: ref.workspaceId) }

    var body: some View {
        NavigationStack(path: $path) {
            Group {
                // No model yet (none before the client's git API is there): a wait, not "too old".
                if let c = changes { list(c) } else { ProgressView(L10n.t("changes.loading")).padding() }
            }
            .navigationTitle(L10n.t("changes.sheetTitle"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button(PL10n.t("pane.done"), action: close).accessibilityIdentifier("changesSheet.close")
                }
            }
            .navigationDestination(for: ChangedFile.self) { f in PhoneDiffPage(env: env, ref: ref, file: f) }
        }
        .presentationDetents([.large])
        .presentationDragIndicator(.visible)
        .accessibilityIdentifier("changesSheet")
    }

    @ViewBuilder private func list(_ c: ChangesModel) -> some View {
        let cmp = Binding(get: { c.comparison }, set: { v in
            c.setComparison(v)
            env.model.filePanel.setComparison(v, machineId: c.machineId, workspaceId: c.workspaceId)
        })
        List {
            Section {
                Picker("", selection: cmp) {
                    Text(L10n.t("changes.uncommitted")).tag("uncommitted")
                    Text(L10n.t("changes.branch")).tag("branch")
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .accessibilityIdentifier("changesSheet.comparison")
                if let s = c.status, let b = s.repo.branch ?? s.repo.head.map({ L10n.t("changes.detached", String($0.prefix(7))) }) {
                    Text(b + (s.repo.operation.map { "  ·  " + L10n.t("changes.op.\($0)") } ?? ""))
                        .font(.footnote).foregroundStyle(.secondary)
                }
            }
            if let f = c.failure, c.status == nil {
                Text(f.code == "not_a_repository" ? L10n.t("changes.notRepo") : L10n.t("changes.failed", f.code)).foregroundStyle(.secondary)
            } else if c.loading {
                ProgressView(L10n.t("changes.loading"))
            } else if c.files.isEmpty {
                let branch = Int(c.status?.counts.branch ?? 0)
                if c.comparison == "uncommitted" && branch > 0 {
                    Section {
                        Text(L10n.t("changes.noUncommitted")).foregroundStyle(.secondary)
                        Button(branch == 1 ? L10n.t("changes.viewBranchOne") : L10n.t("changes.viewBranch", branch)) { cmp.wrappedValue = "branch" }
                    }
                } else {
                    Text(L10n.t("changes.none")).foregroundStyle(.secondary)
                }
            } else {
                ForEach(c.sections, id: \.section) { sec in
                    Section(c.comparison == "branch" ? "" : L10n.t("changes.section.\(sec.section)") + " · \(sec.files.count)") {
                        ForEach(sec.files) { f in
                            NavigationLink(value: f) { row(f) }
                                .accessibilityIdentifier("changesSheet.row.\(f.path)")
                        }
                    }
                }
                if let s = c.status, s.truncated {
                    Text(L10n.t("changes.truncated", s.files.count, Int(s.total))).font(.footnote).foregroundStyle(.secondary)
                }
            }
        }
        .listStyle(.insetGrouped)
    }

    private func row(_ f: ChangedFile) -> some View {
        let color: Color = ["added", "untracked"].contains(f.status) ? theme.color(.success) : f.status == "deleted" ? theme.color(.danger)
            : f.status == "unmerged" ? theme.color(.attention) : theme.color(.link)
        return HStack(spacing: 10) {
            Text(f.letter).font(.system(size: 12, weight: .bold, design: .monospaced)).foregroundStyle(color)
                .frame(width: 22, height: 22).background(RoundedRectangle(cornerRadius: 5).fill(color.opacity(0.14)))
            VStack(alignment: .leading, spacing: 1) {
                Text((f.oldPath.map { ($0 as NSString).lastPathComponent + " → " } ?? "") + f.name).lineLimit(1).truncationMode(.middle)
                if !f.dir.isEmpty { Text(f.dir).font(.footnote).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle) }
            }
            Spacer(minLength: 4)
            if f.binary {
                Text(L10n.t("changes.binary")).font(.footnote).foregroundStyle(.secondary)
            } else if f.additions != nil || f.deletions != nil {
                Text("+\(f.additions ?? 0)").foregroundStyle(theme.color(.success)).font(.footnote.monospacedDigit())
                Text("−\(f.deletions ?? 0)").foregroundStyle(theme.color(.danger)).font(.footnote.monospacedDigit())
            }
        }
    }
}

/// One file's unified diff inside the Changes sheet (the file sheet's viewer).
struct PhoneDiffPage: View {
    let env: PhoneEnvironment
    let ref: WorkspaceRef
    let file: ChangedFile
    @Environment(\.theme) private var theme

    var body: some View {
        PhoneViewerBody(env: env)
            .ignoresSafeArea(.container, edges: .bottom)
            .navigationTitle(file.name)
            .navigationBarTitleDisplayMode(.inline)
            // A container: the viewer inside keeps its own name.
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("changesSheet.diff")
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button(PL10n.t("pane.done")) { env.changesSheet = nil }.accessibilityIdentifier("changesSheet.close")
                }
                ToolbarItem(placement: .primaryAction) { PhoneViewerMenu(env: env) }
            }
            .onAppear {
                let panel = env.model.filePanel
                panel.open(FileRef(machineId: ref.machineId, scope: .workspace(ref.workspaceId), path: file.path, diff: DiffRef(file)), preview: false)
                // Not the file sheet's open (PhoneFileSheetHost follows pendingOpen): handed to the viewer here.
                guard let p = panel.pendingOpen else { return }
                panel.pendingOpen = nil
                if env.viewerIsZeroKit {
                    let v = env.zeroKitViewer
                    v.setTheme(theme.id)
                    v.open(p)
                } else {
                    let v = env.viewer
                    v.setTheme(theme.id)
                    v.openChange(p)
                }
            }
    }
}

/// The Changes sheet on the pane screen.
struct PhoneChangesSheetHost: ViewModifier {
    let env: PhoneEnvironment

    func body(content: Content) -> some View {
        content.sheet(isPresented: Binding(get: { env.changesSheet != nil }, set: { if !$0 { env.changesSheet = nil } })) {
            if let ref = env.changesSheet {
                PhoneChangesSheet(env: env, ref: ref) { env.changesSheet = nil }
                    // The diffs it opened go with it.
                    .onDisappear { if env.viewerIsZeroKit { env.zeroKitViewer.closeAll() } }
            }
        }
    }
}
#endif
