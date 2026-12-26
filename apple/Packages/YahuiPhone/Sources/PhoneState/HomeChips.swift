import AppState
import Foundation

/// One chip of the iPad sidebar's filter row (under the search field): the Mac sidebar's filters, in its order and
/// meaning, on Home's lists: All, Recent, Needs you, a Workspace Group (the Groups tab on that group; none while
/// Workspace Groups are not offered).
public enum HomeChip: Hashable, Sendable, Identifiable {
    case all, recent, needsYou
    case group(String)

    public var id: String {
        switch self {
        case .all: "all"
        case .recent: "recent"
        case .needsYou: "needsYou"
        case .group(let id): "group:\(id)"
        }
    }
}

extension PhoneNavigation {
    /// The chips in order: All, Recent, Needs you, then one per group in the projection's order (`groups`: their
    /// ids). The touch app has no flow that makes a group, so there is no "+".
    public static func chips(groups: [String]) -> [HomeChip] {
        [.all, .recent, .needsYou] + groups.map { .group($0) }
    }

    /// The chip of what the sidebar lists (`sidebarTab`): the Groups tab is the chip of the group it shows (`group`:
    /// `HomeModel.chosenGroup`'s id).
    public func chip(groups: [String], group: String?) -> HomeChip {
        switch sidebarTab(groups: groups) {
        case .all: .all
        case .recent: .recent
        case .needsYou: .needsYou
        case .groups: .group(group ?? groups.first ?? "")
        }
    }

    /// A chip tapped: the sidebar lists it, its list on top (a group through the Groups tab), the tab column down.
    public func choose(_ chip: HomeChip) {
        switch chip {
        case .all: showList(.all)
        case .recent: showList(.recent)
        case .needsYou: showList(.needsYou)
        case .group(let id): chooseGroup(id)
        }
    }
}
