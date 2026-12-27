import AppState
import Foundation

// Paths written in this pane's messages (docs/01-overview/01.04-files.md, "Paths in messages"): asked about while
// their rows are drawn, links and tiles once the machine has said they exist.
extension ZeroKitChatController {
    /// A written path as its machine described it; nil: not verified (not found, no answer, not asked yet).
    func verifiedPath(_ link: String) -> CheckedPath? { verifiedPaths[link] }

    /// A written path is drawn and opened as a link: verified, and not a directory.
    func pathOpens(_ link: String) -> Bool { verifiedPaths[link].map { $0.kind != "dir" } ?? false }

    /// The pane's origin of `files.check` (as of `files.resolve`): its machine, workspace, terminal and conversation. A
    /// new origin forgets what was verified for the old one.
    private func syncPathContext() -> (workspaceId: String?, terminalId: String?) {
        let pane = model?.catalog.catalog(machineId)?.pane(paneId)
        let key = [machineId, pane?.workspaceId ?? "", pane?.terminalId ?? "", session?.conversationId ?? ""].joined(separator: "\n")
        if key != pathContext {
            pathContext = key
            verifiedPaths.removeAll()
            pathsAsked.removeAll()
        }
        return (pane?.workspaceId, pane?.terminalId)
    }

    /// `ZeroKitMessagePaths.links(of:)`, kept per entry and revision.
    func pathLinks(_ row: ZeroKitChatTimeline.DisplayRow) -> [String] {
        let key = "\(row.entry.id)\n\(row.entry.revision)"
        if let known = pathLinksCache[key] { return known }
        if pathLinksCache.count >= 4096 { pathLinksCache.removeAll(keepingCapacity: true) }
        let links = ZeroKitMessagePaths.links(of: row)
        pathLinksCache[key] = links
        return links
    }

    /// The rows a layout shows, each message with the tiles of its verified pictures and videos and its images of
    /// verified files drawn by their kind (`ZeroKitMessagePaths.withTiles`).
    func withPathTiles(_ rows: [ZeroKitChatTimeline.DisplayRow]) -> [ZeroKitChatTimeline.DisplayRow] {
        guard !verifiedPaths.isEmpty else { return rows }
        return rows.map { pathLinks($0).isEmpty ? $0 : ZeroKitMessagePaths.withTiles($0, verified: { self.verifiedPaths[$0] }) }
    }

    /// After a frame, with the message rows it drew: their paths not verified and not yet asked about while the row is
    /// shown go in one `files.check`; a row no longer drawn forgets what was asked for it, so a path not found is asked
    /// again when its message is shown again. What is found is kept and lays the conversation out again.
    func askShownPaths(_ rows: [ZeroKitChatTimeline.DisplayRow]) {
        let origin = syncPathContext()
        var shown: Set<String> = []
        var batch: [String] = []
        for row in rows {
            let links = pathLinks(row)
            guard !links.isEmpty else { continue }
            shown.insert(row.id)
            var asked = pathsAsked[row.id] ?? []
            for link in links where verifiedPaths[link] == nil && !asked.contains(link) {
                asked.insert(link)
                if !batch.contains(link) { batch.append(link) }
            }
            pathsAsked[row.id] = asked
        }
        if pathsAsked.keys.contains(where: { !shown.contains($0) }) { pathsAsked = pathsAsked.filter { shown.contains($0.key) } }
        guard !batch.isEmpty, let model, model.filesAPI != nil else { return }
        pathChecksSent += 1
        let context = pathContext, machine = machineId, conversation = session?.conversationId
        Task { @MainActor [weak self] in
            let found = (try? await model.withFiles(machineId: machine) {
                await $0.filesCheck(machineId: machine, links: batch, workspaceId: origin.workspaceId, terminalId: origin.terminalId,
                                    conversationId: conversation)
            }) ?? []
            guard let self, self.pathContext == context, !found.isEmpty else { return }
            for f in found { self.verifiedPaths[f.link] = f }
            self.notifyAsyncAssetResolved()
        }
    }

    /// A "+N" tile tapped: the first tile it hides, a picture in the viewer at it, a video as its link.
    func openHiddenPathTile(_ more: (mediaId: String?, link: String)) {
        if let mediaId = more.mediaId, onPresentMedia != nil || mediaAssetsByHitId[mediaId] != nil {
            openMediaModal(hitId: mediaId)
        } else {
            openLink(more.link)
        }
    }
}
