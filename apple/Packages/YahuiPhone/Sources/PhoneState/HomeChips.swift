import AppState
import Foundation

/// One chip of the iPad sidebar's filter row (under the search field): the Mac sidebar's filters, in its order and
/// meaning, on Home's lists: All, Recent and Needs you (the Needs you tab and what it lists, `NeedsList`), Projects,
/// Machines, a Workspace Group (the Groups tab on that group).
public enum HomeChip: Hashable, Sendable, Identifiable {
    case all, recent, needsYou, projects, machines
    case group(String)

    public var id: String {
        switch self {
        case .all: "all"
        case .recent: "recent"
        case .needsYou: "needsYou"
        case .projects: "projects"
        case .machines: "machines"
        case .group(let id): "group:\(id)"
        }
    }
}

extension PhoneNavigation {
    /// The chips in order: All, Recent, Needs you, Projects (only while projects are grouped across machines),
    /// Machines, then one per group in the projection's order (`groups`: their ids). The touch app has no flow that
    /// makes a group, so there is no "+".
    public static func chips(grouped: Bool, groups: [String]) -> [HomeChip] {
        [.all, .recent, .needsYou] + (grouped ? [.projects] : []) + [.machines] + groups.map { .group($0) }
    }

    /// The chip of what the sidebar lists (`sidebarTab`): Needs you's tab is Recent's chip while it lists Recent; the
    /// Groups tab is the chip of the group it shows (`group`: `HomeModel.chosenGroup`'s id).
    public func chip(grouped: Bool, groups: [String], group: String?) -> HomeChip {
        switch sidebarTab(grouped: grouped, groups: groups) {
        case .all: .all
        case .needsYou: needs == .recent ? .recent : .needsYou
        case .projects: .projects
        case .machines: .machines
        case .groups: .group(group ?? groups.first ?? "")
        }
    }

    /// A chip tapped: the sidebar lists it (Recent and Needs you through the Needs you tab's choice, a group through
    /// the Groups tab's), the tab columns down.
    public func choose(_ chip: HomeChip) {
        groupPickerOpen = false
        needsPickerOpen = false
        switch chip {
        case .all: tab = .all
        case .recent: chooseNeeds(.recent)
        case .needsYou: chooseNeeds(.needsYou)
        case .projects: tab = .projects
        case .machines: tab = .machines
        case .group(let id): chooseGroup(id)
        }
    }
}
