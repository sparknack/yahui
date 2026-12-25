#if os(iOS) && DEBUG
import AppState
import Foundation

/// The demo fleet's search (DemoClient, `YAHUI_UITEST_DEMO`), made the way the library makes it for the parts the
/// UI tests read (rules of `yahui_client::search`): items (1) projects on several machines, machines, workspaces,
/// tabs, panes and agents (an agent and its pane one item), groups last; paths (2); every word found, case and
/// diacritics ignored, in some segment and one at least in the item's own (4); the item's own matches first, at its
/// start before elsewhere, then the tree's order (5, without the times); the matched ranges in UTF-16 units, and an
/// agent's name brought along as the extra when a word was found only there (6). All names are the demo's.
enum DemoSearch {
    private struct Item {
        var kind: SearchKind
        /// Each segment's text and its hidden field (the extra it may bring).
        var segments: [(role: SearchKind, text: String, hidden: String?)]
        var markKind: String? = nil
        var target: SearchTarget
    }

    static func hits(_ query: String, machines: [MachineInfo], catalogs: [String: CatalogSnapshot], tree: SidebarTree,
                     limit: Int?) -> [SearchHit] {
        let words = query.split(whereSeparator: \.isWhitespace).map(String.init)
        guard !words.isEmpty else { return [] }
        let found = items(machines: machines, catalogs: catalogs, tree: tree).enumerated().compactMap { n, i in
            matched(i, words).map { (rank: $0.rank, n: n, hit: $0.hit) }
        }
        let sorted = found.sorted { ($0.rank, $0.n) < ($1.rank, $1.n) }.map(\.hit)
        return limit.map { Array(sorted.prefix($0)) } ?? sorted
    }

    private static func items(machines: [MachineInfo], catalogs: [String: CatalogSnapshot], tree: SidebarTree) -> [Item] {
        var out: [Item] = tree.sharedProjects.map {
            Item(kind: .project, segments: [(.project, $0.title, nil)], target: SearchTarget(rowId: $0.id))
        }
        let rows = (tree.sharedProjects + tree.machines).flatMap(\.flattened)
        for row in tree.machines where row.kind == .machine {
            guard let m = row.machineId, let c = catalogs[m] else { continue }
            let name = machines.first { $0.id == m }?.label ?? row.title
            out.append(Item(kind: .machine, segments: [(.machine, name, nil)], target: SearchTarget(machineId: m, rowId: row.id)))
            for w in c.workspaces {
                let wrow = rows.first { $0.machineId == m && $0.workspaceId == w.id }?.id
                let ws = [(role: SearchKind.machine, text: name, hidden: String?.none), (.workspace, w.label, nil)]
                out.append(Item(kind: .workspace, segments: ws, target: SearchTarget(machineId: m, workspaceId: w.id, rowId: wrow)))
                for t in c.tabs where t.workspaceId == w.id {
                    let ts = ws + [(.tab, t.label, nil)]
                    out.append(Item(kind: .tab, segments: ts, target: SearchTarget(machineId: m, workspaceId: w.id, tabId: t.id, rowId: wrow)))
                    for p in c.panes where p.tabId == t.id {
                        let term = p.terminalId.flatMap { c.terminal($0) }
                        let agent = term?.agentKind.map { term?.agentName ?? ChatSession.displayName($0) }
                        let own = p.title ?? agent ?? term?.label ?? "Shell"
                        out.append(Item(kind: agent == nil ? .pane : .agent, segments: ts + [(agent == nil ? .pane : .agent, own, agent)],
                                        markKind: term?.agentKind,
                                        target: SearchTarget(machineId: m, workspaceId: w.id, tabId: t.id, paneId: p.id,
                                                             terminalId: term?.id, rowId: wrow)))
                    }
                }
            }
        }
        out += tree.groups.map {
            Item(kind: .group, segments: [(.group, $0.name, nil)], target: SearchTarget(machineId: $0.storeMachineId, rowId: $0.id))
        }
        return out
    }

    /// The hit, and its rank (where the best word was found in the item's own segment: at its start 0, elsewhere 1,
    /// only in its hidden field 2), when every word is found and one at least in the own segment.
    private static func matched(_ item: Item, _ words: [String]) -> (rank: Int, hit: SearchHit)? {
        var segs = item.segments.map { SearchSegment(role: $0.role, text: $0.text) }
        var extras = [SearchExtra?](repeating: nil, count: segs.count)
        var rank = Int.max
        let last = segs.count - 1
        for word in words {
            var any = false
            for (i, s) in item.segments.enumerated() {
                if let r = range(of: word, in: s.text) {
                    segs[i].matched.append(r)
                    any = true
                    if i == last { rank = min(rank, r.start == 0 ? 0 : 1) }
                } else if let h = s.hidden, let r = range(of: word, in: h) {
                    extras[i] = SearchExtra(text: h, matched: (extras[i]?.matched ?? []) + [r])
                    any = true
                    if i == last { rank = min(rank, 2) }
                }
            }
            guard any else { return nil }
        }
        guard rank != Int.max else { return nil }
        for i in segs.indices {
            segs[i].matched.sort { $0.start < $1.start }
            segs[i].extra = extras[i]
        }
        return (rank, SearchHit(kind: item.kind, segments: segs, markKind: item.markKind, target: item.target))
    }

    private static func range(of word: String, in text: String) -> SearchRange? {
        let r = (text as NSString).range(of: word, options: [.caseInsensitive, .diacriticInsensitive])
        return r.location == NSNotFound ? nil : SearchRange(start: r.location, length: r.length)
    }
}
#endif
