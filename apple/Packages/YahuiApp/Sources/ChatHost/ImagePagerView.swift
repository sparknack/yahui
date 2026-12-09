#if os(iOS)
import AppState
import UIKit

// The pane's image viewer on iPhone and iPad (the page's `openImages`): the
// pane's images side by side, a swipe or Previous / Next pages, each page
// zooms (pinch, double tap). A zoomed image pans under the finger; a drag
// pages only once it is at the zoomed image's edge or at its fitted size
// (the pages' scroll view and each page's zooming scroll view are nested, so
// the inner one takes the drag while it can still move). A drag down at the
// fitted size, or Close, ends it; the pane underneath was never touched, so
// it is where it was.

/// What a page's read gives.
enum PaneImageLoad: @unchecked Sendable {
    case image(UIImage)
    case failed(String)
}

@MainActor final class ImagePagerController: UIViewController, UIPageViewControllerDataSource, UIPageViewControllerDelegate {
    private(set) var pager: ImagePager
    private let load: @MainActor (PaneImage) async -> PaneImageLoad
    private let pages = UIPageViewController(transitionStyle: .scroll, navigationOrientation: .horizontal,
                                             options: [.interPageSpacing: 20])
    private let cache = NSCache<NSString, UIImage>()
    private var reads: [Int: Task<PaneImageLoad, Never>] = [:]
    private lazy var prev = UIBarButtonItem(image: UIImage(systemName: "chevron.left"), primaryAction: UIAction { [weak self] _ in self?.go(-1) })
    private lazy var nextItem = UIBarButtonItem(image: UIImage(systemName: "chevron.right"), primaryAction: UIAction { [weak self] _ in self?.go(1) })
    private lazy var share = UIBarButtonItem(systemItem: .action, primaryAction: UIAction { [weak self] _ in self?.shareCurrent() })
    private var chromeHidden = false
    /// A drag down at the fitted size closes the viewer.
    private let down = UIPanGestureRecognizer()

    init(pager: ImagePager, load: @escaping @MainActor (PaneImage) async -> PaneImageLoad) {
        self.pager = pager
        self.load = load
        super.init(nibName: nil, bundle: nil)
        cache.countLimit = 12
    }

    @available(*, unavailable) required init?(coder: NSCoder) { fatalError() }

    /// The viewer in its navigation controller, full screen.
    static func present(_ pager: ImagePager, from top: UIViewController, load: @escaping @MainActor (PaneImage) async -> PaneImageLoad) {
        let c = ImagePagerController(pager: pager, load: load)
        let nav = UINavigationController(rootViewController: c)
        nav.modalPresentationStyle = .fullScreen
        nav.modalTransitionStyle = .crossDissolve
        nav.isToolbarHidden = false
        nav.view.accessibilityIdentifier = "imageViewer"
        top.present(nav, animated: true)
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        addChild(pages)
        pages.view.frame = view.bounds
        pages.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(pages.view)
        pages.didMove(toParent: self)
        pages.dataSource = pager.showsControls ? self : nil
        pages.delegate = self
        pages.setViewControllers([page(pager.index)], direction: .forward, animated: false)

        let close = UIBarButtonItem(systemItem: .close, primaryAction: UIAction { [weak self] _ in self?.close() })
        close.accessibilityIdentifier = "imageViewer.close"
        navigationItem.leftBarButtonItem = close
        prev.accessibilityLabel = "Previous Image"; prev.accessibilityIdentifier = "imageViewer.prev"
        nextItem.accessibilityLabel = "Next Image"; nextItem.accessibilityIdentifier = "imageViewer.next"
        share.accessibilityIdentifier = "imageViewer.share"
        let flex = UIBarButtonItem.flexibleSpace()
        toolbarItems = pager.showsControls ? [prev, flex, share, flex, nextItem] : [flex, share, flex]

        let tap = UITapGestureRecognizer(target: self, action: #selector(toggleChrome))
        tap.delegate = self
        view.addGestureRecognizer(tap)
        down.addTarget(self, action: #selector(dragDown(_:)))
        down.delegate = self
        view.addGestureRecognizer(down)
        update()
    }

    override var prefersStatusBarHidden: Bool { chromeHidden }
    override var prefersHomeIndicatorAutoHidden: Bool { chromeHidden }

    private var reduceMotion: Bool { UIAccessibility.isReduceMotionEnabled }

    private func update() {
        navigationItem.title = pager.current.name
        navigationItem.subtitle = pager.position
        prev.isEnabled = pager.canGoBack
        nextItem.isEnabled = pager.canGoForward
        share.isEnabled = cache.object(forKey: key(pager.index)) != nil
    }

    private func key(_ i: Int) -> NSString { "\(i)" as NSString }

    private func page(_ i: Int) -> ImagePageController {
        let p = ImagePageController(index: i, image: pager.images[i])
        if let img = cache.object(forKey: key(i)) { p.show(.image(img)) } else {
            // One read per image at a time (the pages ask for a neighbour more than once).
            let task: Task<PaneImageLoad, Never>
            if let t = reads[i] { task = t } else {
                let load = self.load, x = pager.images[i]
                task = Task { await load(x) }
                reads[i] = task
            }
            Task { [weak self, weak p] in
                let r = await task.value
                guard let self else { return }
                self.reads[i] = nil
                if case .image(let img) = r { self.cache.setObject(img, forKey: self.key(i)) }
                p?.show(r)
                if i == self.pager.index { self.update() }
            }
        }
        return p
    }

    private func go(_ d: Int) {
        guard pager.step(d) else { return }
        pages.setViewControllers([page(pager.index)], direction: d > 0 ? .forward : .reverse, animated: !reduceMotion)
        update()
    }

    private func close() { dismiss(animated: !reduceMotion) }

    private func shareCurrent() {
        guard let img = cache.object(forKey: key(pager.index)) else { return }
        let vc = UIActivityViewController(activityItems: [img], applicationActivities: nil)
        vc.popoverPresentationController?.barButtonItem = share
        present(vc, animated: true)
    }

    @objc private func toggleChrome() {
        chromeHidden.toggle()
        let apply = {
            self.navigationController?.setNavigationBarHidden(self.chromeHidden, animated: false)
            self.navigationController?.setToolbarHidden(self.chromeHidden, animated: false)
            self.view.backgroundColor = self.chromeHidden ? .black : .systemBackground
            self.setNeedsStatusBarAppearanceUpdate()
            self.setNeedsUpdateOfHomeIndicatorAutoHidden()
        }
        if reduceMotion { apply() } else { UIView.animate(withDuration: 0.2, animations: apply) }
    }

    private var shown: ImagePageController? { pages.viewControllers?.first as? ImagePageController }

    @objc private func dragDown(_ g: UIPanGestureRecognizer) {
        let t = g.translation(in: view)
        guard let v = shown?.view else { return }
        switch g.state {
        case .changed:
            let dy = max(0, t.y)
            v.transform = CGAffineTransform(translationX: 0, y: dy)
            view.backgroundColor = (chromeHidden ? UIColor.black : .systemBackground).withAlphaComponent(max(0.3, 1 - dy / 400))
        case .ended, .cancelled:
            if g.state == .ended, ImagePager.closeEnds(translation: t.y, velocity: g.velocity(in: view).y) {
                close()
            } else {
                let back = { v.transform = .identity; self.view.backgroundColor = self.chromeHidden ? .black : .systemBackground }
                if reduceMotion { back() } else { UIView.animate(withDuration: 0.25, animations: back) }
            }
        default: break
        }
    }

    // MARK: Pages

    func pageViewController(_ pvc: UIPageViewController, viewControllerBefore vc: UIViewController) -> UIViewController? {
        guard let i = (vc as? ImagePageController)?.index, i > 0 else { return nil }
        return page(i - 1)
    }

    func pageViewController(_ pvc: UIPageViewController, viewControllerAfter vc: UIViewController) -> UIViewController? {
        guard let i = (vc as? ImagePageController)?.index, i < pager.images.count - 1 else { return nil }
        return page(i + 1)
    }

    func pageViewController(_ pvc: UIPageViewController, didFinishAnimating finished: Bool, previousViewControllers: [UIViewController],
                            transitionCompleted completed: Bool) {
        guard completed, let i = shown?.index else { return }
        pager.show(i)
        // The page left keeps no zoom when it is come back to.
        for p in previousViewControllers { (p as? ImagePageController)?.resetZoom() }
        update()
    }
}

extension ImagePagerController: UIGestureRecognizerDelegate {
    func gestureRecognizerShouldBegin(_ g: UIGestureRecognizer) -> Bool {
        guard g === down else { return true }
        let v = down.velocity(in: view)
        return ImagePager.closeBegins(zoomed: shown?.zoomed ?? false, dx: v.x, dy: v.y)
    }

    /// The pages' sideways drag waits until the drag down has said no (it does at once for a
    /// sideways or a zoomed drag); a single tap waits for a page's double tap.
    func gestureRecognizer(_ g: UIGestureRecognizer, shouldBeRequiredToFailBy other: UIGestureRecognizer) -> Bool {
        g === down && other.view is UIScrollView && other.view?.superview === pages.view
    }

    func gestureRecognizer(_ g: UIGestureRecognizer, shouldRequireFailureOf other: UIGestureRecognizer) -> Bool {
        g !== down && (other as? UITapGestureRecognizer)?.numberOfTapsRequired == 2
    }
}

/// One page: the image fitted, zoomable; a spinner while it is read; why, when it cannot be.
@MainActor final class ImagePageController: UIViewController {
    let index: Int
    private let item: PaneImage
    private let zoom = ZoomingImageView()
    private let spinner = UIActivityIndicatorView(style: .large)
    private let note = UILabel()

    init(index: Int, image: PaneImage) {
        self.index = index
        self.item = image
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable) required init?(coder: NSCoder) { fatalError() }

    var zoomed: Bool { zoom.zoomScale > zoom.minimumZoomScale + 0.001 }
    func resetZoom() { zoom.setZoomScale(zoom.minimumZoomScale, animated: false) }

    override func viewDidLoad() {
        super.viewDidLoad()
        zoom.frame = view.bounds
        zoom.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(zoom)
        spinner.translatesAutoresizingMaskIntoConstraints = false
        note.translatesAutoresizingMaskIntoConstraints = false
        note.textColor = .secondaryLabel
        note.font = .preferredFont(forTextStyle: .body)
        note.adjustsFontForContentSizeCategory = true
        note.textAlignment = .center
        note.numberOfLines = 0
        view.addSubview(spinner)
        view.addSubview(note)
        NSLayoutConstraint.activate([
            spinner.centerXAnchor.constraint(equalTo: view.centerXAnchor), spinner.centerYAnchor.constraint(equalTo: view.centerYAnchor),
            note.centerXAnchor.constraint(equalTo: view.centerXAnchor), note.centerYAnchor.constraint(equalTo: view.centerYAnchor),
            note.leadingAnchor.constraint(greaterThanOrEqualTo: view.layoutMarginsGuide.leadingAnchor),
        ])
        zoom.accessibilityLabel = item.name
        apply()
    }

    private var state: PaneImageLoad?

    func show(_ r: PaneImageLoad) {
        state = r
        if isViewLoaded { apply() }
    }

    private func apply() {
        switch state {
        case nil:
            spinner.startAnimating(); note.isHidden = true
        case .image(let img)?:
            spinner.stopAnimating(); note.isHidden = true
            zoom.image = img
        case .failed(let why)?:
            spinner.stopAnimating(); note.isHidden = false
            note.text = why
        }
    }
}

/// A scroll view that zooms its image: fitted and centred at its minimum scale, up to 4× the
/// image's own pixels (at least 3× the fit); a double tap zooms in at the tap, or back to the fit.
@MainActor final class ZoomingImageView: UIScrollView, UIScrollViewDelegate {
    private let imageView = UIImageView()
    private let doubleTap = UITapGestureRecognizer()

    var image: UIImage? {
        didSet {
            imageView.image = image
            imageView.frame = CGRect(origin: .zero, size: image?.size ?? .zero)
            contentSize = imageView.frame.size
            fit()
        }
    }

    override init(frame: CGRect) {
        super.init(frame: frame)
        delegate = self
        showsHorizontalScrollIndicator = false
        showsVerticalScrollIndicator = false
        decelerationRate = .fast
        contentInsetAdjustmentBehavior = .never
        imageView.isAccessibilityElement = false
        addSubview(imageView)
        isAccessibilityElement = true
        accessibilityTraits = .image
        doubleTap.numberOfTapsRequired = 2
        doubleTap.addTarget(self, action: #selector(zoomAtTap(_:)))
        addGestureRecognizer(doubleTap)
    }

    @available(*, unavailable) required init?(coder: NSCoder) { fatalError() }

    private var lastSize: CGSize = .zero
    override func layoutSubviews() {
        super.layoutSubviews()
        if bounds.size != lastSize { lastSize = bounds.size; fit() }
        center()
    }

    private func fit() {
        guard let s = image?.size, s.width > 0, s.height > 0, bounds.width > 0, bounds.height > 0 else { return }
        let f = min(1, bounds.width / s.width, bounds.height / s.height)
        minimumZoomScale = f
        maximumZoomScale = max(f * 3, 4 / max(1, image?.scale ?? 1))
        zoomScale = f
        center()
    }

    /// Smaller than the view: centred by insets (so a drag at the fitted size has nothing to move and pages).
    private func center() {
        let w = imageView.frame.width, h = imageView.frame.height
        contentInset = UIEdgeInsets(top: max(0, (bounds.height - h) / 2), left: max(0, (bounds.width - w) / 2),
                                    bottom: 0, right: 0)
    }

    func viewForZooming(in scrollView: UIScrollView) -> UIView? { imageView }
    func scrollViewDidZoom(_ scrollView: UIScrollView) { center() }

    @objc private func zoomAtTap(_ g: UITapGestureRecognizer) {
        let animated = !UIAccessibility.isReduceMotionEnabled
        if zoomScale > minimumZoomScale + 0.001 { setZoomScale(minimumZoomScale, animated: animated); return }
        let to = min(maximumZoomScale, max(minimumZoomScale * 2.5, 1 / max(1, image?.scale ?? 1)))
        let p = g.location(in: imageView)
        let w = bounds.width / to, h = bounds.height / to
        zoom(to: CGRect(x: p.x - w / 2, y: p.y - h / 2, width: w, height: h), animated: animated)
    }
}
#endif
