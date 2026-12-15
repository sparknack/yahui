#if os(macOS)
import AppKit
#endif
import AppState
import DesignSystem
import PaneLayout
import SharedUI
import SwiftUI

// The right sidebar's Changes tab (docs/01-overview/01.05-changes.md):
// Uncommitted | Branch, one quiet line of repository state,
// the changed files by section; a click opens a preview diff tab, a double
// click or Return a pinned one, Space a preview (touch: a tap, and Keep Open
// on the row or in its long-press menu). Read-only: nothing here stages,
// discards or commits.

/// The Changes tab: the selected workspace's changed files.
struct ChangesPane: View {
    let shell: Shell
    @Environment(\.theme) private var theme
    @FocusState private var focused: Bool
    @State private var showLoading = false
    /// The Mac: the last click on a row (a second one on it soon after: a double click, which pins).
    @State private var lastTap: (id: String, at: Date)?

    private var model: AppModel { shell.model }

    var body: some View {
        Group {
            if model.window.selectedWorkspace == nil {
                line(L10n.t("files.noWorkspace"))
            } else if let c = shell.changes {
                VStack(spacing: 0) {
                    header(c)
                    content(c)
                }
            } else {
                // No model yet (none before the client's git API is there): the list's wait.
                loading(nil).onAppear { shell.syncFiles() }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        // Shown again after it was not a repository (or the folder was gone): ask again.
        .onAppear { if let c = shell.changes, let f = c.failure, ChangesModelFatal.codes.contains(f.code) { c.reload() } }
        .debugFrame("changes")
    }

    // MARK: Header

    @ViewBuilder private func header(_ c: ChangesModel) -> some View {
        let cmp = Binding(get: { c.comparison }, set: { v in
            c.setComparison(v)
            model.filePanel.setComparison(v, machineId: c.machineId, workspaceId: c.workspaceId)
        })
        VStack(alignment: .leading, spacing: 6) {
            Picker("", selection: cmp) {
                Text(L10n.t("changes.uncommitted")).tag("uncommitted")
                Text(L10n.t("changes.branch")).tag("branch")
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .controlSize(Platform.isMac ? .small : .regular)
            .debugFrame("changes-comparison")
            if let s = c.status, c.failure == nil || !ChangesModelFatal.codes.contains(c.failure?.code ?? "") {
                repoLine(s, c).debugFrame("changes-repo")
            }
        }
        .padding(.horizontal, 12).padding(.bottom, 8)
    }

    private func repoLine(_ s: GitStatus, _ c: ChangesModel) -> some View {
        let r = s.repo
        var parts: [Text] = []
        let name = r.unborn ? (r.branch.map { $0 + " · " } ?? "") + L10n.t("changes.noCommit")
            : r.detached ? L10n.t("changes.detached", String((r.head ?? "").prefix(7))) : (r.branch ?? "")
        if !name.isEmpty { parts.append(Text(name).foregroundStyle(theme.color(.nativeText))) }
        var arrows = ""
        if let a = r.ahead, a > 0 { arrows += "↑\(a)" }
        if let b = r.behind, b > 0 { arrows += (arrows.isEmpty ? "" : " ") + "↓\(b)" }
        if !arrows.isEmpty { parts.append(Text(arrows).monospacedDigit()) }
        if let op = r.operation {
            var t = L10n.t("changes.op.\(op)")
            let n = Int(s.counts.conflicted)
            if n > 0 { t += ": " + (n == 1 ? L10n.t("changes.conflictsOne") : L10n.t("changes.conflicts", n)) }
            parts.append(Text(t).foregroundStyle(theme.color(.attention)))
        }
        if c.comparison == "branch" {
            if let ref = s.base.ref {
                let short = ref.replacingOccurrences(of: "refs/heads/", with: "").replacingOccurrences(of: "refs/remotes/", with: "")
                parts.append(Text(L10n.t("changes.vs", short) + (s.base.mergeBase.map { " (" + L10n.t("changes.mergeBase", String($0.prefix(7))) + ")" } ?? "")))
            } else if s.base.unavailable != nil {
                parts.append(Text(L10n.t("changes.noBase")))
            }
        }
        let joined = parts.enumerated().reduce(Text("")) { acc, e in e.offset == 0 ? e.element : acc + Text("  ·  ") + e.element }
        return joined.font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary)).lineLimit(1).truncationMode(.middle)
            .frame(maxWidth: .infinity, alignment: .leading)
    }

    // MARK: List

    @ViewBuilder private func content(_ c: ChangesModel) -> some View {
        if let f = c.failure, ChangesModelFatal.codes.contains(f.code) || c.status == nil {
            line(message(f, c)).debugFrame("changes-failure")
        } else if c.loading {
            loading(c.comparison)
        } else if c.files.isEmpty {
            empty(c).debugFrame("changes-empty")
        } else {
            list(c)
        }
    }

    /// The wait (for `comparison`'s status): shown only when it is really waited for.
    private func loading(_ comparison: String?) -> some View {
        Group { if showLoading { ProgressView(L10n.t("changes.loading")).controlSize(.small).padding(.top, 24) } else { Color.clear } }
            .task(id: comparison) { showLoading = false; try? await Task.sleep(for: .milliseconds(250)); showLoading = true }
            .debugFrame("changes-loading")
    }

    @ViewBuilder private func empty(_ c: ChangesModel) -> some View {
        let branch = Int(c.status?.counts.branch ?? 0)
        if c.comparison == "uncommitted" && branch > 0 {
            VStack(spacing: 8) {
                Text(L10n.t("changes.noUncommitted")).font(.yahui(.macBody)).foregroundStyle(theme.color(.nativeSecondary))
                Button(branch == 1 ? L10n.t("changes.viewBranchOne") : L10n.t("changes.viewBranch", branch)) {
                    c.setComparison("branch")
                    model.filePanel.setComparison("branch", machineId: c.machineId, workspaceId: c.workspaceId)
                }
                .linkButtonStyle().controlSize(.small)
                .debugFrame("changes-view-branch")
            }
            .padding(16).frame(maxWidth: .infinity)
        } else {
            line(L10n.t("changes.none"))
        }
    }

    private func list(_ c: ChangesModel) -> some View {
        let collapsed = model.filePanel.collapsedSections
        let sections = c.sections
        return ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(sections, id: \.section) { sec in
                        let shut = c.comparison != "branch" && collapsed.contains(sec.section)
                        if c.comparison != "branch" { sectionHeader(sec.section, count: sec.files.count, shut: shut) }
                        if !shut {
                            ForEach(sec.files) { f in row(f, c).id(f.id) }
                        }
                    }
                    if let s = c.status, s.truncated {
                        Text(L10n.t("changes.truncated", s.files.count, Int(s.total)))
                            .font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                            .padding(.horizontal, 8).padding(.vertical, 8)
                            .debugFrame("changes-truncated")
                    }
                }
                .padding(.horizontal, 6).padding(.bottom, 8)
            }
            .focusable()
            .focusEffectDisabled()
            .focused($focused)
            .onKeyPress(.downArrow) { move(c, 1, proxy); return .handled }
            .onKeyPress(.upArrow) { move(c, -1, proxy); return .handled }
            .onKeyPress(.return) { activate(c, pinned: true); return .handled }
            .onKeyPress(.space) { activate(c, pinned: false); return .handled }
            .onKeyPress(keys: ["r"]) { press in
                guard press.modifiers.contains(.command) else { return .ignored }
                c.reload()
                return .handled
            }
            .onChange(of: c.selection) { _, s in if let s { proxy.scrollTo(s) } }
        }
    }

    private func sectionHeader(_ section: String, count: Int, shut: Bool) -> some View {
        Button {
            var s = model.filePanel.collapsedSections
            if shut { s.remove(section) } else { s.insert(section) }
            model.filePanel.collapsedSections = s
        } label: {
            HStack(spacing: 4) {
                Image(systemName: shut ? "chevron.right" : "chevron.down").font(.system(size: 9, weight: .semibold)).frame(width: 10)
                Text(L10n.t("changes.section.\(section)")).font(.yahui(.macCaption).weight(.semibold))
                    .foregroundStyle(section == "conflicted" ? theme.color(.attention) : theme.color(.nativeSecondary))
                Text("\(count)").font(.yahui(.macCaption)).monospacedDigit().foregroundStyle(theme.color(.nativeSecondary))
                Spacer(minLength: 0)
            }
            .padding(.leading, 4).padding(.top, 8).padding(.bottom, 2)
            .frame(minHeight: Platform.isMac ? nil : DesignTokens.Layout.touchTarget, alignment: .bottom)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(L10n.t("changes.section.\(section)") + ", \(count)")
        .debugFrame("changes-section:\(section)")
    }

    private func chipColor(_ f: ChangedFile) -> Color {
        switch f.status {
        case "added", "untracked": return theme.color(.success)
        case "deleted": return theme.color(.danger)
        case "unmerged": return theme.color(.attention)
        default: return theme.color(.link)
        }
    }

    private func chip(_ f: ChangedFile) -> some View {
        let color = chipColor(f)
        return Text(f.letter).font(.system(size: 10, weight: .bold, design: .monospaced)).foregroundStyle(color)
            .frame(width: 16, height: 16)
            .background(RoundedRectangle(cornerRadius: 4).fill(color.opacity(0.14)))
            .accessibilityLabel(f.status)
    }

    private func title(_ f: ChangedFile) -> some View {
        let renamed = f.oldPath.map { ($0 as NSString).lastPathComponent }
        let name: String = renamed.map { $0 != f.name ? $0 + " → " + f.name : f.name } ?? f.name
        return Text(name).font(InspectorRows.nameFont).lineLimit(1).truncationMode(.middle)
            .foregroundStyle(theme.color(.nativeText))
            .layoutPriority(1)
    }

    @ViewBuilder private func folder(_ f: ChangedFile) -> some View {
        if !f.dir.isEmpty {
            Text(f.dir).font(InspectorRows.secondFont).lineLimit(1).truncationMode(.middle)
                .foregroundStyle(theme.color(.nativeSecondary))
        }
    }

    private func row(_ f: ChangedFile, _ c: ChangesModel) -> some View {
        let on = c.selection == f.id
        let touch = !Platform.isMac
        let height = InspectorRows.height(model.preferences.rowDensity)
        // Touch at the Standard and Roomy densities: the folder on a second line, as the sidebar's rows.
        let twoLines = touch && model.preferences.rowDensity.metrics.twoLines && !f.dir.isEmpty
        let keep = { shell.keepOpenChange(f) }
        return HStack(spacing: 0) {
            HStack(spacing: 6) {
                chip(f)
                if twoLines {
                    VStack(alignment: .leading, spacing: 1) {
                        title(f)
                        folder(f)
                    }
                    .layoutPriority(1)
                } else {
                    title(f)
                    folder(f)
                }
                Spacer(minLength: 4)
                // The counts never clip: the name and folder truncate first.
                counts(f).fixedSize().layoutPriority(3)
            }
            .padding(.horizontal, 4)
            .modifier(InspectorRowHeight(height: height))
            .contentShape(Rectangle())
            .onTapGesture { tap(f) }
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isButton)
            .modifier(TouchRowElement(id: "changes.row.\(f.section).\(f.path)", children: nil))
            // Touch: Keep Open on the picked file, one tap (the Mac's double click).
            if touch && on {
                KeepOpenButton(panel: model.filePanel, path: f.path, diffSection: f.section, height: height,
                               id: "changes.keepOpen", keep: keep)
            }
        }
        .background(InspectorRowSelection(on: on, focused: focused))
        .help(fullPath(f))
        .modifier(InspectorRowMenu(title: fullPath(f), path: f.path, keepOpen: keep))
        .debugFrame("change-row:\(f.section):\(f.path)")
    }

    /// The file's path under the workspace's folder (a rename: from where).
    private func fullPath(_ f: ChangedFile) -> String { (f.oldPath.map { $0 + " → " } ?? "") + f.path }

    /// One click: a preview diff tab; on the Mac a double click (its second click): pinned. Touch has
    /// Keep Open instead (never a double tap).
    private func tap(_ f: ChangedFile) {
        #if os(macOS)
        let now = Date()
        let double = lastTap.map { $0.id == f.id && now.timeIntervalSince($0.at) <= NSEvent.doubleClickInterval } ?? false
        lastTap = double ? nil : (f.id, now)
        #else
        let double = false
        #endif
        DebugFrames.shared.event("change tap \(f.path) double=\(double)")
        focused = true
        shell.openChange(f, pinned: double)
    }

    @ViewBuilder private func counts(_ f: ChangedFile) -> some View {
        if f.binary {
            Text(L10n.t("changes.binary")).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
        } else if f.additions != nil || f.deletions != nil {
            HStack(spacing: 4) {
                Text("+\(f.additions ?? 0)").foregroundStyle(theme.color(.success))
                Text("−\(f.deletions ?? 0)").foregroundStyle(theme.color(.danger))
            }
            .font(.yahui(.macCaption)).monospacedDigit()
        }
    }

    private func move(_ c: ChangesModel, _ d: Int, _ proxy: ScrollViewProxy) {
        let collapsed = model.filePanel.collapsedSections
        let ids = c.sections.filter { c.comparison == "branch" || !collapsed.contains($0.section) }.flatMap { $0.files.map(\.id) }
        guard !ids.isEmpty else { return }
        let i = c.selection.flatMap { ids.firstIndex(of: $0) } ?? (d > 0 ? -1 : ids.count)
        c.selection = ids[max(0, min(ids.count - 1, i + d))]
    }

    private func activate(_ c: ChangesModel, pinned: Bool) {
        guard let s = c.selection, let f = c.files.first(where: { $0.id == s }) else { return }
        shell.openChange(f, pinned: pinned)
    }

    private func message(_ f: FilesError, _ c: ChangesModel) -> String {
        let m = model.machineName(c.machineId)
        switch f.code {
        case "not_a_repository": return f.message.contains("unsafe") || f.message.contains("safe.directory") ? L10n.t("changes.unsafe") : L10n.t("changes.notRepo")
        case "git_unavailable":
            return f.message.contains("old") ? L10n.t("changes.gitOld", m, f.message) : L10n.t("changes.gitMissing", m)
        case "no_route", "runtime_offline": return L10n.t("changes.offline", m)
        case "root_gone": return L10n.t("changes.rootGone")
        case "protocol_unavailable": return L10n.t("changes.unavailable")
        default: return L10n.t("changes.failed", f.code)
        }
    }

    private func line(_ text: String) -> some View {
        Text(text).font(.yahui(.macBody)).foregroundStyle(theme.color(.nativeSecondary))
            .multilineTextAlignment(.center).padding(16)
            .frame(maxWidth: .infinity, alignment: .center)
    }
}

/// The failures that replace the list (the others keep the list shown).
enum ChangesModelFatal {
    static let codes: Set<String> = ["not_a_repository", "git_unavailable", "root_gone", "protocol_unavailable", "forbidden", "invalid_params"]
}
