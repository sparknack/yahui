import Foundation

/// What the sidebar's list shows (the filter row above it; docs/01-overview/01.08 › Mac sidebar).
/// Per window, saved with the window. The Mac and the iPad share it.
public enum SidebarFilter: Equatable, Hashable, Sendable, Codable {
    /// Projects (shared), Machines, Agents: the whole sidebar.
    case all
    /// All's sidebar with only the workspaces shown in the last 24 hours on any device
    /// (`AppModel.recentWorkspaces`), and the rows that lead to them.
    case recent
    /// Every agent waiting on the user, one section per project.
    case needsYou
    /// The Projects section alone.
    case projects
    /// The Machines section alone.
    case machines
    /// A Workspace Group's members (`SidebarGroupRow.id`).
    case group(String)

    /// The filter as the list applies it: a group that is not in the tree is All,
    /// and so is Projects while projects are not grouped (`projects` false:
    /// "Group matching projects across machines" off). The saved value is kept, so a
    /// group that comes back (a store's snapshot after a cold start, a group just
    /// created) or Projects switched back on is shown again.
    public func resolved(in tree: SidebarTree, projects: Bool = true) -> SidebarFilter {
        if case .group(let id) = self, tree.group(id) == nil { return .all }
        if self == .projects, !projects { return .all }
        return self
    }

    /// The saved form: `all`, `recent`, `needsYou`, `projects`, `machines`, `group:<id>`.
    public var key: String {
        switch self {
        case .all: "all"
        case .recent: "recent"
        case .needsYou: "needsYou"
        case .projects: "projects"
        case .machines: "machines"
        case .group(let id): "group:" + id
        }
    }

    /// The filter a saved key names; an unknown key is All.
    public init(key: String) {
        switch key {
        case "recent": self = .recent
        case "needsYou": self = .needsYou
        case "projects": self = .projects
        case "machines": self = .machines
        default: self = key.hasPrefix("group:") ? .group(String(key.dropFirst(6))) : .all
        }
    }

    public init(from decoder: any Decoder) throws {
        self.init(key: try decoder.singleValueContainer().decode(String.self))
    }

    public func encode(to encoder: any Encoder) throws {
        var c = encoder.singleValueContainer()
        try c.encode(key)
    }
}
