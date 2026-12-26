import Foundation

/// What the sidebar's list shows (the filter row above it; docs/01-overview/01.08 › Mac sidebar).
/// Per window, saved with the window. The Mac and the iPad share it.
public enum SidebarFilter: Equatable, Hashable, Sendable, Codable {
    /// Projects (shared, while "Group matching projects across machines" is on), Machines: the whole sidebar.
    case all
    /// All's sidebar with only the workspaces shown in the last 24 hours on any device
    /// (`AppModel.recentWorkspaces`), and the rows that lead to them.
    case recent
    /// Every agent waiting on the user, one section per project.
    case needsYou
    /// A Workspace Group's members (`SidebarGroupRow.id`).
    case group(String)

    /// The filter row's filters, in order (a group's are not in it: `SidebarFilterRow.buttons`).
    public static let row: [SidebarFilter] = [.all, .recent, .needsYou]

    /// The filter as the list applies it: a group that is not in the tree is All (with Workspace
    /// Groups not offered the tree has none: `SidebarStore.groupsOffered`). The saved value is kept,
    /// so a group that comes back (a store's snapshot after a cold start, a group just created) is
    /// shown again.
    public func resolved(in tree: SidebarTree) -> SidebarFilter {
        if case .group(let id) = self, tree.group(id) == nil { return .all }
        return self
    }

    /// The saved form: `all`, `recent`, `needsYou`, `group:<id>`.
    public var key: String {
        switch self {
        case .all: "all"
        case .recent: "recent"
        case .needsYou: "needsYou"
        case .group(let id): "group:" + id
        }
    }

    /// The filter a saved key names; an unknown key is All.
    public init(key: String) {
        switch key {
        case "recent": self = .recent
        case "needsYou": self = .needsYou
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
