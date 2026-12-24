#if os(iOS)
import AppState
import DesignSystem
import UIKit

/// The chat's long-press menus on touch. A selection's edit menu (the system's, from the text interaction) gains the
/// chat's copy items after Copy (`ZeroKitChatController.touchCopyItems`): Copy as Plain Text, and Copy Message for
/// the message the selection starts in, as a still press on a message selects a word in it. A long press on a link
/// or an image shows its context menu instead, lifted out of the conversation as it is drawn: a link's items are
/// `LinkRules.menu`'s (as on the Mac), an image's Copy and Share (the share sheet saves to Photos).
extension ZeroKitTouchTextView: UIContextMenuInteractionDelegate {
    /// The region under `point` (this view's) whose long press shows a menu.
    func menuTarget(at point: CGPoint) -> (target: ZeroKitTouchMenuTarget, rect: CGRect)? {
        guard let chat, let hit = canvas?.lastScene?.hitTest(pointPt: canvasPoint(point)),
              let target = chat.touchMenuTarget(hitId: hit.id) else { return nil }
        return (target, hit.rectPt)
    }

    // MARK: The selection's edit menu

    func addCopyItems(to builder: any UIMenuBuilder) {
        guard let group = copyItemsGroup() else { return }
        if builder.menu(for: .standardEdit) != nil { builder.insertSibling(group, afterMenu: .standardEdit) }
        else { builder.insertChild(group, atStartOfMenu: .root) }
    }

    /// The chat's copy items for the selection, as one inline group (nil: none).
    func copyItemsGroup() -> UIMenu? {
        guard let chat, hasSelection else { return nil }
        let copyMarkdown = chat.model?.preferences.copyMarkdown ?? true
        let message = selectedMessage()
        let items = ZeroKitChatController.touchCopyItems(copyMarkdown: copyMarkdown, message: message)
        guard !items.isEmpty else { return nil }
        let actions = items.map { item in
            UIAction(title: item.title) { [weak self] _ in self?.copy(item, message: message, markdown: copyMarkdown) }
        }
        return UIMenu(options: .displayInline, children: actions)
    }

    /// The message the selection starts in (its region holds the selection's first rect), as Copy Message copies it.
    private func selectedMessage() -> (plain: String, markdown: String)? {
        guard let chat, let sel = chat.touchSelection, let first = chat.textRects(from: sel.start, to: sel.end).first,
              let regions = canvas?.lastScene?.hitRegions else { return nil }
        let p = CGPoint(x: first.rect.midX, y: first.rect.midY)
        guard let region = regions.last(where: { $0.id.hasPrefix("msg:") && $0.rectPt.contains(p) }) else { return nil }
        return chat.messageCopyBodies[region.id]
    }

    private func copy(_ item: ZeroKitTouchCopyItem, message: (plain: String, markdown: String)?, markdown: Bool) {
        guard let chat else { return }
        switch item {
        case .selectionPlain:
            chat.resolveTouchSelection()
            _ = chat.copySelectionAsPlainText()
        case .message:
            guard let message else { return }
            YahuiPasteboard.copy(markdown ? message.markdown : message.plain, html: ZeroKitRichCopy.html(fromMarkdown: message.markdown))
        case .messagePlain:
            guard let message else { return }
            YahuiPasteboard.copy(message.plain)
        }
        #if DEBUG
        lastCopied = UIPasteboard.general.string
        #endif
    }

    // MARK: A link's or an image's context menu

    func contextMenuInteraction(_ interaction: UIContextMenuInteraction,
                                configurationForMenuAtLocation location: CGPoint) -> UIContextMenuConfiguration? {
        guard let chat, !hasSelection, let (target, rect) = menuTarget(at: location) else { return nil }
        let id = NSValue(cgRect: rect)
        switch target {
        case .link(let raw):
            let link = chat.linkMenu(raw)
            return UIContextMenuConfiguration(identifier: id, previewProvider: nil) { [weak self] _ in self?.linkMenu(link) }
        case .image(let hitId):
            guard let asset = chat.mediaAssetsByHitId[hitId] else { return nil }
            let image = UIImage(cgImage: asset.cgImage, scale: CGFloat(asset.cgImage.width) / max(1, asset.pointSize.width), orientation: .up)
            let full = asset.rawData.flatMap { UIImage(data: $0) } ?? image
            return UIContextMenuConfiguration(identifier: id, previewProvider: { ZeroKitTouchImagePreview(image) }) { [weak self] _ in
                self?.imageMenu(full, rect: rect)
            }
        }
    }

    func contextMenuInteraction(_ interaction: UIContextMenuInteraction, configuration: UIContextMenuConfiguration,
                                highlightPreviewForItemWithIdentifier identifier: any NSCopying) -> UITargetedPreview? {
        preview(configuration)
    }

    func contextMenuInteraction(_ interaction: UIContextMenuInteraction, configuration: UIContextMenuConfiguration,
                                dismissalPreviewForItemWithIdentifier identifier: any NSCopying) -> UITargetedPreview? {
        preview(configuration)
    }

    /// The region as it is drawn on screen (a snapshot of it), lifted from where it is.
    private func preview(_ configuration: UIContextMenuConfiguration) -> UITargetedPreview? {
        guard let rect = (configuration.identifier as? NSValue)?.cgRectValue, let window else { return nil }
        let local = rect.offsetBy(dx: shift.dx, dy: shift.dy).insetBy(dx: -4, dy: -3)
        guard let snapshot = window.resizableSnapshotView(from: convert(local, to: window), afterScreenUpdates: false,
                                                          withCapInsets: .zero) else { return nil }
        let parameters = UIPreviewParameters()
        parameters.visiblePath = UIBezierPath(roundedRect: snapshot.bounds, cornerRadius: 8)
        return UITargetedPreview(view: snapshot, parameters: parameters,
                                 target: UIPreviewTarget(container: self, center: CGPoint(x: local.midX, y: local.midY)))
    }

    private func linkMenu(_ link: ZeroKitLinkMenu) -> UIMenu {
        var items: [UIMenuElement] = []
        for item in link.items {
            switch item {
            case .copyAddress:
                items.append(UIAction(title: item.title, image: UIImage(systemName: CopyIcon.symbol)) { [weak self] _ in
                    YahuiPasteboard.copy(link.address)
                    #if DEBUG
                    self?.lastCopied = UIPasteboard.general.string
                    #endif
                })
            case .openLink, .openFile, .openThroughForward:
                let symbol = item == .openLink ? "safari" : item == .openFile ? "doc" : "arrow.left.arrow.right"
                items.append(UIAction(title: item.title, image: UIImage(systemName: symbol)) { [weak chat] _ in chat?.openLink(link.raw) })
                // A file's Show Changes once its workspace's Changes are known to list it (asked as the menu opens).
                if item == .openFile {
                    items.append(UIDeferredMenuElement.uncached { [weak chat] done in
                        Task { @MainActor in
                            guard let chat, await chat.linkHasChanges(link.raw) else { return done([]) }
                            done([UIAction(title: "Show Changes", image: UIImage(systemName: "plus.forwardslash.minus")) { [weak chat] _ in
                                chat?.showChanges(link.raw)
                            }])
                        }
                    })
                }
            case .copyForwarded:
                items.append(UIAction(title: item.title, image: UIImage(systemName: CopyIcon.symbol)) { [weak chat] _ in
                    chat?.copyForwardedAddress(link.raw)
                })
            case .stopForwarding:
                items.append(UIAction(title: item.title, image: UIImage(systemName: "stop.circle")) { [weak chat] _ in
                    chat?.stopForwarding(link.forwardId)
                })
            }
        }
        return UIMenu(title: link.title, children: items)
    }

    private func imageMenu(_ image: UIImage, rect: CGRect) -> UIMenu {
        UIMenu(children: [
            UIAction(title: "Copy", image: UIImage(systemName: CopyIcon.symbol)) { [weak self] _ in
                UIPasteboard.general.image = image
                #if DEBUG
                self?.lastCopied = "image"
                #endif
            },
            UIAction(title: "Share", image: UIImage(systemName: "square.and.arrow.up")) { [weak self] _ in
                guard let self, let top = ZeroKitTouchShare.presenter(for: self) else { return }
                top.present(ZeroKitTouchShare.sheet(image, from: self, rect: rect.offsetBy(dx: self.shift.dx, dy: self.shift.dy)), animated: true)
            },
        ])
    }
}

/// An image's context menu preview: the whole image, as large as the screen allows.
final class ZeroKitTouchImagePreview: UIViewController {
    private let image: UIImage

    init(_ image: UIImage) {
        self.image = image
        super.init(nibName: nil, bundle: nil)
        let bounds = UIScreen.main.bounds.size
        let fit = min((bounds.width - 32) / max(1, image.size.width), bounds.height * 0.6 / max(1, image.size.height))
        preferredContentSize = CGSize(width: image.size.width * fit, height: image.size.height * fit)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    override func loadView() {
        let v = UIImageView(image: image)
        v.contentMode = .scaleAspectFit
        view = v
    }
}
#endif
