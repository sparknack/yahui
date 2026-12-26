#if os(iOS)
import AppState
import DesignSystem
import SharedUI
import SwiftUI
import UniformTypeIdentifiers

/// A chat pane's message box on touch (the iPhone's pane, the iPad's chat plate): one glass box
/// under the page, the message on top and
/// under it "+", the model and effort capsule, the context ring, the tasks
/// button (how many run; its sheet lists every task) and Send.
/// The page above keeps the tray, the request cards, the `/` menu and its
/// hints; the box draws the page's `composerState` (why Send is off among it:
/// the tray's line, drawn here in its place) and hands every action back to
/// it (`ChatComposerLink`), so the send flow is the page's.
public struct ComposerBoxView: View {
    let app: AppModel
    let link: ChatComposerLink
    /// False for a neighbour page of the iPhone's tab pager: drawn, never focused.
    let interactive: Bool
    /// The pane is the focused one (always on the iPhone). Of several plates only the focused one's box holds
    /// the keyboard: a box whose plate loses the focus gives it up, and a focus request waits for the focus.
    let focusedPane: Bool
    /// The box's widest (a wide iPad plate): the page's text column (`ChatColumn.boxMaxWidth`), centred. Nil: the pane's width.
    let maxWidth: CGFloat?

    public init(app: AppModel, link: ChatComposerLink, interactive: Bool = true, focusedPane: Bool = true, maxWidth: CGFloat? = nil) {
        self.app = app; self.link = link; self.interactive = interactive; self.focusedPane = focusedPane
        self.maxWidth = maxWidth
    }

    @State private var model = ComposerBoxModel()
    /// Send anyway's question answered here (the page's state may still carry it for a moment).
    @State private var anywayAnswered = false
    /// Something is dragged over the box.
    @State private var dropTargeted = false
    /// The glass box's top in the window: the `/` list's room above it.
    @State private var glassTop: CGFloat = 0
    @FocusState private var focused: Bool
    /// When a focus request came while the pane was not the focused one: the focus moving to it in the same moment
    /// (`Shell.keyboardFollowsFocus`) may reach this view after the request, which is then taken.
    @State private var focusWaiting: Date?
    @Environment(\.theme) private var theme

    /// The box that draws its geometry and asks Send anyway: the shown pane's.
    private var active: Bool { interactive && focusedPane }

    private var box: ComposerBox { model.box }

    public var body: some View {
        // Show or Hide Composer, or an appearance rule: hidden, the conversation takes its place. A stack, not a group:
        // the modifiers below stay while nothing is drawn.
        VStack(spacing: 0) {
            if !link.isHidden { content }
        }
        .onChange(of: link.isHidden) { _, hidden in
            if hidden { focused = false; return }
            // Shown as its plate took the focus (`automaticallyHidden`): a focus request that came just before is
            // taken now.
            let waiting = focusWaiting.map { -$0.timeIntervalSinceNow < 0.5 } ?? false
            focusWaiting = nil
            if waiting, active { focused = true }
        }
        // The box follows its link while it is hidden too: its draft and state are there when it is shown.
        .onAppear { model.attach(link) }
        .onChange(of: ObjectIdentifier(link)) { model.attach(link) }
        .onChange(of: model.text) { model.edited() }
        // A request while the box is hidden waits for it to be shown.
        .onChange(of: model.focusTick) {
            if active, !link.isHidden { focused = true } else if interactive { focusWaiting = Date() }
        }
        .onChange(of: focused) { _, on in
            // Which chat holds the keyboard (KeyboardHandoff): the box is not inside the page's web view.
            if let key = link.paneKey { KeyboardHandoff.chatFocus(key, on) }
            // The keyboard put away closes the `/` list for the word typed.
            if on { link.focused() } else { link.dismissCommands() }
        }
    }

    /// The `/` list (`box.commands`: ZeroKit's composer gives it, the chat page draws its own) while the field holds
    /// the keyboard, its bottom over the box's top; under it, up to the window's top, a tap closes it (for the word
    /// typed) and does nothing else.
    @ViewBuilder private var commandList: some View {
        if active, focused, let c = box.commands {
            ZStack(alignment: .bottom) {
                Color.clear
                    .contentShape(Rectangle())
                    .padding(.horizontal, -20)
                    .onTapGesture { link.dismissCommands() }
                    .accessibilityHidden(true)
                CommandList(commands: c, room: glassTop - 120) { link.command($0) }
                    .padding(.bottom, 6)
            }
            // From the window's top down to the box's: the overlay starts at the box's top, so it is moved up by
            // its own height (an offset moves the drawing, the taps and the accessibility frame together).
            .frame(height: max(glassTop, 0), alignment: .bottom)
            .offset(y: -max(glassTop, 0))
        }
    }

    private var content: some View {
        VStack(alignment: .leading, spacing: 0) {
            if box.readOnly {
                HStack(spacing: 8) {
                    Image(systemName: "lock.fill").font(.footnote)
                    Text(box.reason)
                    Spacer(minLength: 0)
                    tasksButton
                }
                .foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                .padding(.horizontal, 16)
                .padding(.vertical, 6)
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("composer.readOnly")
            } else {
                if let s = box.status {
                    StatusLine(status: s, details: s.details.map(box.detailsText), act: link.act).padding(.horizontal, 16).padding(.top, 10)
                }
                if let h = box.hintLine { HintLine(hint: h, act: link.act).padding(.horizontal, 16).padding(.top, 10) }
                if let w = box.warning {
                    HintLine(hint: w, act: link.act, id: "composer.warning").padding(.horizontal, 16).padding(.top, 10)
                }
                if !link.files.isEmpty || box.attach.queued { files }
                field
                controls
            }
        }
        #if DEBUG
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { if active { ComposerGeometry.glass = $0 } }
        #endif
        // Its shadow reaches past the pane's bottom: the tab pager clips only its sides (PagerPages).
        .glassEffect(.regular, in: RoundedRectangle(cornerRadius: 26, style: .continuous))
        .onGeometryChange(for: CGFloat.self) { $0.frame(in: .global).minY } action: { glassTop = $0 }
        // The `/` list right above the box, over the conversation; it moves with the box (the keyboard).
        .overlay(alignment: .top) { commandList }
        // Files, images and text dropped on it (an iPad plate): as a drop on the page.
        .overlay {
            if dropTargeted {
                RoundedRectangle(cornerRadius: 26, style: .continuous).strokeBorder(theme.color(.link), lineWidth: 2)
                    .allowsHitTesting(false)
            }
        }
        .onDrop(of: [.item], isTargeted: $dropTargeted) { link.drop($0) }
        .frame(maxWidth: maxWidth ?? .infinity)
        .padding(.horizontal, ComposerMetrics.sideInset)
        .padding(.top, 4)
        .padding(.bottom, ComposerMetrics.bottomInset)
        #if DEBUG
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { if active { ComposerGeometry.box = $0 } }
        #endif
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(interactive ? "composer.box" : "composer.box.neighbour")
        .accessibilityHidden(!interactive)
        .sheet(isPresented: $model.sheet) { ModelSheet(model: model, link: link) }
        // Closed, the page under it is where it was: the sheet never touches the page's reading position.
        .sheet(isPresented: $model.tasksOpen) { TaskSheet(app: app, model: model, link: link) }
        // Send anyway (03.03 §9): asked once, the page's one sentence and the two answers. Answered, it is not put
        // again while the page's state still carries the question.
        .alert(box.anywayQuestion ?? "", isPresented: Binding(get: { active && box.anywayQuestion != nil && !anywayAnswered },
                                                              set: { _ in })) {
            Button("Send anyway") { anywayAnswered = true; link.act("anyway-go") }
                .accessibilityIdentifier("composer.anyway.go")
            Button("Cancel", role: .cancel) { anywayAnswered = true; link.act("anyway-cancel") }
                .accessibilityIdentifier("composer.anyway.cancel")
        }
        .onChange(of: box.anywayQuestion) { _, q in if q == nil { anywayAnswered = false } }
        // Another plate took the focus: the keyboard leaves this box unless that pane took it already. This plate
        // took it: a request that came just before is taken now.
        .onChange(of: focusedPane) { _, f in
            let waiting = focusWaiting.map { -$0.timeIntervalSinceNow < 0.5 } ?? false
            focusWaiting = nil
            if f {
                if waiting, interactive { focused = true }
                return
            }
            DispatchQueue.main.async { if !focusedPane, focused { focused = false } }
        }
        .onChange(of: model.contextOpen) { _, open in link.context(open) }
    }

    // MARK: - The message

    /// A neighbour page's box draws its field, "+", links and attachments as plain views, and the whole box is
    /// hidden from accessibility (XCUITest still lists it on iOS 26.3). Its field's height is a
    /// hidden field's with the same text (a Text is shorter): the page above keeps its size when the pager
    /// makes it a neighbour or the shown page again, so a drag does not lay it out again.
    @ViewBuilder private var fieldControl: some View {
        if interactive {
            textField(text: $model.text)
        } else {
            ZStack(alignment: .topLeading) {
                textField(text: .constant(model.text)).hidden()
                Text(verbatim: model.text.isEmpty ? box.placeholder : model.text)
                    .foregroundStyle(model.text.isEmpty ? Color.secondary : Color.primary)
            }
        }
    }

    private func textField(text: Binding<String>) -> some View {
        TextField(text: text, prompt: Text(box.placeholder).foregroundStyle(.secondary), axis: .vertical) {
            Text(L10n.t("composer.message"))
        }
    }

    private var field: some View {
        fieldControl
        .lineLimit(1...8)
        .font(.body)
        // On its way or its result unknown: read-only and dimmed.
        .opacity(box.locked ? 0.5 : 1)
        .focused($focused)
        .disabled(box.mode != "send" || box.asking)
        .accessibilityIdentifier("composer.field")
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 18)
        // The buttons' visible edge above the first line and above the buttons under the last one, at any
        // number of lines (one line: a full 44 pt target; the whole row takes the tap).
        .padding(.top, ComposerMetrics.fieldTop)
        .padding(.bottom, ComposerMetrics.fieldBottom)
        .background {
            Color.clear.contentShape(Rectangle())
                .onTapGesture { if interactive, box.mode == "send", !box.asking { focused = true } }
                .accessibilityHidden(true)
            NoStatusBarScroll().allowsHitTesting(false).accessibilityHidden(true)
        }
    }

    // MARK: - "+", the capsule, the links, the ring, Send

    private var controls: some View {
        HStack(spacing: 8) {
            if box.attach.can {
                if interactive {
                    Menu {
                        Button { link.attach("photos") } label: { Label(L10n.t("composer.photos"), systemImage: "photo.on.rectangle") }
                        Button { link.attach("files") } label: { Label(L10n.t("composer.files"), systemImage: "folder") }
                    } label: { addLabel }
                    .tint(.primary)
                    .accessibilityLabel(L10n.t("composer.attach"))
                    .accessibilityIdentifier("composer.add")
                } else {
                    addLabel
                }
            } else if box.attach.waits {
                // A ready agent whose conversation comes with the first message: "+" stands off in its place, so
                // the capsule does not move when the conversation binds.
                Button {} label: { addLabel.opacity(0.4) }
                    .tint(.primary)
                    .disabled(true)
                    .accessibilityLabel(L10n.t("composer.attach"))
                    .accessibilityHint(L10n.t("composer.attachAfterFirst"))
                    .accessibilityIdentifier("composer.add")
            }
            if let c = box.capsule { capsule(c) }
            links
            Spacer(minLength: 0)
            ContextRingSlot(app: app, link: link, model: model)
            tasksButton
            SendButton(control: box.control, text: theme.color(.text)) { link.send() }
        }
        .padding(.horizontal, 10)
        .padding(.bottom, ComposerMetrics.controlsBottom)
    }

    private var addLabel: some View {
        Image(systemName: "plus").font(.system(size: 19, weight: .regular))
            .foregroundStyle(.primary)
            .frame(width: 40, height: 40)
            .background(Circle().fill(Color(uiColor: .tertiarySystemFill)))
            // Drawn 40 pt, touched 44.
            .frame(width: 44, height: 44)
            .contentShape(Rectangle())
    }

    /// Right of the ring: how many tasks run; a tap opens the tasks sheet. None while no task runs.
    @ViewBuilder private var tasksButton: some View {
        if let n = box.tasksButton {
            TasksButton(running: n) { model.tasksOpen = true }
        }
    }

    private func capsule(_ c: ComposerBox.Capsule) -> some View {
        Button { model.sheet = true } label: {
            // The first of the capsule's forms that fits whole, else the last, cut (`Capsule.forms`): the model's
            // broad word gives way first, then the effort.
            HStack(spacing: 6) {
                if c.busy { ProgressView().controlSize(.mini) }
                ViewThatFits(in: .horizontal) {
                    ForEach(Array(c.forms.enumerated()), id: \.offset) { _, f in capsuleForm(f, whole: c.model) }
                }
            }
            .font(.body)
            .lineLimit(1)
            // Past the first accessibility size a line of it is taller than the capsule: the capsule keeps its
            // size, the large content viewer shows the values whole.
            .dynamicTypeSize(...DynamicTypeSize.accessibility1)
            .padding(.horizontal, 16)
            .frame(height: 40)
            .background(Capsule().fill(Color(uiColor: .tertiarySystemFill)))
            .overlay { if c.failed { Capsule().strokeBorder(theme.color(.danger), lineWidth: 1) } }
            // Drawn 40 pt, touched 44.
            .frame(height: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!c.enabled)
        .accessibilityLabel(c.spoken)
        .accessibilityHint(L10n.t("composer.selectModel"))
        .accessibilityShowsLargeContentViewer { Text(verbatim: c.spoken) }
        .accessibilityIdentifier("composer.models")
    }

    private func capsuleForm(_ f: ComposerBox.Capsule.Form, whole: ComposerBox.Capsule.Value?) -> some View {
        HStack(spacing: 6) {
            if let m = f.model {
                CapsuleValue(value: m).foregroundStyle(.primary)
                    #if DEBUG
                    .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { ComposerGeometry.capsuleModel.shown = $0 }
                    .background {
                        if let whole {
                            CapsuleValue(value: whole).fixedSize().hidden()
                                .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { ComposerGeometry.capsuleModel.whole = $0 }
                        }
                    }
                    #endif
            }
            if let e = f.effort { CapsuleValue(value: e).foregroundStyle(.secondary) }
        }
    }

    /// The session's links (its pull request): one is its label, several a menu.
    @ViewBuilder private var links: some View {
        let ls = box.links
        if ls.count == 1, let l = ls.first {
            Button { link.open(l.url) } label: {
                Text(l.label).font(.subheadline).lineLimit(1).frame(maxWidth: 110).padding(.horizontal, 10).frame(minHeight: 44)
            }
            .buttonStyle(.borderless)
            .accessibilityIdentifier("composer.link")
        } else if ls.count > 1 {
            let label = Text(L10n.t(ls.allSatisfy { $0.kind == "pull_request" } ? "composer.prs" : "composer.links", ls.count))
                .font(.subheadline).padding(.horizontal, 10).frame(minHeight: 44)
            if interactive {
                Menu {
                    ForEach(ls, id: \.url) { l in Button(l.label) { link.open(l.url) } }
                } label: { label }
                .accessibilityIdentifier("composer.link")
            } else {
                label.foregroundStyle(.tint)
            }
        }
    }

    // MARK: - Attachments

    @ViewBuilder private var files: some View {
        if interactive {
            ScrollView(.horizontal) { fileRow }
                .scrollIndicators(.hidden)
                .padding(.top, 10)
        } else {
            fileRow
                .fixedSize(horizontal: true, vertical: false)
                .frame(maxWidth: .infinity, alignment: .leading)
                .clipped()
                .padding(.top, 10)
        }
    }

    private var fileRow: some View {
        HStack(spacing: 8) {
            ForEach(link.files) { f in FileChip(file: f, locked: box.locked, remove: { link.removeFile(f.id) }, retry: { link.retryFile(f.id) }) }
            if box.attach.queued {
                HStack(spacing: 6) {
                    Text(L10n.t("composer.queued")).font(.footnote).foregroundStyle(.secondary)
                    Button(L10n.t("composer.cancel")) { link.cancelQueued() }.font(.footnote).frame(minHeight: 44)
                }
                .accessibilityIdentifier("composer.queued")
            }
        }
        .padding(.horizontal, 14)
    }
}

/// What the box draws, kept in step with the page's state (`ChatComposerLink`) outside SwiftUI's view
/// updates. A page that loads posts several states within one frame (its draft, then the commands and the
/// attachment policy as their answers come), and SwiftUI runs an `onChange` action at most once per frame:
/// with the box following `stateJSON` through `onChange`, the last of them was sometimes never drawn (the
/// capsule kept the raw model id, "+" did not come). The model watches the link itself and takes its
/// latest state after every change, in the turn of the change (`ChatComposerLink.watch`): a send's empty box is
/// drawn in the frame its bubble is.
@MainActor @Observable final class ComposerBoxModel {
    private(set) var box = ComposerBox.initial
    /// The field's text.
    var text = ""
    /// Counts the times the field is asked to take the keyboard.
    private(set) var focusTick = 0
    var sheet = false
    /// The tasks sheet is up. It stays up when the tasks go (the sub-agent being read stays).
    var tasksOpen = false
    /// The context ring's popover is shown (the page is told, so it reads the agent's breakdown).
    var contextOpen = false
    @ObservationIgnored private var sync = ComposerTextSync()
    @ObservationIgnored private weak var link: ChatComposerLink?
    /// The state and page load last taken.
    @ObservationIgnored private var taken: (json: String?, epoch: Int)?

    func attach(_ l: ChatComposerLink) {
        guard l !== link else { return }
        link?.unwatch(self)
        link = l
        sync = ComposerTextSync()
        taken = nil
        l.watch(self) { [weak self] in self?.refresh() }
        refresh()
    }

    private func refresh() {
        defer { noteField() }
        guard let l = link else { return }
        if l.focusPending { l.focusPending = false; focusTick += 1 }
        let json = l.stateJSON, epoch = l.epoch
        if let t = taken, t.json == json, t.epoch == epoch { return }
        taken = (json, epoch)
        guard let json, let s = ComposerBox.decode(json) else { box = .initial; sheet = false; contextOpen = false; return }
        box = s
        // A device that only views has no ring (the controls are not drawn); a ring no longer offered for want of
        // a reading or account usage closes its popover where it is drawn (`ContextRingSlot`).
        if s.readOnly { contextOpen = false }
        let t = sync.take(s, epoch: epoch)
        if let x = t.text, x != text { text = x }
        if t.focus && s.fieldEditable { focusTick += 1 }
        if s.readOnly || s.capsule == nil { sheet = false }
    }

    /// The field changed (typed, or the page's text put there): the page is told what is new; while the box
    /// takes no edits the field shows the page's text again. Run after the field has drawn the change, so
    /// putting the page's text back redraws it.
    func edited() {
        defer { noteField() }
        let e = sync.edit(text, state: box)
        if e.field != text { text = e.field }
        if let r = e.report { link?.input(r) }
    }

    /// The field's text as the box holds it now (the UI tests' reading of a send, `ComposerGeometry.fields`).
    private func noteField() {
        #if DEBUG
        if let key = link?.paneKey { ComposerGeometry.fields[key] = text }
        #endif
    }
}

#if DEBUG
/// Where the shown chat's message box was last laid out, in window points (the UI tests' debug bridge).
@MainActor public enum ComposerGeometry {
    public static var glass = CGRect.null
    public static var box = CGRect.null
    /// The text each box's field holds, by `machine/pane`.
    public static var fields: [String: String] = [:]
    /// The shown box's model value in the capsule: the width it is drawn and the width it takes whole.
    public static var capsuleModel: (shown: CGFloat, whole: CGFloat) = (0, 0)
}

/// Where each row of the tasks sheet was last laid out, by task id, in window points, its indentation outside it.
@MainActor public enum TaskSheetGeometry {
    public static var rows: [String: CGRect] = [:]
}
#endif

/// The line over the message: its own send's result, or a refused one, and what can be done.
private struct StatusLine: View {
    let status: ComposerBox.Status
    /// A refusal's Details (the shape of a screen not recognised, the agent's version), folded.
    let details: String?
    let act: (String) -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("\(Text(status.head).fontWeight(.semibold)) · \(status.words)")
                .font(.footnote)
                .foregroundStyle(status.bad ? theme.color(.danger) : theme.color(.attention))
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 16) {
                ForEach(status.acts, id: \.act) { a in
                    Button(a.label) { act(a.act) }
                        .font(.footnote.weight(.medium))
                        .frame(minHeight: 36)
                        .contentShape(Rectangle())
                        .accessibilityIdentifier("composer.act.\(a.act)")
                }
            }
            if let details {
                DisclosureGroup("Details") {
                    Text(details)
                        .font(.caption.monospaced())
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .accessibilityIdentifier("composer.status.details.text")
                }
                .font(.footnote)
                .accessibilityIdentifier("composer.status.details")
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("composer.status")
    }
}

/// The `/` list: a row per command matching the word typed (its name with the match marked, what it takes and what
/// it does, `terminal` or `new session` where that is what it does), or one line instead (loading, none listed, none
/// match). Rows of a full touch target; more than fit in its room scroll. A row puts its command in the box.
private struct CommandList: View {
    let commands: ComposerBox.Commands
    /// The height it may take (the room above the box, below the bars).
    let room: CGFloat
    let choose: (String) -> Void
    @Environment(\.theme) private var theme

    static let rowHeight: CGFloat = 52
    /// At most four rows and a half: a cut row says the list scrolls.
    static let maxRows: CGFloat = 4.5

    var body: some View {
        Group {
            if commands.rows.isEmpty {
                HStack(spacing: 10) {
                    if commands.state == "loading" { ProgressView().controlSize(.small) }
                    // One line: smaller first, then cut in the middle (the word typed, in quotes there).
                    Text(commands.text ?? "")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .minimumScaleFactor(0.8)
                        .truncationMode(.middle)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 12)
                .frame(minHeight: 44)
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("composer.commands.note")
            } else {
                let rows = min(CGFloat(commands.rows.count), Self.maxRows, max(floor(room / Self.rowHeight) - 0.5, 1.5))
                ScrollView {
                    LazyVStack(spacing: 0) {
                        ForEach(Array(commands.rows.enumerated()), id: \.element.id) { i, r in
                            row(r, last: i == commands.rows.count - 1)
                        }
                    }
                }
                .scrollBounceBehavior(.basedOnSize)
                .frame(height: (rows * Self.rowHeight).rounded())
                .accessibilityIdentifier("composer.commands.rows")
            }
        }
        .clipShape(RoundedRectangle(cornerRadius: 22, style: .continuous))
        .glassEffect(.regular, in: RoundedRectangle(cornerRadius: 22, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("composer.commands")
    }

    private func row(_ r: ComposerBox.Commands.Row, last: Bool) -> some View {
        let p = r.parts
        return Button { choose(r.text) } label: {
            HStack(spacing: 12) {
                Image(systemName: r.skill ? "sparkles" : "slash.circle")
                    .font(.body)
                    .foregroundStyle(.secondary)
                    .frame(width: 24)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text("\(p.lead)\(Text(p.match).foregroundStyle(theme.color(.link)))\(p.rest)")
                        .font(.body.monospaced().weight(.medium))
                        .foregroundStyle(.primary)
                        .lineLimit(1)
                    if let d = r.detail {
                        Text(d).font(.footnote).foregroundStyle(.secondary).lineLimit(1)
                    }
                }
                Spacer(minLength: 8)
                if let t = r.tag {
                    Text(t).font(.caption).foregroundStyle(.secondary).lineLimit(1).fixedSize()
                }
            }
            .padding(.horizontal, 16)
            .frame(height: Self.rowHeight)
            .contentShape(Rectangle())
        }
        .buttonStyle(CommandRowStyle())
        .overlay(alignment: .bottom) { if !last { Divider().padding(.leading, 52) } }
        .accessibilityIdentifier("composer.command.\(r.text)")
    }
}

/// A row of the `/` list: shaded while the finger is on it.
private struct CommandRowStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label.background(configuration.isPressed ? Color(uiColor: .systemFill) : Color.clear)
    }
}

/// Why Send is off, over the message (the page's tray line): a warning with the terminal's mark and Open
/// terminal when the terminal is the way out, else a quiet line. Also a command's warning (`ComposerBox.warning`).
private struct HintLine: View {
    let hint: ComposerBox.Hint
    let act: (String) -> Void
    var id = "composer.hint"
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                if hint.terminal { Image(systemName: "terminal").accessibilityHidden(true) }
                Text(hint.text).fixedSize(horizontal: false, vertical: true)
            }
            .font(.footnote)
            .foregroundStyle(hint.terminal ? theme.color(.attention) : Color.secondary)
            if let note = hint.note, !note.isEmpty {
                Text(note)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, 4)
                    .accessibilityIdentifier("composer.hint.note")
            }
            if !hint.acts.isEmpty {
                HStack(spacing: 16) {
                    ForEach(hint.acts, id: \.act) { a in
                        Button(a.label) { act(a.act) }
                            .font(.footnote.weight(.medium))
                            .frame(minHeight: 36)
                            .contentShape(Rectangle())
                            .disabled(!a.on)
                            .accessibilityIdentifier("\(id).\(a.act)")
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(id)
    }
}

/// One value of the capsule: "~" before it while it is not confirmed, never cut; the value cut at its `cut` end
/// when there is no room for all of it.
private struct CapsuleValue: View {
    let value: ComposerBox.Capsule.Value

    var body: some View {
        HStack(spacing: 1) {
            if value.unconfirmed { Text(verbatim: "~").foregroundStyle(.secondary).fixedSize() }
            Text(verbatim: value.label).truncationMode(value.cut == .start ? .head : .tail)
        }
    }
}

/// Send (an arrow on a filled circle), Stop (a square), Sending (a spinner); an upload's progress around
/// the arrow.
private struct SendButton: View {
    let control: ComposerBox.Control
    let text: Color
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            ZStack {
                Circle().fill(text.opacity(control.enabled || control.look == .sending ? 1 : 0.18))
                switch control.look {
                case .send: arrow
                case .uploading(let p):
                    arrow
                    Circle().trim(from: 0, to: p).stroke(Color(uiColor: .systemBackground), style: .init(lineWidth: 2.5, lineCap: .round))
                        .rotationEffect(.degrees(-90)).padding(3)
                case .stop, .stopping:
                    RoundedRectangle(cornerRadius: 3).fill(Color(uiColor: .systemBackground)).frame(width: 12, height: 12)
                        .opacity(control.look == .stopping ? 0.5 : 1)
                case .sending:
                    ProgressView().tint(Color(uiColor: .systemBackground))
                }
            }
            .frame(width: 40, height: 40)
            .frame(width: 44, height: 44)
            .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .disabled(!control.enabled)
        .accessibilityLabel(control.label)
        .accessibilityIdentifier("composer.send")
    }

    private var arrow: some View {
        Image(systemName: "arrow.up").font(.system(size: 18, weight: .semibold))
            .foregroundStyle(Color(uiColor: .systemBackground))
    }
}

/// The tasks button: the number of tasks that run, in a circle (those waiting on background work and the
/// finished ones are not counted; drawn only while one runs); a tap opens the tasks sheet.
private struct TasksButton: View {
    let running: Int
    let open: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        Button(action: open) {
            Text(verbatim: "\(running)")
                .font(.system(size: 12, weight: .semibold)).monospacedDigit()
                .lineLimit(1).minimumScaleFactor(0.6)
                .foregroundStyle(Color.primary)
                .frame(width: 22, height: 22)
                .overlay { Circle().stroke(theme.color(.link), lineWidth: 1.5) }
                .frame(width: 44, height: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(L10n.t("composer.tasks", running))
        .accessibilityIdentifier("composer.tasks")
    }
}

/// The pane's account usage at `now` (`AppModel.paneAccountUsage`), with the session's own rate limits the state
/// passed; nil while the box has no pane.
@MainActor private func paneUsage(_ app: AppModel, _ link: ChatComposerLink, _ box: ComposerBox, now: Date) -> PaneAccountUsage? {
    link.pane.map { app.paneAccountUsage(machineId: $0.machineId, paneId: $0.paneId, session: box.sessionWindows, now: now) }
}

/// The context ring's place in the controls: the ring while it is offered (`ComposerBox.ringOffered`: a context
/// reading, or the pane's account usage to show), else its room kept empty, so the ring comes and goes without
/// moving the box's other controls. A read-only box has neither. The pane's account usage is read here, so its
/// changes redraw this alone.
private struct ContextRingSlot: View {
    let app: AppModel
    let link: ChatComposerLink
    @Bindable var model: ComposerBoxModel

    var body: some View {
        let box = model.box
        if !box.readOnly { slot(box) }
    }

    private func slot(_ box: ComposerBox) -> some View {
        let offered = box.ringOffered(accountUsage: paneUsage(app, link, box, now: Date())?.hasContent == true)
        return ZStack {
            if offered {
                ContextRing(context: box.context, open: model.contextOpen) { model.contextOpen.toggle() }
                    // Anchored at the ring, above it where there is room; a popover on the iPhone too, never a sheet.
                    .popover(isPresented: $model.contextOpen, attachmentAnchor: .rect(.bounds), arrowEdge: .bottom) {
                        ContextPopover(app: app, link: link, model: model)
                            .presentationCompactAdaptation(.popover)
                    }
            }
        }
        .frame(width: ComposerMetrics.buttonTarget, height: ComposerMetrics.buttonTarget)
        .onChange(of: offered) { _, on in if !on { model.contextOpen = false } }
        // A reading came while the popover is open without one: the page reads the agent's breakdown now.
        .onChange(of: box.context != nil) { _, has in if has && model.contextOpen { link.context(true) } }
    }
}

/// The context ring: how full the window is; a tap opens its popover. Without a context reading (the ring offered
/// for the pane's account usage) it is drawn empty.
private struct ContextRing: View {
    let context: ComposerBox.Context?
    let open: Bool
    let toggle: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        Button(action: toggle) {
            ZStack {
                Circle().stroke(Color.secondary.opacity(0.3), lineWidth: 3)
                Circle().trim(from: 0, to: CGFloat(min(max(context?.percent ?? 0, 0), 100)) / 100)
                    .stroke(open ? theme.color(.link) : Color.secondary, style: .init(lineWidth: 3, lineCap: .round))
                    .rotationEffect(.degrees(-90))
            }
            .frame(width: 20, height: 20)
            .frame(width: 44, height: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(context?.label ?? L10n.t("accountUsage.title"))
        .accessibilityAddTraits(open ? .isSelected : [])
        .accessibilityIdentifier("composer.ring")
    }
}

/// The ring's popover. The context: the reading ("25% used", used / window); with the agent's breakdown, one bar
/// of what the context holds, a row per category (the room and the deferred ones apart), the detail lists folded,
/// and when it was reported, colours by the category's kind; without a reading, one line that there is none yet.
/// Under it, when the pane has account usage to show (`PaneAccountUsage`), Account Usage: the block of the pane's
/// account, then All Agents (Other Agents when the block shows the pane's agent whole: `PaneAccountUsage.entry`),
/// which opens its list of agents in place and closes it again (closed each time the popover opens). The context
/// part has its heading only when Account Usage follows. The rows' words follow the clock
/// (`PaneAccountUsage.nextTick`).
private struct ContextPopover: View {
    let app: AppModel
    let link: ChatComposerLink
    let model: ComposerBoxModel
    /// The entry's list is open.
    @State private var allOpen = false
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var context: ComposerBox.Context? { model.box.context }

    var body: some View {
        let box = model.box
        TimelineView(PaneUsageTicks(usage: paneUsage(app, link, box, now: Date()))) { tl in
            let usage = paneUsage(app, link, box, now: tl.date)
            ViewThatFits(in: .vertical) {
                content(usage)
                ScrollView { content(usage) }.scrollBounceBehavior(.basedOnSize)
            }
        }
        .frame(width: 300)
        .frame(maxHeight: 460)
        .onAppear { allOpen = false }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("composer.context")
    }

    private func content(_ usage: PaneAccountUsage?) -> some View {
        let account = usage.flatMap { $0.hasContent ? $0 : nil }
        return VStack(alignment: .leading, spacing: 10) {
            if account != nil { heading(L10n.t("composer.context")) }
            if let context {
                if let t = context.top {
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text(t.head).font(.headline)
                        Spacer(minLength: 0)
                        if let a = t.amount { Text(a).font(.subheadline).monospacedDigit().foregroundStyle(.secondary) }
                    }
                    .accessibilityElement(children: .combine)
                }
                if let d = context.detail { detail(d) } else { usedBar(context.percent) }
            } else {
                Text(L10n.t("composer.context.none")).font(.subheadline).foregroundStyle(.secondary)
                    .accessibilityIdentifier("composer.context.none")
            }
            if let account {
                Divider().padding(.vertical, 4)
                heading(L10n.t("accountUsage.title"))
                if let b = account.block { block(b) }
                if !account.entryAgents.isEmpty { agentList(account.entry, account.entryAgents) }
            }
        }
        .padding(16)
    }

    /// A part's heading: Context, Account Usage.
    private func heading(_ title: String) -> some View {
        Text(title).font(.footnote.weight(.semibold)).foregroundStyle(.secondary)
            .accessibilityAddTraits(.isHeader)
    }

    /// Without a breakdown: how much of the window is used.
    private func usedBar(_ percent: Int) -> some View {
        GeometryReader { g in
            Capsule().fill(Color(uiColor: .tertiarySystemFill))
                .overlay(alignment: .leading) {
                    Capsule().fill(Color.secondary).frame(width: g.size.width * CGFloat(min(max(percent, 0), 100)) / 100)
                }
        }
        .frame(height: 8)
        .accessibilityHidden(true)
    }

    /// The pane's account: its heading, then its windows, or one line (not confirmed which account, or the
    /// reading's state).
    private func block(_ b: PaneAccountUsage.Block) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            UsageHeading(heading: b.heading).accessibilityIdentifier("usage.block.heading")
            switch b {
            case .session(_, let w), .account(_, let w):
                AccountUsageWindowsView(windows: w)
            case .unconfirmed(_, _, let text), .status(_, let text):
                Text(text).font(.subheadline).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("usage.block.text")
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("usage.block")
    }

    /// All Agents or Other Agents (`PaneAccountUsage.entry`): a tap opens its list in place, another closes it.
    private func agentList(_ entry: PaneAccountUsage.ListEntry, _ agents: [PaneAccountUsage.Agent]) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Button {
                withAnimation(reduceMotion ? nil : .default) { allOpen.toggle() }
            } label: {
                HStack(spacing: 6) {
                    Text(entry.title)
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.right")
                        .font(.footnote.weight(.semibold))
                        .foregroundStyle(.secondary)
                        .rotationEffect(.degrees(allOpen ? 90 : 0))
                        .accessibilityHidden(true)
                }
                .font(.subheadline)
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(allOpen ? "expanded" : "collapsed")
            .accessibilityIdentifier("usage.all")
            if allOpen {
                ForEach(Array(agents.enumerated()), id: \.offset) { i, a in
                    if i > 0 { Divider() }
                    agent(a)
                }
            }
        }
    }

    /// One agent of the list: its name and the machine that reads it, then per account its label, plan and
    /// windows, or the reading's state.
    private func agent(_ a: PaneAccountUsage.Agent) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            UsageHeading(heading: a.heading)
            if let s = a.status {
                Text(s).font(.subheadline).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            ForEach(a.accounts) { acc in
                VStack(alignment: .leading, spacing: 8) {
                    if acc.label != nil || acc.plan != nil {
                        AccountLine(label: acc.label, plan: acc.plan).accessibilityElement(children: .combine)
                    }
                    AccountUsageWindowsView(windows: acc.windows)
                }
                .accessibilityElement(children: .contain)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("usage.agent.\(a.heading.kind)")
    }

    @ViewBuilder private func detail(_ d: ComposerBox.Context.Detail) -> some View {
        switch d.state {
        case "loading":
            ProgressView().frame(maxWidth: .infinity, minHeight: 44)
        case "failed", "gone":
            HStack(spacing: 12) {
                Text(d.message ?? "").font(.subheadline).foregroundStyle(theme.color(.danger))
                Spacer(minLength: 0)
                if d.state == "failed" {
                    Button(L10n.t("composer.tryAgain")) { link.context(true) }.font(.subheadline.weight(.medium)).frame(minHeight: 44)
                }
            }
        default:
            VStack(alignment: .leading, spacing: 10) {
                if let b = d.bar { bar(b) }
                ForEach(Array(d.sections.enumerated()), id: \.offset) { i, rows in
                    if i > 0 { Divider() }
                    VStack(alignment: .leading, spacing: 6) {
                        ForEach(Array(rows.enumerated()), id: \.offset) { _, r in row(r) }
                    }
                }
                if !d.groups.isEmpty {
                    Divider()
                    ForEach(d.groups, id: \.key) { g in GroupList(group: g) }
                }
            }
            .opacity(d.stale ? 0.55 : 1)
        }
        Divider()
        Text(d.update.map { "\(d.foot) · \($0)" } ?? d.foot)
            .font(.caption).foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func bar(_ b: ComposerBox.Context.Bar) -> some View {
        let total = b.segs.reduce(0) { $0 + $1.tokens } + b.rest
        return GeometryReader { g in
            let gaps = CGFloat(max(b.segs.count - 1 + (b.rest > 0 ? 1 : 0), 0)) * 2
            HStack(spacing: 2) {
                ForEach(Array(b.segs.enumerated()), id: \.offset) { _, s in
                    Rectangle().fill(Self.color(s.kind, theme))
                        .frame(width: max(2, (g.size.width - gaps) * CGFloat(s.tokens / max(total, 1))))
                }
                if b.rest > 0 { Rectangle().fill(Color(uiColor: .tertiarySystemFill)) }
            }
        }
        .frame(height: 8)
        .clipShape(Capsule())
        .accessibilityHidden(true)
    }

    private func row(_ r: ComposerBox.Context.Row) -> some View {
        HStack(spacing: 8) {
            RoundedRectangle(cornerRadius: 3)
                .fill(r.part == "deferred" ? Color.clear : Self.color(r.kind, theme))
                .overlay { if r.part != "counted" { RoundedRectangle(cornerRadius: 3).strokeBorder(Self.color(r.kind == "free" ? "other" : r.kind, theme), lineWidth: 1.5) } }
                .frame(width: 10, height: 10)
                .accessibilityHidden(true)
            Text(r.label).lineLimit(1).foregroundStyle(r.part == "deferred" ? .secondary : .primary)
            Spacer(minLength: 8)
            Text(r.tokens).monospacedDigit().foregroundStyle(r.part == "deferred" ? .secondary : .primary)
            Text(r.percent).monospacedDigit().foregroundStyle(.secondary).frame(minWidth: 44, alignment: .trailing)
        }
        .font(.subheadline)
        .accessibilityElement(children: .combine)
    }

    /// A category's colour, from its kind (never from the agent): the chat page's (chat.css `.cbd [data-k]`).
    static func color(_ kind: String, _ theme: Theme) -> Color {
        switch kind {
        case "system_prompt": theme.color(.secondary)
        case "system_tools": theme.color(.ansi06)
        case "mcp_tools": theme.color(.ansi04)
        case "agents": theme.color(.ansi01)
        case "memory": theme.color(.ansi03)
        case "skills": theme.color(.ansi02)
        case "messages": theme.color(.ansi05)
        case "free": theme.color(.neutralHover)
        case "autocompact_buffer": theme.color(.neutralBorder)
        default: theme.color(.neutralMuted)
        }
    }
}

/// The moments the popover's account usage changes its words (`PaneAccountUsage.nextTick`), the last reset included
/// (`UsageMeters.timeline`); none after it.
private struct PaneUsageTicks: TimelineSchedule {
    let usage: PaneAccountUsage?

    func entries(from startDate: Date, mode: TimelineScheduleMode) -> UnfoldSequence<Date, Date?> {
        let usage = usage
        return UsageMeters.timeline(from: startDate) { usage?.nextTick(after: $0) }
    }
}

/// What an account block or an agent of the list is headed by: the agent's mark and its title (its name, or This
/// Session), the machine that reads it on the right when it is named; under it the account and its plan when
/// they are named.
private struct UsageHeading: View {
    let heading: PaneAccountUsage.Heading

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 8) {
                AgentMark(kind: heading.kind, size: 16, tint: .nativeText)
                Text(heading.title).font(.subheadline.weight(.semibold)).lineLimit(1)
                Spacer(minLength: 8)
                if let m = heading.machine {
                    Text(m).font(.footnote).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                }
            }
            if heading.account != nil || heading.plan != nil {
                AccountLine(label: heading.account, plan: heading.plan)
            }
        }
        .accessibilityElement(children: .combine)
    }
}

/// An account: its label (an e-mail address), its plan on the right.
private struct AccountLine: View {
    let label: String?
    let plan: String?

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            if let label { Text(label).lineLimit(1).truncationMode(.middle) }
            Spacer(minLength: 8)
            if let plan { Text(plan).foregroundStyle(.secondary).lineLimit(1) }
        }
        .font(.footnote)
    }
}

/// A detail list of the breakdown, folded: its heading and how many things it stands for; open, a row per
/// entry (name, source, tokens).
private struct GroupList: View {
    let group: ComposerBox.Context.Group
    @State private var open = false

    var body: some View {
        DisclosureGroup(isExpanded: $open) {
            VStack(alignment: .leading, spacing: 4) {
                ForEach(Array(group.rows.enumerated()), id: \.offset) { _, e in
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text(e.name).font(.caption.monospaced()).lineLimit(1).truncationMode(.middle)
                        Spacer(minLength: 4)
                        if !e.source.isEmpty { Text(e.source).font(.caption).foregroundStyle(.secondary).lineLimit(1) }
                        Text(e.tokens).font(.caption).monospacedDigit()
                    }
                    .accessibilityElement(children: .combine)
                }
            }
            .padding(.top, 4)
        } label: {
            HStack {
                Text(group.head)
                Spacer(minLength: 8)
                Text(verbatim: "\(group.count)").monospacedDigit().foregroundStyle(.secondary)
            }
            .font(.subheadline)
            .frame(minHeight: 36)
        }
        .tint(.primary)
        .accessibilityIdentifier("composer.context.\(group.key)")
    }
}

/// An attachment: its thumbnail or kind, its name and progress or error; × (Retry when it failed).
private struct FileChip: View {
    let file: ComposerAttachment
    let locked: Bool
    let remove: () -> Void
    let retry: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 8) {
            ZStack {
                if let t = file.thumbnail, file.state != "failed" {
                    Image(decorative: t, scale: 1).resizable().scaledToFill()
                } else {
                    Text((file.name.split(separator: ".").last.map(String.init) ?? "FILE").prefix(4).uppercased())
                        .font(.caption2.weight(.semibold)).foregroundStyle(.secondary)
                }
                if file.state == "preparing" || file.state == "uploading" {
                    Circle().trim(from: 0, to: file.fraction).stroke(theme.color(.link), lineWidth: 2).rotationEffect(.degrees(-90)).padding(6)
                }
            }
            .frame(width: 40, height: 40)
            .background(RoundedRectangle(cornerRadius: 8).fill(Color(uiColor: .tertiarySystemFill)))
            .clipShape(RoundedRectangle(cornerRadius: 8))
            VStack(alignment: .leading, spacing: 1) {
                Text(file.name).font(.footnote.weight(.medium)).lineLimit(1).truncationMode(.middle)
                if file.state == "failed" {
                    Text(file.error ?? L10n.t("composer.failed")).font(.caption).foregroundStyle(theme.color(.danger)).lineLimit(1)
                }
            }
            .frame(maxWidth: 140, alignment: .leading)
            if file.state == "failed" && file.canRetry {
                Button(L10n.t("composer.retry"), action: retry).font(.footnote).disabled(locked)
            }
            Button(action: remove) {
                Image(systemName: "xmark.circle.fill").symbolRenderingMode(.hierarchical).foregroundStyle(.secondary)
                    .frame(width: 32, height: 44)
            }
            .buttonStyle(.plain)
            .disabled(locked)
            .accessibilityLabel(L10n.t("composer.remove", file.name))
        }
        .padding(.leading, 4)
        .padding(.trailing, 2)
        .background(RoundedRectangle(cornerRadius: 12).fill(Color(uiColor: .secondarySystemFill).opacity(0.5)))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("composer.file.\(file.id)")
    }
}

/// "Select model" (after the Claude iOS app's): the agent's models, its description under one only when
/// the source gives it, the current one checked; the effort under them, its choices one level in. A
/// model chosen closes the sheet; an effort chosen goes back to the models.
struct ModelSheet: View {
    let model: ComposerBoxModel
    let link: ChatComposerLink
    @Environment(\.dismiss) private var dismiss

    private var box: ComposerBox { model.box }

    var body: some View {
        NavigationStack {
            List {
                if let m = box.choice("model") {
                    Section { models(m) } footer: { footer("model") }
                }
                if let e = box.choice("effort") {
                    Section { effort(e) } footer: { footer("effort") }
                }
            }
            .listStyle(.insetGrouped)
            .navigationTitle(L10n.t("composer.selectModel"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(role: .close) { dismiss() }.accessibilityIdentifier("modelSheet.close")
                }
            }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .touchSheet(swipe: .closes) { dismiss() }
    }

    private var busy: Bool { box.capsule?.busy == true }

    /// The chip's note under its section: a choice there also becomes the agent's default for new sessions.
    @ViewBuilder private func footer(_ cat: String) -> some View {
        if case .options? = box.choice(cat), let n = box.chip(cat)?.note { Text(n) }
    }

    @ViewBuilder private func models(_ c: ComposerBox.Choice) -> some View {
        switch c {
        case .options(let rows):
            ForEach(rows) { r in
                OptionRow(row: r, busy: box.chip("model")?.busy == true && box.chip("model")?.label == r.label) {
                    link.setting("model", r.value); dismiss()
                }
                .disabled(busy)
                .accessibilityIdentifier("modelSheet.row.\(r.value)")
            }
        case .terminal(let current):
            Button { link.picker("model"); dismiss() } label: {
                LabeledContent(current) { Image(systemName: "terminal") }
            }
            .accessibilityIdentifier("modelSheet.terminal")
        case .fixed(let current):
            Text(current).foregroundStyle(.secondary)
        }
    }

    @ViewBuilder private func effort(_ c: ComposerBox.Choice) -> some View {
        let value = box.effortValue ?? ""
        switch c {
        case .options(let rows):
            NavigationLink {
                EffortList(rows: rows, busy: busy) { link.setting("effort", $0) }
            } label: {
                LabeledContent(L10n.t("composer.effort")) {
                    HStack(spacing: 6) {
                        if box.chip("effort")?.busy == true { ProgressView().controlSize(.small) }
                        Text(value)
                    }
                }
            }
            .disabled(busy)
            .accessibilityIdentifier("modelSheet.effort")
        case .terminal:
            Button { link.picker("effort"); dismiss() } label: {
                LabeledContent(L10n.t("composer.effort")) {
                    HStack(spacing: 6) { Text(value); Image(systemName: "terminal") }
                }
            }
            .accessibilityIdentifier("modelSheet.effort")
        case .fixed:
            LabeledContent(L10n.t("composer.effort"), value: value).accessibilityIdentifier("modelSheet.effort")
        }
    }
}

private struct OptionRow: View {
    let row: ComposerBox.Row
    var busy = false
    let pick: () -> Void

    var body: some View {
        Button(action: pick) {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(row.label).foregroundStyle(.primary)
                    if let d = row.detail { Text(d).font(.subheadline).foregroundStyle(.secondary) }
                }
                Spacer(minLength: 0)
                if busy { ProgressView() } else if row.checked { Image(systemName: "checkmark").fontWeight(.semibold).foregroundStyle(.tint) }
            }
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(row.checked ? .isSelected : [])
    }
}

private struct EffortList: View {
    let rows: [ComposerBox.Row]
    let busy: Bool
    let pick: (String) -> Void
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        List {
            ForEach(rows) { r in
                OptionRow(row: r) { pick(r.value); dismiss() }
                    .disabled(busy)
                    .accessibilityIdentifier("effortList.row.\(r.value)")
            }
        }
        .listStyle(.insetGrouped)
        .navigationTitle(L10n.t("composer.effort"))
        .navigationBarTitleDisplayMode(.inline)
    }
}
/// Behind the message's field: turns `scrollsToTop` off on the field's text view. A tap on the status bar scrolls the
/// one scroll view on screen that scrolls to the top (UIKit scrolls none when there are several): the conversation
/// above (the chat page's web view, the ZeroKit chat's), never the message.
private struct NoStatusBarScroll: UIViewRepresentable {
    func makeUIView(context: Context) -> Marker { Marker() }
    func updateUIView(_ view: Marker, context: Context) { view.setNeedsLayout() }

    final class Marker: UIView {
        override init(frame: CGRect) {
            super.init(frame: frame)
            isUserInteractionEnabled = false
            isAccessibilityElement = false
            accessibilityElementsHidden = true
            backgroundColor = .clear
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

        override func didMoveToWindow() {
            super.didMoveToWindow()
            turnOffSoon()
        }

        override func layoutSubviews() {
            super.layoutSubviews()
            turnOffSoon()
        }

        /// After this layout pass, when the field's text view is in place.
        private func turnOffSoon() {
            DispatchQueue.main.async { [weak self] in self?.turnOff() }
        }

        /// The text views over this view's rect, in the nearest of its ancestors that holds one.
        private func turnOff() {
            guard let window else { return }
            let rect = convert(bounds, to: window)
            var ancestor = superview
            for _ in 0..<6 {
                guard let a = ancestor else { return }
                var found = false
                func walk(_ v: UIView) {
                    if let t = v as? UITextView, t.convert(t.bounds, to: window).intersects(rect) {
                        found = true
                        if t.scrollsToTop { t.scrollsToTop = false }
                    }
                    v.subviews.forEach(walk)
                }
                walk(a)
                if found { return }
                ancestor = a.superview
            }
        }
    }
}
#endif
