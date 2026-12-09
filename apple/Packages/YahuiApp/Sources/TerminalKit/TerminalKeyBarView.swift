#if os(iOS)
import UIKit

/// The terminal key bar above the software keyboard (design: Input ›
/// Terminal keys): one keyboard-coloured row, 48pt, whose keys scroll
/// sideways when they do not fit, with ••• and hide keyboard fixed at its
/// trailing end. ••• opens a grid of more keys (symbols, F1–F12,
/// navigation) above the row, in as many rows as the width needs; ••• again
/// closes it, and hiding the keyboard closes it too. What goes where is
/// `TerminalKeyBarLayout`; modifiers are sticky (`TerminalKeyBarState`).
/// With a hardware keyboard the row is esc and the fixed keys.
///
/// The grid is part of this accessory view, so opening it raises the
/// keyboard's top edge: the pane above gets less room and reports a smaller
/// size, as when the keyboard itself appears.
///
/// Every key gives a light haptic and goes through the surface's key path
/// (`sendBarKey`), so it is encoded exactly as a typed key. Arrows repeat
/// while held.
final class TerminalKeyBarView: UIInputView {
    private weak var surface: TerminalSurfaceView?
    private let scroll = KeyRowScrollView()
    private let stack = UIStackView()
    private let fixed = UIStackView()
    private let grid = UIStackView()
    private let haptic = UIImpactFeedbackGenerator(style: .light)
    private var layout: TerminalKeyBarLayout
    private var modButtons: [(TerminalKeys.Mods, UIButton)] = []
    private var moreButton: UIButton?
    private var repeatTimer: Timer?
    /// The bar's height: the row, and the grid when it is open (`intrinsicContentSize`).
    private var barHeight = CGFloat(TerminalKeyBarLayout.rowHeight)
    /// The width the grid was last built for.
    private var gridBuiltWidth: Double?
    var hardwareKeyboard: Bool {
        get { layout.hardwareKeyboard }
        set { if newValue != layout.hardwareKeyboard { layout.hardwareKeyboard = newValue; rebuild() } }
    }

    private var pad: Bool { traitCollection.userInterfaceIdiom == .pad }

    init(surface: TerminalSurfaceView) {
        self.surface = surface
        layout = TerminalKeyBarLayout(pad: UIDevice.current.userInterfaceIdiom == .pad)
        super.init(frame: CGRect(x: 0, y: 0, width: 320, height: TerminalKeyBarLayout.rowHeight), inputViewStyle: .keyboard)
        allowsSelfSizing = true
        // The keyboard's host sizes the bar by its intrinsic height. With a height constraint of its own the bar
        // stayed one row tall there (iOS 26.3): the grid was drawn under the row, behind the keyboard.
        autoresizingMask = .flexibleHeight
        accessibilityIdentifier = "terminal.keyBar"
        scroll.showsHorizontalScrollIndicator = false
        scroll.alwaysBounceHorizontal = false
        // The row is all buttons: a sideways drag that starts on a key
        // scrolls the row (UIScrollView keeps touches in controls otherwise).
        scroll.canCancelContentTouches = true
        scroll.delaysContentTouches = false
        scroll.accessibilityIdentifier = "terminal.keyRow"
        scroll.translatesAutoresizingMaskIntoConstraints = false
        stack.axis = .horizontal
        stack.alignment = .center
        stack.spacing = TerminalKeyBarLayout.spacing
        stack.translatesAutoresizingMaskIntoConstraints = false
        fixed.axis = .horizontal
        fixed.alignment = .center
        fixed.spacing = TerminalKeyBarLayout.spacing
        fixed.translatesAutoresizingMaskIntoConstraints = false
        grid.axis = .vertical
        grid.spacing = TerminalKeyBarLayout.spacing
        grid.translatesAutoresizingMaskIntoConstraints = false
        grid.accessibilityIdentifier = "terminal.moreKeys"
        addSubview(grid)
        addSubview(scroll)
        addSubview(fixed)
        scroll.addSubview(stack)
        let inset = TerminalKeyBarLayout.inset
        let keyHeight = layout.keyHeight
        let safe = safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            // The base row: the bottom 48 pt; the keys scroll, the fixed
            // keys stay at the trailing end (inside the safe area, so they
            // are reachable in landscape too).
            scroll.leadingAnchor.constraint(equalTo: safe.leadingAnchor),
            scroll.trailingAnchor.constraint(equalTo: fixed.leadingAnchor),
            scroll.bottomAnchor.constraint(equalTo: bottomAnchor),
            scroll.heightAnchor.constraint(equalToConstant: TerminalKeyBarLayout.rowHeight),
            fixed.trailingAnchor.constraint(equalTo: safe.trailingAnchor, constant: -inset),
            fixed.centerYAnchor.constraint(equalTo: scroll.centerYAnchor),
            stack.leadingAnchor.constraint(equalTo: scroll.contentLayoutGuide.leadingAnchor, constant: inset),
            stack.trailingAnchor.constraint(equalTo: scroll.contentLayoutGuide.trailingAnchor, constant: -inset),
            stack.centerYAnchor.constraint(equalTo: scroll.frameLayoutGuide.centerYAnchor),
            // Horizontal content only: the content height is the row's.
            scroll.contentLayoutGuide.heightAnchor.constraint(equalTo: scroll.frameLayoutGuide.heightAnchor),
            stack.heightAnchor.constraint(equalToConstant: keyHeight),
            // The grid: above the row, a gap above each of its rows.
            grid.leadingAnchor.constraint(equalTo: safe.leadingAnchor, constant: inset),
            grid.trailingAnchor.constraint(equalTo: safe.trailingAnchor, constant: -inset),
            grid.topAnchor.constraint(equalTo: topAnchor, constant: TerminalKeyBarLayout.spacing),
        ])
        rebuild()
        // A swipe down on the bar hides the keyboard too; the row's
        // sideways scrolling and the keys' taps are not this gesture.
        let swipe = UISwipeGestureRecognizer(target: self, action: #selector(swipedDown))
        swipe.direction = .down
        swipe.cancelsTouchesInView = true
        addGestureRecognizer(swipe)
        // A hardware keyboard: UIKit then shows only this accessory view, no
        // software keys; the visible keyboard frame says which (a connected
        // keyboard alone does not: the simulator always reports one).
        keyboardObserver = NotificationCenter.default.addObserver(forName: UIResponder.keyboardWillChangeFrameNotification,
                                                                  object: nil, queue: .main) { [weak self] n in
            guard let end = n.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect else { return }
            MainActor.assumeIsolated {
                guard let self, let screen = self.window?.screen ?? self.surface?.window?.screen else { return }
                let visible = end.intersection(screen.bounds).height
                if visible > 0 { self.hardwareKeyboard = visible < self.barHeight + 60 }
            }
        }
    }

    private var keyboardObserver: NSObjectProtocol?

    deinit { if let keyboardObserver { NotificationCenter.default.removeObserver(keyboardObserver) } }

    required init?(coder: NSCoder) { fatalError("not supported") }

    override var intrinsicContentSize: CGSize {
        CGSize(width: UIView.noIntrinsicMetric, height: barHeight)
    }

    /// The width the grid's columns are counted in: the bar inside the safe area.
    private var gridWidth: Double { Double(bounds.width - safeAreaInsets.left - safeAreaInsets.right) }

    override func layoutSubviews() {
        super.layoutSubviews()
        // A rotation or a new width: the grid's columns again.
        // Inside a layout pass: the new height takes effect in the next one.
        if layout.expanded, gridBuiltWidth != gridWidth { applyGrid(animated: false, layoutNow: false) }
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        // The keyboard went away (the hide key, a swipe, another responder):
        // it comes back with the grid closed.
        if window == nil, layout.expanded {
            layout.keyboardHidden()
            rebuild()
        }
    }

    private func rebuild() {
        layout.pad = pad
        stack.arrangedSubviews.forEach { $0.removeFromSuperview() }
        fixed.arrangedSubviews.forEach { $0.removeFromSuperview() }
        modButtons = []
        for item in layout.base { stack.addArrangedSubview(view(for: item)) }
        fixed.addArrangedSubview(separator())
        for f in TerminalKeyBarLayout.fixed { fixed.addArrangedSubview(view(for: f)) }
        applyGrid(animated: false)
        refresh(surface?.keyBar ?? TerminalKeyBarState())
    }

    /// Builds the grid for the current width and state, and sets the bar's
    /// height; animated (unless Reduce Motion) when ••• opened or closed it.
    private func applyGrid(animated: Bool, layoutNow: Bool = true) {
        let width = gridWidth
        gridBuiltWidth = width
        grid.arrangedSubviews.forEach { $0.removeFromSuperview() }
        let rows = layout.rows(width: width)
        let columns = layout.gridColumns(width: width)
        // One line per label, every grid label at the same size.
        let fontSize = rows.isEmpty ? TerminalKeyBarLayout.labelFontSize : layout.gridLabelFontSize(width: width) { title, size in
            Double(ceil((title as NSString).size(withAttributes: [.font: Self.keyFont(size)]).width))
        }
        for keys in rows {
            let row = UIStackView()
            row.axis = .horizontal
            row.distribution = .fillEqually
            row.spacing = TerminalKeyBarLayout.spacing
            for item in keys { row.addArrangedSubview(view(for: item, gridFontSize: fontSize)) }
            // A shorter last row keeps the grid's columns.
            for _ in keys.count..<columns { row.addArrangedSubview(UIView()) }
            grid.addArrangedSubview(row)
        }
        refresh(surface?.keyBar ?? TerminalKeyBarState())
        let height = CGFloat(layout.height(width: width))
        guard barHeight != height else { return }
        barHeight = height
        invalidateIntrinsicContentSize()
        guard layoutNow else { return }
        if animated, !UIAccessibility.isReduceMotionEnabled {
            grid.alpha = layout.expanded ? 0 : 1
            UIView.animate(withDuration: 0.25, delay: 0, options: [.curveEaseInOut, .beginFromCurrentState]) {
                self.grid.alpha = 1
                self.superview?.layoutIfNeeded()
            }
        } else {
            superview?.layoutIfNeeded()
        }
    }

    private func separator() -> UIView {
        let v = UIView()
        v.backgroundColor = UIColor.label.withAlphaComponent(0.18)
        v.widthAnchor.constraint(equalToConstant: 1).isActive = true
        v.heightAnchor.constraint(equalToConstant: 24).isActive = true
        return v
    }

    /// A key of the base row, or of the grid when `gridFontSize` is given
    /// (its label one line at that size, with the grid's narrower insets).
    private func view(for item: TerminalKeyBarLayout.Item, gridFontSize: Double? = nil) -> UIView {
        switch item {
        case .separator:
            return separator()
        case let .key(title, key, repeats):
            let b = keyButton(title, id: "key.\(key.name ?? key.character ?? title)", gridFontSize: gridFontSize)
            b.addAction(UIAction { [weak self] _ in self?.press(key) }, for: .touchUpInside)
            if repeats {
                b.addAction(UIAction { [weak self] _ in self?.startRepeat(key) }, for: .touchDown)
                for e: UIControl.Event in [.touchUpInside, .touchUpOutside, .touchCancel, .touchDragExit] {
                    b.addAction(UIAction { [weak self] _ in self?.stopRepeat() }, for: e)
                }
            }
            return b
        case let .mod(m):
            let b = keyButton(TerminalKeyBarState.symbol(m), id: "mod.\(m.rawValue)", modifier: true)
            b.addAction(UIAction { [weak self] _ in
                self?.haptic.impactOccurred()
                self?.surface?.tapBarModifier(m)
                if let s = self?.surface { self?.refresh(s.keyBar) }
            }, for: .touchUpInside)
            modButtons.append((m, b))
            return b
        }
    }

    private func view(for item: TerminalKeyBarLayout.Fixed) -> UIView {
        switch item {
        case .more:
            let b = keyButton("•••", id: "more")
            b.accessibilityLabel = "more keys"
            b.addAction(UIAction { [weak self] _ in
                guard let self else { return }
                self.haptic.impactOccurred()
                self.layout.toggleMore()
                self.applyGrid(animated: true)
            }, for: .touchUpInside)
            moreButton = b
            return b
        case .hideKeyboard:
            let b = keyButton("", id: "hideKeyboard")
            b.configuration?.title = nil
            b.configuration?.image = UIImage(systemName: "keyboard.chevron.compact.down",
                                             withConfiguration: UIImage.SymbolConfiguration(pointSize: 15, weight: .medium))
            b.accessibilityLabel = "hide keyboard"
            b.addAction(UIAction { [weak self] _ in self?.hideKeyboard() }, for: .touchUpInside)
            return b
        }
    }

    @objc private func swipedDown() { hideKeyboard() }

    private func hideKeyboard() {
        haptic.impactOccurred()
        _ = surface?.resignFirstResponder()
    }

    nonisolated static func keyFont(_ size: Double) -> UIFont { UIFont.systemFont(ofSize: size, weight: .medium) }

    private func keyButton(_ title: String, id: String, modifier: Bool = false, gridFontSize: Double? = nil) -> UIButton {
        var c = UIButton.Configuration.plain()
        c.title = title
        c.baseForegroundColor = .label
        let side = gridFontSize == nil ? 8 : TerminalKeyBarLayout.labelInset
        c.contentInsets = NSDirectionalEdgeInsets(top: 0, leading: side, bottom: 0, trailing: side)
        c.titleLineBreakMode = .byClipping
        let size = gridFontSize ?? (modifier ? 17 : 15)
        c.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { a in
            var a = a
            a.font = Self.keyFont(size)
            return a
        }
        c.background.backgroundColor = Self.keyFill
        c.background.cornerRadius = 8
        let b = UIButton(configuration: c)
        b.titleLabel?.numberOfLines = 1
        b.layer.shadowColor = UIColor.black.cgColor
        b.layer.shadowOpacity = 0.25
        b.layer.shadowOffset = CGSize(width: 0, height: 1)
        b.layer.shadowRadius = 0
        b.accessibilityIdentifier = "terminal.\(id)"
        b.widthAnchor.constraint(greaterThanOrEqualToConstant: layout.minKeyWidth).isActive = true
        b.heightAnchor.constraint(equalToConstant: layout.keyHeight).isActive = true
        return b
    }

    /// The design's link colour (the latched and locked fill).
    static let link = UIColor { $0.userInterfaceStyle == .dark
        ? UIColor(red: 0.04, green: 0.52, blue: 1, alpha: 1) : UIColor(red: 0, green: 0.48, blue: 1, alpha: 1) }

    /// Latched: link fill; locked: link fill and an underline. The glyph is
    /// always an attributed title with its own colour: a latched key keeps
    /// its glyph, white on the link fill. ••• has the link fill while the
    /// grid is open.
    func refresh(_ state: TerminalKeyBarState) {
        if let b = moreButton, var c = b.configuration {
            let open = layout.expanded
            c.background.backgroundColor = open ? Self.link : Self.keyFill
            c.baseForegroundColor = open ? .white : .label
            b.configuration = c
            b.accessibilityValue = open ? "open" : "closed"
        }
        for (m, b) in modButtons {
            guard var c = b.configuration else { continue }
            let hold = state.hold(m)
            c.background.backgroundColor = hold == .off ? Self.keyFill : Self.link
            let fg: UIColor = hold == .off ? .label : .white
            c.baseForegroundColor = fg
            var attrs = AttributeContainer([.font: UIFont.systemFont(ofSize: 17, weight: .medium), .foregroundColor: fg])
            if hold == .locked { attrs.merge(AttributeContainer([.underlineStyle: NSUnderlineStyle.thick.rawValue])) }
            c.attributedTitle = AttributedString(TerminalKeyBarState.symbol(m), attributes: attrs)
            // The transformer would set the font again; the title carries it.
            c.titleTextAttributesTransformer = nil
            b.configuration = c
            b.accessibilityLabel = TerminalKeyBarState.symbol(m)
            b.accessibilityValue = hold == .off ? "off" : (hold == .latched ? "latched" : "locked")
        }
    }

    static let keyFill = UIColor { $0.userInterfaceStyle == .dark ? UIColor(white: 0.42, alpha: 1) : .white }

    private func press(_ key: TerminalKeys.Key) {
        // A held arrow already repeated: its release sends nothing more.
        if repeated { repeated = false; return }
        haptic.impactOccurred()
        surface?.sendBarKey(key)
        if let s = surface { refresh(s.keyBar) }
    }

    private func startRepeat(_ key: TerminalKeys.Key) {
        stopRepeat()
        repeatTimer = Timer.scheduledTimer(withTimeInterval: 0.4, repeats: false) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                // Held: the key, then repeats every 0.08 s; the release sends nothing more.
                self.surface?.sendBarKey(key)
                self.repeatTimer = Timer.scheduledTimer(withTimeInterval: 0.08, repeats: true) { [weak self] _ in
                    MainActor.assumeIsolated { self?.surface?.sendBarKey(key, isRepeat: true) }
                }
                self.repeated = true
            }
        }
        repeated = false
    }

    private var repeated = false

    private func stopRepeat() {
        repeatTimer?.invalidate()
        repeatTimer = nil
    }
}
/// The key row's scroll view: a drag that starts on a key scrolls the row
/// (a plain scroll view never takes a touch from a control).
final class KeyRowScrollView: UIScrollView {
    override func touchesShouldCancel(in view: UIView) -> Bool { true }
}
#endif
