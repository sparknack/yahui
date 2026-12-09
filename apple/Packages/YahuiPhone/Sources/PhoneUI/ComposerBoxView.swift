#if os(iOS)
import ChatHost
import DesignSystem
import PhoneState
import SwiftUI

/// The chat pane's message box (after the
/// Claude iOS app's): one glass box under the page, the message on top and
/// under it "+", the model and effort capsule, the context ring, the tasks
/// button (how many run; its sheet lists every task) and Send.
/// The page above keeps the tray, the request cards, the `/` menu and its
/// hints; the box draws the page's `composerState` (why Send is off among it:
/// the tray's line, drawn here in its place) and hands every action back to
/// it (`ChatComposerLink`), so the send flow is the page's.
struct ComposerBoxView: View {
    let env: PhoneEnvironment
    let link: ChatComposerLink
    /// False for a neighbour page of the tab pager: drawn, never focused.
    var interactive = true

    @State private var model = ComposerBoxModel()
    /// Send anyway's question answered here (the page's state may still carry it for a moment).
    @State private var anywayAnswered = false
    @FocusState private var focused: Bool
    @Environment(\.theme) private var theme

    private var box: ComposerBox { model.box }

    var body: some View {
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
                if !link.files.isEmpty || box.attach.queued { files }
                field
                controls
            }
        }
        #if DEBUG
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { if interactive { ComposerGeometry.glass = $0 } }
        #endif
        // Its shadow reaches past the pane's bottom: the tab pager clips only its sides (PagerPages).
        .glassEffect(.regular, in: RoundedRectangle(cornerRadius: 26, style: .continuous))
        .padding(.horizontal, 10)
        .padding(.top, 4)
        .padding(.bottom, 6)
        #if DEBUG
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { if interactive { ComposerGeometry.box = $0 } }
        #endif
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(interactive ? "composer.box" : "composer.box.neighbour")
        .accessibilityHidden(!interactive)
        .sheet(isPresented: $model.sheet) { ModelSheet(model: model, link: link) }
        // Closed, the page under it is where it was: the sheet never touches the page's reading position.
        .sheet(isPresented: $model.tasksOpen) { TaskSheet(env: env, model: model, link: link) }
        // Send anyway (03.03 §9): asked once, the page's one sentence and the two answers. Answered, it is not put
        // again while the page's state still carries the question.
        .alert(box.anywayQuestion ?? "", isPresented: Binding(get: { interactive && box.anywayQuestion != nil && !anywayAnswered },
                                                              set: { _ in })) {
            Button("Send anyway") { anywayAnswered = true; link.act("anyway-go") }
                .accessibilityIdentifier("composer.anyway.go")
            Button("Cancel", role: .cancel) { anywayAnswered = true; link.act("anyway-cancel") }
                .accessibilityIdentifier("composer.anyway.cancel")
        }
        .onChange(of: box.anywayQuestion) { _, q in if q == nil { anywayAnswered = false } }
        .onAppear { model.attach(link) }
        .onChange(of: ObjectIdentifier(link)) { model.attach(link) }
        .onChange(of: model.text) { model.edited() }
        .onChange(of: model.focusTick) { if interactive { focused = true } }
        .onChange(of: focused) { _, on in if on { link.focused() } }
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
            Text(PL10n.t("composer.message"))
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
        }
    }

    // MARK: - "+", the capsule, the links, the ring, Send

    private var controls: some View {
        HStack(spacing: 8) {
            if box.attach.can {
                if interactive {
                    Menu {
                        Button { link.attach("photos") } label: { Label(PL10n.t("composer.photos"), systemImage: "photo.on.rectangle") }
                        Button { link.attach("files") } label: { Label(PL10n.t("composer.files"), systemImage: "folder") }
                    } label: { addLabel }
                    .tint(.primary)
                    .accessibilityLabel(PL10n.t("composer.attach"))
                    .accessibilityIdentifier("composer.add")
                } else {
                    addLabel
                }
            }
            if let c = box.capsule { capsule(c) }
            links
            Spacer(minLength: 0)
            if let ctx = box.context, box.ringEnabled {
                ContextRing(context: ctx, open: model.contextOpen) { model.contextOpen.toggle() }
                    // Anchored at the ring, above it where there is room; a popover on the iPhone too, never a sheet.
                    .popover(isPresented: $model.contextOpen, attachmentAnchor: .rect(.bounds), arrowEdge: .bottom) {
                        ContextPopover(context: ctx, retry: { link.context(true) })
                            .presentationCompactAdaptation(.popover)
                    }
            }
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

    /// Right of the ring: how many tasks run; a tap opens the tasks sheet. None while there is no task.
    @ViewBuilder private var tasksButton: some View {
        if let n = box.tasksButton {
            TasksButton(running: n) { model.tasksOpen = true }
        }
    }

    private func capsule(_ c: ComposerBox.Capsule) -> some View {
        Button { model.sheet = true } label: {
            HStack(spacing: 6) {
                if c.busy { ProgressView().controlSize(.mini) }
                Text(verbatim: (c.unconfirmed ? "~" : "") + (c.model ?? "")).foregroundStyle(.primary)
                if let e = c.effort { Text(e).foregroundStyle(.secondary) }
            }
            .font(.body)
            .lineLimit(1)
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
        .accessibilityLabel([c.model, c.effort].compactMap { $0 }.joined(separator: ", "))
        .accessibilityHint(PL10n.t("composer.selectModel"))
        .accessibilityIdentifier("composer.models")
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
            let label = Text(PL10n.t(ls.allSatisfy { $0.kind == "pull_request" } ? "composer.prs" : "composer.links", ls.count))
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
                    Text(PL10n.t("composer.queued")).font(.footnote).foregroundStyle(.secondary)
                    Button(PL10n.t("composer.cancel")) { link.cancelQueued() }.font(.footnote).frame(minHeight: 44)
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
/// latest state after every change.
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
    /// The state and page load last taken; `watching` tells this link's watch from an earlier link's.
    @ObservationIgnored private var taken: (json: String?, epoch: Int)?
    @ObservationIgnored private var watching = 0

    func attach(_ l: ChatComposerLink) {
        guard l !== link else { return }
        link = l
        sync = ComposerTextSync()
        taken = nil
        watching += 1
        refresh()
        watch(watching)
    }

    private func watch(_ id: Int) {
        guard let l = link else { return }
        withObservationTracking {
            _ = l.stateJSON; _ = l.epoch; _ = l.focusPending
        } onChange: { [weak self] in
            // Called before the change is made: the state is read after it, with any made in the same turn.
            Task { @MainActor [weak self] in
                guard let self, id == self.watching else { return }
                self.refresh()
                self.watch(id)
            }
        }
    }

    private func refresh() {
        guard let l = link else { return }
        if l.focusPending { l.focusPending = false; focusTick += 1 }
        let json = l.stateJSON, epoch = l.epoch
        if let t = taken, t.json == json, t.epoch == epoch { return }
        taken = (json, epoch)
        guard let json, let s = ComposerBox.decode(json) else { box = .initial; sheet = false; contextOpen = false; return }
        box = s
        if !s.ringEnabled { contextOpen = false }
        let t = sync.take(s, epoch: epoch)
        if let x = t.text, x != text { text = x }
        if t.focus && s.fieldEditable { focusTick += 1 }
        if s.readOnly || s.capsule == nil { sheet = false }
    }

    /// The field changed (typed, or the page's text put there): the page is told what is new; while the box
    /// takes no edits the field shows the page's text again. Run after the field has drawn the change, so
    /// putting the page's text back redraws it.
    func edited() {
        let e = sync.edit(text, state: box)
        if e.field != text { text = e.field }
        if let r = e.report { link?.input(r) }
    }
}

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

/// Why Send is off, over the message (the page's tray line): a warning with the terminal's mark and Open
/// terminal when the terminal is the way out, else a quiet line.
private struct HintLine: View {
    let hint: ComposerBox.Hint
    let act: (String) -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                if hint.terminal { Image(systemName: "terminal").accessibilityHidden(true) }
                Text(hint.text).fixedSize(horizontal: false, vertical: true)
            }
            .font(.footnote)
            .foregroundStyle(hint.terminal ? theme.color(.attention) : Color.secondary)
            if !hint.acts.isEmpty {
                HStack(spacing: 16) {
                    ForEach(hint.acts, id: \.act) { a in
                        Button(a.label) { act(a.act) }
                            .font(.footnote.weight(.medium))
                            .frame(minHeight: 36)
                            .contentShape(Rectangle())
                            .accessibilityIdentifier("composer.hint.\(a.act)")
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("composer.hint")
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

/// The tasks button: the number of tasks that run, in a circle (finished ones are not counted); a tap opens
/// the tasks sheet.
private struct TasksButton: View {
    let running: Int
    let open: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        Button(action: open) {
            Text(verbatim: "\(running)")
                .font(.system(size: 12, weight: .semibold)).monospacedDigit()
                .lineLimit(1).minimumScaleFactor(0.6)
                .foregroundStyle(running > 0 ? Color.primary : Color.secondary)
                .frame(width: 22, height: 22)
                .overlay { Circle().stroke(running > 0 ? theme.color(.link) : Color.secondary.opacity(0.5), lineWidth: 1.5) }
                .frame(width: 44, height: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(PL10n.t("composer.tasks", running))
        .accessibilityIdentifier("composer.tasks")
    }
}

/// The context ring: how full the window is; a tap opens its popover.
private struct ContextRing: View {
    let context: ComposerBox.Context
    let open: Bool
    let toggle: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        Button(action: toggle) {
            ZStack {
                Circle().stroke(Color.secondary.opacity(0.3), lineWidth: 3)
                Circle().trim(from: 0, to: CGFloat(min(max(context.percent, 0), 100)) / 100)
                    .stroke(open ? theme.color(.link) : Color.secondary, style: .init(lineWidth: 3, lineCap: .round))
                    .rotationEffect(.degrees(-90))
            }
            .frame(width: 20, height: 20)
            .frame(width: 44, height: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(context.label)
        .accessibilityAddTraits(open ? .isSelected : [])
        .accessibilityIdentifier("composer.ring")
    }
}

/// The ring's popover: the reading ("25% used", used / window); with the agent's breakdown, one bar of
/// what the context holds, a row per category (the room and the deferred ones apart), the detail lists
/// folded, and when it was reported. Colours by the category's kind.
private struct ContextPopover: View {
    let context: ComposerBox.Context
    let retry: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        ViewThatFits(in: .vertical) {
            content
            ScrollView { content }.scrollBounceBehavior(.basedOnSize)
        }
        .frame(width: 300)
        .frame(maxHeight: 460)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("composer.context")
    }

    private var content: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let t = context.top {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(t.head).font(.headline)
                    Spacer(minLength: 0)
                    if let a = t.amount { Text(a).font(.subheadline).monospacedDigit().foregroundStyle(.secondary) }
                }
                .accessibilityElement(children: .combine)
            }
            if let d = context.detail { detail(d) } else { usedBar }
        }
        .padding(16)
    }

    /// Without a breakdown: how much of the window is used.
    private var usedBar: some View {
        GeometryReader { g in
            Capsule().fill(Color(uiColor: .tertiarySystemFill))
                .overlay(alignment: .leading) {
                    Capsule().fill(Color.secondary).frame(width: g.size.width * CGFloat(min(max(context.percent, 0), 100)) / 100)
                }
        }
        .frame(height: 8)
        .accessibilityHidden(true)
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
                    Button(PL10n.t("composer.tryAgain"), action: retry).font(.subheadline.weight(.medium)).frame(minHeight: 44)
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
                    Text(file.error ?? PL10n.t("composer.failed")).font(.caption).foregroundStyle(theme.color(.danger)).lineLimit(1)
                }
            }
            .frame(maxWidth: 140, alignment: .leading)
            if file.state == "failed" && file.canRetry {
                Button(PL10n.t("composer.retry"), action: retry).font(.footnote).disabled(locked)
            }
            Button(action: remove) {
                Image(systemName: "xmark.circle.fill").symbolRenderingMode(.hierarchical).foregroundStyle(.secondary)
                    .frame(width: 32, height: 44)
            }
            .buttonStyle(.plain)
            .disabled(locked)
            .accessibilityLabel(PL10n.t("composer.remove", file.name))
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
            .navigationTitle(PL10n.t("composer.selectModel"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(role: .close) { dismiss() }.accessibilityIdentifier("modelSheet.close")
                }
            }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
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
                LabeledContent(PL10n.t("composer.effort")) {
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
                LabeledContent(PL10n.t("composer.effort")) {
                    HStack(spacing: 6) { Text(value); Image(systemName: "terminal") }
                }
            }
            .accessibilityIdentifier("modelSheet.effort")
        case .fixed:
            LabeledContent(PL10n.t("composer.effort"), value: value).accessibilityIdentifier("modelSheet.effort")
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
        .navigationTitle(PL10n.t("composer.effort"))
        .navigationBarTitleDisplayMode(.inline)
    }
}
#endif
