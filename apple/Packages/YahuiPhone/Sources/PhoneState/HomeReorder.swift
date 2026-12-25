import AppState
import Foundation

/// One section of a Home list in its edit state: the workspaces that move among each other
/// (`AppModel.siblings`: the workspace rows of one parent in the sidebar, of one runtime, not linked
/// worktrees), in the list's order.
public struct HomeReorderSet: Equatable, Sendable, Identifiable {
    public var id: String
    /// The section's header: the machine as the list names it ("studio", or with its runtime "build-box ·
    /// herdr · nightly"); a group under it after the machine and its runtime ("studio · Home"); a project on
    /// several machines before the machine ("carousel · studio"). The runtime stays whole; the machine's name
    /// gives way first (`RuntimeLabel`).
    public var label: RuntimeLabel
    public var rows: [HomeReorderRow]
    /// The header as one string.
    public var title: String { label.text }
}

/// A workspace in a Home list's edit state.
public struct HomeReorderRow: Equatable, Sendable, Identifiable {
    public var ref: WorkspaceRef
    /// The row as the list draws it (a workspace with linked worktrees: its group's row, which moves as one).
    public var row: HomeRow
    /// It has a drag handle: its runtime can move it now, and its section has another row.
    public var movable: Bool
    public var id: String { row.id }
}

/// Reorder in a workspace row's menu on the iPhone's Home: the list in the system's edit state, its
/// workspaces in the sections they move among, each with a drag handle; a drop sends one
/// `workspace.move` (`AppModel.moveWorkspace(_:before:)`). Done, leaving the list and the app going to the
/// background end it (`PhoneNavigation.reordering`).
@MainActor public enum HomeReorder {
    /// The lists with Reorder: those that show workspaces in their order, All, Machines and Projects. Needs you
    /// lists agents, and a Workspace Group its members by machine.
    public static func offers(on tab: HomeTab) -> Bool { tab == .all || tab == .machines || tab == .projects }

    /// Reorder in `ref`'s menu: hidden where it does not move (a linked worktree moves with its main
    /// workspace; a runtime without `workspace.move`), disabled with the reason while it cannot move now
    /// (its machine offline, a command on it under way) or when no other workspace moves beside it.
    public static func availability(_ ref: WorkspaceRef, model: AppModel) -> Availability {
        let a = model.canMoveWorkspace(ref)
        guard a.isEnabled else { return a }
        return model.siblings(ref).count > 1 ? .enabled : .disabled(PL10n.t("home.reorder.alone"))
    }

    /// A tab's sections in its edit state, in the list's order: each machine's own workspaces, then the
    /// groups under it (Home); on Projects each project's machines; on All the Projects sections, then the Machines ones.
    public static func sets(_ tab: HomeTab, model: AppModel) -> [HomeReorderSet] {
        switch tab {
        case .all: projects(model: model) + machines(model: model)
        case .machines: machines(model: model)
        case .projects: projects(model: model)
        case .needsYou, .groups: []
        }
    }

    static func machines(model: AppModel) -> [HomeReorderSet] {
        var out: [HomeReorderSet] = []
        for m in model.sidebar.tree.machines where m.kind == .machine {
            let runtimes = m.machineId.flatMap { model.catalog.catalog($0)?.runtimes } ?? []
            // A machine with more than one runtime: one section per runtime, named as the list names it.
            let groups = SidebarGrouping.groups(of: m, runtimes: runtimes)
            let parts: [(id: String, header: String?, rows: [SidebarRow])] =
                groups.isEmpty ? [(m.id, nil, m.children)] : groups.map { ($0.id, $0.header, $0.rows) }
            var under: [HomeReorderSet] = []
            for p in parts {
                let runtime = model.preferences.shownRuntime(p.header)
                out += sets(p.rows, id: p.id, label: RuntimeLabel(machine: m.title, runtime: runtime),
                            runtimes: runtimes, model: model)
                // A group in one runtime's section (each runtime has its own Home) names that runtime too.
                for g in p.rows where g.kind != .workspace {
                    under += sets(g.children, id: g.id, label: RuntimeLabel(machine: m.title, runtime: runtime, after: g.title),
                                  runtimes: runtimes, model: model)
                }
            }
            out += under
        }
        return out
    }

    static func projects(model: AppModel) -> [HomeReorderSet] {
        var out: [HomeReorderSet] = []
        for p in model.sidebar.tree.sharedProjects {
            for m in p.children where m.kind == .machine {
                let runtimes = m.machineId.flatMap { model.catalog.catalog($0)?.runtimes } ?? []
                out += sets(m.children, id: m.id, label: RuntimeLabel(machine: "\(p.title)\(RuntimeLabel.separator)\(m.title)"),
                            runtimes: runtimes, model: model)
            }
        }
        return out
    }

    /// The workspaces among `rows` (one parent's), one section per runtime; with more than one, each
    /// section's label names its runtime.
    static func sets(_ rows: [SidebarRow], id: String, label: RuntimeLabel, runtimes: [RuntimeInfo], model: AppModel) -> [HomeReorderSet] {
        var parts: [(runtime: String?, rows: [HomeReorderRow])] = []
        for r in rows where r.kind == .workspace && !r.linkedWorktree {
            guard let m = r.machineId, let w = r.workspaceId, var row = HomeModel.row(r, model: model) else { continue }
            row.children = []
            let entry = HomeReorderRow(ref: WorkspaceRef(machineId: m, workspaceId: w), row: row, movable: false)
            if let i = parts.firstIndex(where: { $0.runtime == r.runtimeId }) {
                parts[i].rows.append(entry)
            } else {
                parts.append((r.runtimeId, [entry]))
            }
        }
        let several = parts.count > 1
        return parts.map { part in
            let runtime = several ? model.preferences.shownRuntime(part.runtime.map { rt in runtimes.first { $0.id == rt }?.displayName ?? rt })
                : nil
            let rows = part.rows.map { r in
                var r = r
                r.movable = part.rows.count > 1 && !r.row.disabled && model.canMoveWorkspace(r.ref).isEnabled
                return r
            }
            var label = label
            if let runtime { label.runtime = [label.runtime, runtime].compactMap { $0 }.joined(separator: RuntimeLabel.separator) }
            return HomeReorderSet(id: several ? "\(id)#\(part.runtime ?? "")" : id, label: label, rows: rows)
        }
    }

    /// A drop in a section drawn as `rows` (List's `onMove`: the row at `source` dropped before the row at
    /// `destination`, both counted before the move): the workspace, the one it now goes before (nil: after
    /// the others, the end of its runtime's order) and the rows' order the list draws until the catalog brings
    /// it. Nil when nothing moves.
    public static func move(_ rows: [HomeReorderRow], from source: IndexSet, to destination: Int) -> Move? {
        guard let i = source.first, source.count == 1, rows.indices.contains(i), (0...rows.count).contains(destination),
              destination != i, destination != i + 1 else { return nil }
        var order = rows.map(\.id)
        let moved = order.remove(at: i)
        order.insert(moved, at: destination > i ? destination - 1 : destination)
        return Move(ref: rows[i].ref, before: destination < rows.count ? rows[destination].ref.workspaceId : nil, order: order)
    }

    public struct Move: Equatable, Sendable {
        /// The workspace dropped.
        public var ref: WorkspaceRef
        /// The workspace it goes before (`before_workspace_id`); nil: the end.
        public var before: String?
        /// The section's rows (`HomeReorderRow.id`) in their new order.
        public var order: [String]
    }

    /// A section's rows in the order `ids` (`TabOrderHold.shown`: a drop's order while it is held, else the
    /// catalog's).
    public static func rows(_ set: HomeReorderSet, in ids: [String]) -> [HomeReorderRow] {
        let byId = Dictionary(set.rows.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        let out = ids.compactMap { byId[$0] }
        return out.count == set.rows.count ? out : set.rows
    }
}
