import AppState
import CoreGraphics
import Observation
import SwiftUI

/// The header drag of one pane grid: the preview while dragging, the
/// command on drop (no optimistic change: the catalog moves the pane).
@MainActor @Observable final class PaneDragHandler {
    struct Preview: Equatable {
        var drop: PaneDrop
        /// In the grid's coordinates.
        var rect: CGRect
    }

    private(set) var dragging: String?
    private(set) var preview: Preview?
    /// Plate rectangles in the grid's coordinates (set by the grid).
    @ObservationIgnored var plates: [String: CGRect] = [:]
    @ObservationIgnored var gridFrame: CGRect = .zero
    @ObservationIgnored var tab: TabInfo?
    @ObservationIgnored weak var model: AppModel?

    func changed(_ paneId: String, _ global: CGPoint) {
        if dragging != paneId { dragging = paneId }
        let p = target(paneId, global)
        if p != preview { preview = p }
    }

    func ended(_ paneId: String, _ global: CGPoint) {
        let p = target(paneId, global)
        dragging = nil
        preview = nil
        guard let p, let model, let machine = model.window.selectedWorkspace?.machineId, let tab else { return }
        Task {
            switch p.drop {
            case .swap(let other): await model.swapPane(machine, paneId, with: other)
            case let .beside(other, direction): await model.movePane(machine, paneId, to: .beside(tabId: tab.id, paneId: other, direction: direction))
            case .tab(let t): await model.movePane(machine, paneId, to: .tab(t))
            }
        }
    }

    func cancel() {
        dragging = nil
        preview = nil
    }

    private func target(_ paneId: String, _ global: CGPoint) -> Preview? {
        guard let model, let machine = model.window.selectedWorkspace?.machineId else { return nil }
        // A tab capsule (their frames are recorded in window coordinates).
        for (key, frame) in DebugFrames.shared.frames where key.hasPrefix("tab:") && frame.contains(global) {
            let id = String(key.dropFirst(4))
            guard id != tab?.id, model.canMovePane(machine, paneId).isEnabled else { return nil }
            return Preview(drop: .tab(id), rect: frame.offsetBy(dx: -gridFrame.minX, dy: -gridFrame.minY))
        }
        let local = CGPoint(x: global.x - gridFrame.minX, y: global.y - gridFrame.minY)
        guard let hit = plates.first(where: { $0.key != paneId && $0.value.contains(local) }) else { return nil }
        let id = hit.key, r = hit.value
        let drop = PaneDrop.zone(x: (local.x - r.minX) / max(1, r.width), y: (local.y - r.minY) / max(1, r.height), plate: id)
        switch drop {
        case .swap:
            guard model.canSwapPane(machine, paneId).isEnabled else { return nil }
            return Preview(drop: drop, rect: r)
        case .beside(_, let d):
            guard model.canMovePane(machine, paneId).isEnabled else { return nil }
            let half: CGRect = switch d {
            case .left: CGRect(x: r.minX, y: r.minY, width: r.width / 2, height: r.height)
            case .right: CGRect(x: r.midX, y: r.minY, width: r.width / 2, height: r.height)
            case .up: CGRect(x: r.minX, y: r.minY, width: r.width, height: r.height / 2)
            case .down: CGRect(x: r.minX, y: r.midY, width: r.width, height: r.height / 2)
            }
            return Preview(drop: drop, rect: half)
        case .tab:
            return nil
        }
    }
}
