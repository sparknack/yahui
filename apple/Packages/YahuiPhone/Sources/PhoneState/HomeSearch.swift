import AppState
import Foundation

/// What a Home list shows: the tab's own sections, or, with text in Home's one search field, the hits of the search
/// over everything (`AppModel.search`), the same on every tab.
public enum HomeContent: Equatable, Sendable {
    case sections([HomeSection])
    case hits([SearchHit])

    /// Whether the field's text searches: anything but white space.
    public static func searches(_ text: String) -> Bool { !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
}

/// Where opening a hit on the touch home leads (pure; tested): a workspace, a tab, a pane (a terminal, an agent) open
/// the workspace's panes as the home's own rows do; a terminal in no pane opens in the peek as its home row does; a
/// machine, a project, a group show their tab's list at them.
public enum HomeHitOpening: Equatable, Sendable {
    case workspace(WorkspaceRef)
    case tab(WorkspaceRef, tabId: String)
    case pane(PaneLocation)
    case peek(TerminalPeek)
    /// The Machines tab at the machine's section (its machine id).
    case machine(String)
    /// The Projects tab at the project's row.
    case project(String)
    /// The Groups tab on the group (`SidebarGroupRow.id`).
    case group(String)

    public init?(_ hit: SearchHit) {
        guard let o = SearchOpening(hit) else { return nil }
        switch o {
        case .workspace(let ref): self = .workspace(ref)
        case .tab(let ref, let tabId): self = .tab(ref, tabId: tabId)
        case .pane(let l): self = .pane(l)
        case .peek(let p): self = .peek(p)
        case .group(let id): self = .group(id)
        case .row(let id):
            if hit.kind == .machine {
                guard let m = hit.target.machineId else { return nil }
                self = .machine(m)
            } else {
                self = .project(id)
            }
        }
    }

    /// The workspace whose panes it shows; nil when it shows a list or the peek.
    public var workspace: WorkspaceRef? {
        switch self {
        case .workspace(let ref), .tab(let ref, _): ref
        case .pane(let l): WorkspaceRef(machineId: l.machineId, workspaceId: l.workspaceId)
        case .peek, .machine, .project, .group: nil
        }
    }
}

/// A place a Home list scrolls to once: a machine's first section, a row.
public enum HomeReveal: Equatable, Sendable {
    case machine(String)
    case row(String)
}

/// A key of a hardware keyboard pressed in Home's search field.
public enum HomeSearchKey: Sendable {
    case up, down, open, cancel
}

extension PhoneNavigation {
    /// Opens a hit picked in a Home list. A workspace, tab or pane: its tab and pane chosen in the window state (as a
    /// Needs-you row chooses its agent's), its panes pushed on the shown tab's stack (`opensPanes`; the iPad's window
    /// opens them itself, `AppModel.open`); the text stays, so Back shows the hits again. A terminal in no pane: the
    /// peek, unless it has just ended or been placed. A machine, a project, a group: its tab's list, the text cleared
    /// so that list shows, scrolled to it (a project opened in place).
    @discardableResult
    public func open(_ hit: SearchHit, model: AppModel, opensPanes: Bool = true) -> HomeHitOpening? {
        guard let o = HomeHitOpening(hit) else { return nil }
        switch o {
        case .workspace(let ref):
            if opensPanes { openWorkspace(ref) }
        case .tab(let ref, let tabId):
            guard opensPanes else { break }
            model.window.selectTab(tabId, in: ref.workspaceId)
            openWorkspace(ref)
        case .pane(let l):
            guard opensPanes else { break }
            model.window.selectTab(l.tabId, in: l.workspaceId)
            model.window.focusPane(l.paneId, in: l.tabId)
            openWorkspace(WorkspaceRef(machineId: l.machineId, workspaceId: l.workspaceId))
        case .peek(let p):
            if model.canPeek(terminalId: p.terminalId, machineId: p.machineId) { model.showPeek(terminalId: p.terminalId, machineId: p.machineId) }
        case .machine(let m):
            showList(.machines, reveal: .machine(m))
        case .project(let id):
            setExpanded(id, true)
            showList(showsProjectsTab(grouped: model.preferences.groupProjects) ? .projects : .machines, reveal: .row(id))
        case .group(let id):
            search = ""
            chooseGroup(id)
        }
        return o
    }

    /// A tab's own list on top, the text cleared, scrolled to `reveal`.
    private func showList(_ t: HomeTab, reveal r: HomeReveal) {
        search = ""
        closePopups()
        groupPickerOpen = false
        needsPickerOpen = false
        tab = t
        setPath([], for: t)
        reveal = r
    }

    /// The list scrolled to `reveal`: it is used up.
    public func revealed() { reveal = nil }

    /// A hardware keyboard's key in the search field over the hits `ids` (the ones listed). ↓ ↑ move the highlight,
    /// stopping at the ends, from the one drawn highlighted (the first while none was moved to, so the first ↓ takes the
    /// second); Return opens the highlighted hit, the first when none is; Esc clears the text, and with none leaves the
    /// field. `taken`: the field does not get the key.
    public func searchKey(_ key: HomeSearchKey, ids: [String]) -> (taken: Bool, open: String?) {
        let searching = HomeContent.searches(search)
        switch key {
        case .down, .up:
            guard searching else { return (false, nil) }
            searchHighlight = SearchHighlight.step(ids, from: SearchHighlight.resolved(ids, searchHighlight), by: key == .down ? 1 : -1)
            return (true, nil)
        case .open:
            guard searching else { return (false, nil) }
            return (true, SearchHighlight.resolved(ids, searchHighlight))
        case .cancel:
            if search.isEmpty { searchFocused = false } else { search = "" }
            return (true, nil)
        }
    }
}
