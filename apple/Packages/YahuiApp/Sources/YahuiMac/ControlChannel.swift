#if DEBUG
import AppKit
import AppState
import DesignSystem
import Foundation
import ShellUI
import SharedUI
import PaneLayout
import TerminalKit
import TerminalSession

/// The debug control socket (debug builds, `--control PATH`): one JSON
/// request line per connection, one JSON reply line, handled on the main
/// thread. Checks read the app's own state here (`state`, `screen`) and
/// drive it with real input through the session daemon; the few ops that
/// act (`select_row`, `select_tab`, `window_size`, `appearance`, `activate`, `quit`) stand
/// in for what the daemon cannot do. A GUI test driver connects here.
@MainActor enum ControlChannel {
    static func start(path: String, env: AppEnvironment) -> AnyObject? {
        let server = SocketServer(path: path) { line in
            DispatchQueue.main.sync {
                MainActor.assumeIsolated {
                    guard let request = (try? JSONSerialization.jsonObject(with: line)) as? [String: Any] else {
                        return Data(#"{"ok":false,"error":"bad request"}"#.utf8)
                    }
                    let reply = handle(request, env)
                    return (try? JSONSerialization.data(withJSONObject: reply, options: [.sortedKeys])) ?? Data("{\"ok\":false}".utf8)
                }
            }
        }
        do {
            try server.start()
            print("YahuiMac control=\(path)")
            fflush(stdout)
            return server
        } catch {
            FileHandle.standardError.write(Data("control socket: \(error)\n".utf8))
            return nil
        }
    }

    static func ok(_ extra: [String: Any] = [:]) -> [String: Any] { extra.merging(["ok": true]) { a, _ in a } }
    static func fail(_ message: String) -> [String: Any] { ["ok": false, "error": message] }

    static func handle(_ req: [String: Any], _ env: AppEnvironment) -> [String: Any] {
        let model = env.model, shell = env.shell
        switch req["op"] as? String ?? "" {
        case "pane_mode":
            // Reads (or sets, with "mode") a pane's chat/terminal mode; the toggle itself is clicked by the checks.
            guard let p = req["pane"] as? String, let m = model.window.selectedWorkspace?.machineId else { return fail("no pane") }
            if let mode = (req["mode"] as? String).flatMap(PaneMode.init(rawValue:)) { model.chats.setMode(mode, machineId: m, paneId: p) }
            return ok(["mode": model.paneMode(m, p).rawValue])
        case "chat_info":
            // The chat views and their sessions (numbers only).
            return ok(["views": ChatViewRegistry.shared.all.map { c -> [String: Any] in
                let s = c.session
                return ["machine": c.machineId, "pane": c.paneId, "ready": c.isReady, "first_content_ms": c.firstContentMs ?? -1,
                        "messages": c.messages, "rect": StateDump.viewRect(c.webView) ?? [], "in_window": c.webView.window != nil,
                        "first_responder": c.webView.window?.firstResponder.map { ($0 as? NSView)?.isDescendant(of: c.webView) ?? false } ?? false,
                        "conversation": s?.conversationId ?? "", "items": s?.header?.itemCount ?? -1, "has_more": s?.header?.hasMore ?? false,
                        "refreshes": s?.refreshes ?? 0, "pushed_items": s?.pushedItems ?? 0, "last_refresh_ms": s?.lastRefreshMs ?? 0,
                        "activity": s?.header?.activity ?? ""] as [String: Any]
            }, "sessions": model.chats.sessionKeys])
        case "chat_eval":
            // Evaluates a page expression in a pane's chat view; the result is read with chat_result.
            guard let p = req["pane"] as? String, let js = req["js"] as? String, let tag = req["tag"] as? String,
                  let c = ChatViewRegistry.shared.all.first(where: { $0.paneId == p }) else { return fail("no chat view") }
            ChatEvalResults.shared.values[tag] = nil
            Task { @MainActor in ChatEvalResults.shared.values[tag] = await c.evaluate(js) }
            return ok()
        case "chat_replay":
            // The page gets everything again from the session (after a check changed the page's state).
            guard let p = req["pane"] as? String, let c = ChatViewRegistry.shared.all.first(where: { $0.paneId == p }) else { return fail("no chat view") }
            c.session?.replay()
            return ok()
        case "chat_overlay":
            // A constructed live state and capabilities (JSON) over the source's,
            // kept through refreshes; without "live", the source's own again.
            guard let p = req["pane"] as? String, let c = ChatViewRegistry.shared.all.first(where: { $0.paneId == p }),
                  let session = c.session else { return fail("no chat view") }
            if let live = req["live"] as? String, let caps = req["capabilities"] as? String {
                session.overlay = (live, caps)
            } else {
                session.overlay = nil
            }
            return ok(["refreshes": session.refreshes])
        case "show_unrenderable":
            // Stand-in for Settings › Appearance › Chat › "Show items Yahui can't display"
            // (the checks flip it inside the chat walkthrough; the toggle itself is checked in Settings).
            guard let on = req["on"] as? Bool else { return fail("no value") }
            model.preferences.showUnrenderable = on
            return ok(["on": model.preferences.showUnrenderable])
        case "show_message_times":
            // Stand-in for the chat setting "Show message times" (the chat checks).
            guard let on = req["on"] as? Bool else { return fail("no value") }
            model.preferences.showMessageTimes = on
            return ok(["on": model.preferences.showMessageTimes])
        case "network_debug":
            // The Network Debug window's numbers; open false when it is closed.
            guard let nd = NetworkDebugModel.shown else { return ok(["open": false]) }
            func flows(_ f: NetFigures) -> [String: Any] {
                ["in": f.totalIn.bytes, "out": f.totalOut.bytes, "msgs": f.totalIn.messages + f.totalOut.messages, "requests": f.requests]
            }
            // The raw debug purpose of each hub's link as the app measures it (hidden or not).
            let rawDebug: [[String: Any]] = (nd.report?.hubs ?? []).map { h in
                let d = h.traffic.purposes.first { $0.purpose == "debug" }
                return ["hub": h.index, "requests": d?.requests?.count ?? 0, "out": d?.out.bytes ?? 0, "in": d?.inbound.bytes ?? 0]
            }
            return ok(["open": true, "status": "\(nd.status)", "paused": nd.paused, "hide_own": nd.hideOwnTraffic,
                       "updated": nd.updatedAt?.timeIntervalSince1970 ?? 0, "raw_debug": rawDebug,
                       "sections": nd.sections.map { s in
                           ["id": s.id, "title": s.title, "links": s.links.map { l in
                               ["id": l.id, "title": l.title, "network": l.network, "figures": flows(l.figures),
                                "purposes": Dictionary(uniqueKeysWithValues: l.purposes.map { ($0.purpose, flows($0.figures)) })] as [String: Any]
                           }] as [String: Any]
                       }])
        case "chat_mark":
            // The page's mark of an agent kind, as the app builds it.
            let k = req["kind"] as? String ?? ""
            return ok(["html": ChatMeta.markHtml(AgentBrandIcon.canonicalKind(k), display: k)])
        case "files":
            // The file panel: its state, the tree's rows, the viewer's timings.
            let p = model.filePanel
            var out: [String: Any] = ["mode": p.mode.rawValue, "tree_open": p.treeOpen, "sidebar": p.sidebarTab.rawValue, "ownership": p.ownership.rawValue,
                                      "key": p.key ?? "", "maximized_from": p.maximizedFrom.rawValue, "viewer_width": p.viewerWidth, "cramped": p.cramped,
                                      "files": p.current.files.mapValues { ["machine": $0.machineId, "path": $0.path, "diff": $0.diff?.section ?? ""] },
                                      "page_tabs": p.current.pageTabs().tabs.map { ["id": $0["tabId"] ?? "", "path": $0["path"] ?? "",
                                                                                     "preview": $0["preview"] ?? false,
                                                                                     "diff": ($0["diff"] as? [String: Any])?["section"] ?? ""] },
                                      "diff_layout": p.diffLayout, "collapsed": p.collapsedSections.sorted(),
                                      "active": p.current.pageTabs().active ?? "", "pane_area": [shell.paneArea?.width ?? 0, shell.paneArea?.height ?? 0]]
            if let t = shell.fileTree {
                out["tree"] = ["machine": t.machineId, "loading": t.rootLoading, "failure": t.rootFailure?.code ?? "",
                               "root": t.root?.dir ?? "", "rows": t.rows.prefix(80).map { [$0.id, $0.entry.isDirectory, $0.entry.hidden, $0.expanded] },
                               "first_paint_ms": t.firstPaint.map { $0.timeIntervalSince(t.started) * 1000 } ?? -1]
            }
            if let c = shell.changes { out["changes"] = StateDump.changesDump(c) }
            if let v = shell.viewerStorage {
                out["viewer"] = ["ready": v.isReady, "first_file_ms": v.firstFileMs ?? -1, "first_diff_ms": v.firstDiffMs ?? -1, "messages": v.messages,
                                 "rect": StateDump.viewRect(v.webView) ?? [], "in_window": v.webView.window != nil,
                                 "has_keyboard": (v.webView as? ViewerWKWebView)?.hasKeyboard ?? false,
                                 "menu": ViewerWKWebView.lastMenu]
            }
            return ok(out)
        case "files_open":
            // A click in the tree, without the pointer (the checks also click rows).
            guard let path = req["path"] as? String else { return fail("no path") }
            shell.openFromTree(path, pinned: req["pinned"] as? Bool ?? false)
            return ok()
        case "files_mode":
            guard let m = (req["mode"] as? String).flatMap(FilePanelMode.init(rawValue:)) else { return fail("no mode") }
            model.filePanel.setMode(m)
            shell.viewerStorage?.setMaximized(model.filePanel.showsOver)
            return ok(["mode": model.filePanel.mode.rawValue])
        case "files_toggle_maximize":
            // The viewer's Maximize/Restore button (refused with a toast without room).
            shell.toggleViewerMaximize()
            return ok(["mode": model.filePanel.mode.rawValue, "over": model.filePanel.showsOver, "cramped": model.filePanel.cramped])
        case "files_panel":
            // The right sidebar and its Files tab (stand-in for its button and the segment).
            if let v = req["inspector"] as? Bool { model.window.inspectorVisible = v }
            if let t = req["tree"] as? Bool { model.filePanel.treeOpen = t }
            if let t = (req["sidebar"] as? String).flatMap(SidebarTab.init(rawValue:)) { model.filePanel.sidebarTab = t }
            shell.syncFiles()
            return ok()
        case "files_ownership":
            guard let o = (req["value"] as? String).flatMap(FileTabsOwnership.init(rawValue:)) else { return fail("no value") }
            let ref = model.window.selectedWorkspace
            model.filePanel.setOwnership(o, machineId: ref?.machineId, workspaceId: ref?.workspaceId,
                                         tabId: model.displayedTab?.id, tabsOfWorkspace: model.tabs.map(\.id))
            shell.syncFiles()
            return ok(["ownership": model.filePanel.ownership.rawValue])
        case "capture_opens":
            // The browser a forwarded link opens in, observed: URLs recorded instead.
            if req["on"] as? Bool == false { ChatTestHooks.openURL = nil } else {
                OpenedURLs.shared.urls = []
                ChatTestHooks.openURL = { OpenedURLs.shared.urls.append($0.absoluteString) }
            }
            return ok()
        case "opened_urls":
            return ok(["urls": OpenedURLs.shared.urls])
        case "forwards":
            return ok(["forwards": model.forwards.forwards.map { f -> [String: Any] in
                var s = "active"
                switch f.state {
                case .starting: s = "starting"
                case .active: s = "active"
                case .reconnecting: s = "reconnecting"
                case .stopped: s = "stopped"
                case .failed(let r): s = "failed:" + r
                }
                return ["id": f.id, "machine": f.machineId, "remote_port": Int(f.remotePort), "local_port": Int(f.localPort), "local_url": f.localUrl,
                        "state": s, "open": Int(f.openConnections), "total": Int(f.totalConnections), "bytes": Int(f.bytesIn + f.bytesOut),
                        "last_error": f.lastErrorCode ?? "", "via_relay": model.forwards.viaRelay(f)]
            }])
        // A forward as a link's Open Through Forward makes it (also a second one, for the popover).
        case "forward_open":
            guard let u = req["url"] as? String, let m = req["machine"] as? String else { return fail("url and machine") }
            Task { _ = await model.forwards.open(u, machineId: m) }
            return ok()
        case "forward_stop":
            if let id = req["id"] as? String { model.forwards.stop(id) } else { model.forwards.stopAll() }
            return ok(["left": model.forwards.forwards.count])
        case "stub_pick":
            // The next "+" attaches these files instead of showing the file picker.
            ChatTestHooks.pickPaths = req["paths"] as? [String]
            return ok()
        case "stub_save":
            ChatTestHooks.savePath = req["path"] as? String
            return ok()
        case "changes_open":
            // A click on a Changes row, without the pointer (the checks also click rows).
            guard let c = shell.changes, let path = req["path"] as? String,
                  let f = c.files.first(where: { f in f.path == path && ((req["section"] as? String).map { f.section == $0 } ?? true) })
            else { return fail("no such change") }
            shell.openChange(f, pinned: req["pinned"] as? Bool ?? false)
            return ok(["section": f.section])
        case "changes_comparison":
            guard let c = shell.changes, let v = req["value"] as? String else { return fail("no changes") }
            c.setComparison(v)
            model.filePanel.setComparison(v, machineId: c.machineId, workspaceId: c.workspaceId)
            return ok()
        case "changes_reload":
            shell.changes?.reload()
            return ok()
        case "files_tree":
            guard let path = req["path"] as? String, let t = shell.fileTree else { return fail("no tree") }
            if req["expand"] as? Bool == false { t.collapse(path) } else { t.expand(path) }
            return ok()
        case "viewer_eval":
            guard let js = req["js"] as? String, let tag = req["tag"] as? String, let v = shell.viewerStorage else { return fail("no viewer") }
            ChatEvalResults.shared.values[tag] = nil
            Task { @MainActor in ChatEvalResults.shared.values[tag] = await v.evaluate(js) }
            return ok()
        case "viewer_focus":
            guard let v = shell.viewerStorage else { return fail("no viewer") }
            v.webView.window?.makeFirstResponder(v.webView)
            return ok(["has_keyboard": (v.webView as? ViewerWKWebView)?.hasKeyboard ?? false])
        case "viewer_media":
            // The player over the viewer's page (ChatHost `mediaDebug`) and its place on the screen; with "controls",
            // AVKit's controls as accessibility has them; the media streams the client opened (FaultClient).
            guard let v = shell.viewerStorage else { return fail("no viewer") }
            var out = v.mediaDebug
            out["rect"] = v.mediaPlayerView.flatMap { StateDump.viewRect($0) } ?? []
            if req["controls"] as? Bool == true { out["controls"] = v.mediaControls }
            out["streams"] = env.fault?.streams.snapshot ?? [:]
            return ok(out)
        case "chat_result":
            guard let tag = req["tag"] as? String else { return fail("no tag") }
            if let v = ChatEvalResults.shared.values[tag] { return ok(["done": true, "value": v]) }
            return ok(["done": false])
        case "devices":
            // Settings › Hub and Devices as the app holds them.
            guard let d = model.deviceStore else { return ok(["store": false]) }
            if req["refresh"] as? Bool == true { Task { await d.refresh() } }
            let h = d.hub
            var phase = "none", payloadLength = 0, expires = 0.0, relayLine = ""
            if let f = d.addFlow {
                switch f.phase {
                case .choose: phase = "choose"
                case .allowConnections: phase = "allow"
                case .starting: phase = "starting"
                case .showing(let c):
                    phase = "showing"; payloadLength = c.payload.count; expires = c.expiresAt.timeIntervalSince1970
                    relayLine = f.relayLine(c) ?? ""
                case .approval: phase = "approval"
                case .declined(let r): phase = "declined:" + r
                case .paired: phase = "paired"
                case .expired: phase = "expired"
                case .failed(let p): phase = "failed:" + p.code
                }
            }
            return ok(["store": true, "loaded": d.loaded, "busy": d.busy, "problem": d.problem?.code ?? "",
                       "hub": ["running": h.running, "version": h.version, "gateway_id": h.gatewayId, "listening": h.listening,
                               "listen_error": h.listenError ?? "", "port": h.port, "addresses": h.addresses,
                               "connected": h.connectedDevices, "paired": h.pairedDevices,
                               "relay_configured": h.relayConfigured, "relay": h.relay.rawValue, "has_relay": h.hasRelay] as [String: Any],
                       "login_item": ["enabled": d.loginItem.enabled, "up_to_date": d.loginItem.upToDate],
                       "revision": d.revision,
                       "devices": d.devices.map { ["id": $0.id, "name": $0.name, "kind": $0.kind, "permission": $0.permission.rawValue,
                                                   "revoked": $0.revoked, "connected_via": $0.connectedVia,
                                                   "last_via": $0.lastVia ?? "", "status": $0.status()] as [String: Any] },
                       "machines": d.machines.map { ["id": $0.id, "label": $0.label, "name": model.machineName($0),
                                                     "revision": $0.revision ?? -1, "online": $0.online,
                                                     "error": $0.error ?? "", "direct_enabled": $0.directEnabled,
                                                     "listening": $0.listening, "addresses": $0.addresses] as [String: Any] },
                       "add": ["phase": phase, "payload_length": payloadLength, "expires": expires, "relay_line": relayLine,
                               "renaming": d.renaming?.name ?? "", "revoking": d.revoking?.name ?? ""] as [String: Any]])
        case "relay":
            // Settings › Remote Access as the app holds it; never the credential.
            guard let r = model.remoteAccess else { return ok(["store": false]) }
            if req["refresh"] as? Bool == true { Task { await r.refresh() } }
            let st = r.setting
            let status: String = switch r.status {
            case .notSetUp: "not_set_up"
            case .waiting: "waiting"
            case .notAcceptedYet: "not_accepted_yet"
            case .connected: "connected"
            case .problem: "problem"
            }
            return ok(["store": true, "loaded": r.loaded, "busy": r.busy, "problem": r.problem?.code ?? "",
                       "problem_message": r.problem?.message ?? "", "problem_remedy": r.problem?.remedy ?? "",
                       "summary": r.summary, "status": status, "status_text": r.statusText,
                       "configured": st.configured, "pending": st.pending, "rotating": st.rotating,
                       "link": st.link.rawValue, "error": st.error ?? "", "host": st.host ?? "", "url": st.url ?? "",
                       "confirming_removal": r.confirmingRemoval,
                       "kind": r.kind.rawValue, "role": r.role.rawValue, "stored_role": st.role.rawValue,
                       "link_text": r.linkText, "upgrade_due": r.upgradeDue,
                       "prompt": r.prompt.map { ["text": $0.prompt, "task": $0.task, "guide": $0.guide ?? "",
                                                 "section": $0.section ?? "", "ask_user": $0.askUser] as [String: Any] } ?? [:],
                       "guide": r.guide ?? "", "guide_link": r.guideLink?.absoluteString ?? "", "send_to_operator": r.sendToOperator ?? "",
                       "manual_check": r.manualCheck.map { ["accepted": $0.credentialAccepted, "version": $0.version] as [String: Any] } ?? [:],
                       "check": r.lastCheck.map { ["version": $0.version, "compatible": $0.compatible, "status": $0.status ?? "",
                                                   "refusal_message": $0.refusalMessage ?? "",
                                                   "accepted": $0.credentialAccepted, "kind": $0.kind.rawValue] as [String: Any] } ?? [:],
                       "removal": r.lastRemoval.map { ["reminder": $0.reminder] as [String: Any] } ?? [:],
                       "binary_error": st.selfhost?.binaryError ?? "",
                       "kit_dir": st.selfhost?.kitDir ?? ""])
        case "relay_act":
            // Stand-ins for the page's controls (the walkthrough clicks them when the pointer works): the fields,
            // the kind and role switches and the buttons.
            guard let r = model.remoteAccess else { return fail("no relay store") }
            var typed = false
            if let u = req["url"] as? String { r.urlText = u; typed = true }
            if let ssh = req["ssh"] as? String { r.sshText = ssh; typed = true }
            if let a = req["arch"] as? String { r.arch = a; typed = true }
            if let m = req["manual_url"] as? String { r.manualURL = m }
            let action = req["action"] as? String ?? ""
            Task {
                switch action {
                case "cloudflare": await r.choose(kind: .cloudflare)
                case "selfhost": await r.choose(kind: .selfhost)
                case "operator": await r.choose(role: .operator)
                case "member": await r.choose(role: .member)
                case "prompt": await r.makePrompt()
                case "check": await r.check()
                case "manual_check": await r.checkManual()
                case "use": await r.useManual()
                case "rotate": await r.beginRotation()
                case "finish": await r.finishRotation()
                case "prompt_rotate": await r.taskPrompt("rotate")
                case "prompt_upgrade": await r.taskPrompt("upgrade")
                case "prompt_remove": await r.taskPrompt("remove")
                case "remove": r.askRemoval(); await r.confirmRemoval()
                case "ask_remove": r.askRemoval()
                case "refresh": await r.refresh(autoCheck: true)
                default: if typed { await r.makePrompt() }
                }
            }
            return ok()
        case "add_device_qr":
            // The QR code the open Add Device sheet shows, as the PNG it is
            // drawn from (the Simulator pairing check puts it into the
            // simulated iPhone's photos). The payload text is not returned.
            guard let flow = model.deviceStore?.addFlow, case .showing(let code) = flow.phase else { return fail("no code shown") }
            guard let path = req["path"] as? String, let png = QRCode.pngData(for: code.payload, scale: 12) else { return fail("no path or png") }
            do { try png.write(to: URL(fileURLWithPath: path), options: .atomic) } catch { return fail("\(error)") }
            return ok(["bytes": png.count])
        case "refresh_machines":
            // Re-reads the added machines now (the app reads them when the hub's list changes).
            guard let store = model.machineStore else { return fail("no built-in hub") }
            Task { await store.refresh() }
            return ok()
        case "updates":
            // The app's update (UpdateStore): "act" check | notes | install, then its state.
            guard let u = model.updates else { return ok(["enabled": false]) }
            switch req["act"] as? String ?? "" {
            case "check": u.checkNow()
            case "notes": u.openNotes()
            case "install": u.install()
            default: break
            }
            var phase = "\(u.phase)"
            if let i = phase.firstIndex(of: "(") { phase = String(phase[..<i]) }
            return ok(["enabled": true, "feed": u.feed.absoluteString, "version": u.version, "build": u.build,
                       "phase": phase, "offer_version": u.phase.offer?.version ?? "", "offer_build": u.phase.offer?.build ?? "",
                       "notes": u.phase.offer?.notes ?? "", "button": u.showsButton, "notes_open": u.showsNotes,
                       "check": u.checkAutomatically, "download": u.downloadAutomatically,
                       "error": { if case .failed(let m) = u.phase { m } else { "" } }()])
        case "ping":
            // The pid: the scripts stop only the app they started.
            return ok(["pid": Int(ProcessInfo.processInfo.processIdentifier)])
        case "state":
            return ok(StateDump.dump(shell))
        case "screen":
            guard let t = req["terminal"] as? String, let s = shell.surfaces.surface(t) else { return fail("no surface") }
            return ok(["text": s.screenText()])
        case "fault":
            // The next `count` submits of `kind` answer as `mode` (FaultClient).
            guard let f = env.fault, let kind = req["kind"] as? String else { return fail("no fault client") }
            f.inject(kind: kind, mode: req["mode"] as? String ?? "pending", count: req["count"] as? Int ?? 1)
            return ok()
        case "hide_capability":
            // Removes a capability from every runtime's catalog (the entry is hidden, not disabled).
            guard let f = env.fault, let cap = req["capability"] as? String else { return fail("no fault client") }
            f.hide(capability: cap, hidden: req["hidden"] as? Bool ?? true)
            model.refreshAll()
            return ok()
        case "fake_launchers":
            // Every runtime lists these agents (`launchers`: [{agent, name}]); without `launchers`, its own again.
            guard let f = env.fault else { return fail("no fault client") }
            let launchers = (req["launchers"] as? [[String: Any]])?.compactMap { d -> LauncherInfo? in
                guard let agent = d["agent"] as? String else { return nil }
                return LauncherInfo(agent: agent, name: d["name"] as? String ?? agent)
            }
            f.fake(launchers: launchers)
            model.refreshAll()
            return ok()
        case "fake_usage":
            // The usage readings are these (`providers`: [{agent, index, account, machine, windows: [{window, used,
            // resets_in_s}]}], each an assigned agent's meter: the footer shows it whatever runs); without `providers`,
            // its own again.
            guard let f = env.fault else { return fail("no fault client") }
            let now = Date()
            let usage = (req["providers"] as? [[String: Any]])?.enumerated().compactMap { i, d -> ProviderUsageInfo? in
                guard let agent = d["agent"] as? String else { return nil }
                let windows = (d["windows"] as? [[String: Any]] ?? []).compactMap { w -> RateLimitWindowInfo? in
                    guard let name = w["window"] as? String else { return nil }
                    return RateLimitWindowInfo(window: name, usedPercent: w["used"] as? Double,
                                               resetsAt: (w["resets_in_s"] as? Double).map { now.addingTimeInterval($0) }, observedAt: now)
                }
                return ProviderUsageInfo(machineId: d["machine"] as? String ?? "", agentKind: agent, windows: windows, observedAt: now,
                                         detail: AccountMeterDetail(index: d["index"] as? Int ?? i, agentName: agent,
                                                                    label: d["account"] as? String, status: "ok", readAt: now))
            }
            f.fake(usage: usage)
            model.refreshAll()
            return ok()
        case "fake_account_usage":
            // Account usage reads as this (`agents`: [{kind, name, machine, interval_s, status, accounts: [{label, plan,
            // windows: [{window, used, resets_in_s, period_s, group, group_name}]}]}], each assigned to its machine and
            // read now; `writable`: this device may change the settings); without `agents`, its own again.
            guard let f = env.fault else { return fail("no fault client") }
            let now = Date()
            let info = (req["agents"] as? [[String: Any]]).map { agents in
                AccountUsageInfo(agents: agents.compactMap { a -> AgentAccountUsageInfo? in
                    guard let kind = a["kind"] as? String else { return nil }
                    let accounts = (a["accounts"] as? [[String: Any]] ?? []).map { acc in
                        UsageAccountInfo(label: acc["label"] as? String, plan: acc["plan"] as? String,
                                         windows: (acc["windows"] as? [[String: Any]] ?? []).compactMap { w -> RateLimitWindowInfo? in
                                             guard let name = w["window"] as? String else { return nil }
                                             return RateLimitWindowInfo(window: name, usedPercent: w["used"] as? Double,
                                                                        resetsAt: (w["resets_in_s"] as? Double).map { now.addingTimeInterval($0) },
                                                                        observedAt: now, group: w["group"] as? String,
                                                                        groupName: w["group_name"] as? String, period: w["period_s"] as? Double)
                                         })
                    }
                    return AgentAccountUsageInfo(kind: kind, name: a["name"] as? String ?? kind,
                                                 assignment: UsageAssignmentInfo(agent: kind, machineId: a["machine"] as? String ?? "",
                                                                                 intervalS: a["interval_s"] as? Int ?? 600),
                                                 reading: AgentUsageReadingInfo(status: a["status"] as? String ?? "ok", attemptedAt: now,
                                                                                readAt: now, accounts: accounts))
                }, writable: req["writable"] as? Bool ?? false)
            }
            f.fake(accountUsage: info)
            model.refreshAll()
            return ok()
        case "agent_settings":
            // Settings › Agents in this app's preferences: `reset` to the defaults, `choose_agent`, `offered` {agent: on},
            // `order` (the rows as Settings shows them). The reply: the settings, and the tiles a create offers in the
            // selected workspace.
            var s = req["reset"] as? Bool == true ? AgentLaunchSettings() : model.launches.settings
            if let choose = req["choose_agent"] as? Bool { s.chooseAgent = choose }
            for (agent, on) in req["offered"] as? [String: Bool] ?? [:] { s.update(agent) { $0.offered = on } }
            if let order = req["order"] as? [String] { s.reorder(order) }
            model.launches.settings = s
            let tiles = model.selectedWorkspace.map { w in
                model.agentTiles(machineId: model.window.selectedWorkspace?.machineId ?? "", runtimeId: w.runtimeId).map(\.id)
            } ?? []
            return ok(["choose_agent": s.chooseAgent, "entries": s.entries.map { ["agent": $0.agent, "offered": $0.offered] as [String: Any] },
                       "tiles": tiles])
        case "menus":
            // The real main menu as AppKit has it: titles, key equivalents, enabled and hidden states.
            func items(_ menu: NSMenu) -> [[String: Any]] {
                menu.items.map { i -> [String: Any] in
                    var d: [String: Any] = ["title": i.title, "key": i.keyEquivalent, "mods": i.keyEquivalentModifierMask.rawValue,
                                            "enabled": i.isEnabled, "hidden": i.isHidden, "separator": i.isSeparatorItem,
                                            "alternate": i.isAlternate, "tooltip": i.toolTip ?? ""]
                    if let sub = i.submenu { d["items"] = items(sub) }
                    return d
                }
            }
            // SwiftUI rebuilds its menus when they are about to open: ask for that first.
            for item in NSApp.mainMenu?.items ?? [] {
                if let sub = item.submenu { sub.delegate?.menuNeedsUpdate?(sub); sub.update() }
            }
            NSApp.mainMenu?.update()

            return ok(["menus": NSApp.mainMenu.map(items) ?? []])
        case "menu_perform":
            // Stand-in for clicking the menu bar (the session daemon cannot reach it): a path of titles.
            guard let path = req["path"] as? [String], var menu = NSApp.mainMenu else { return fail("no path") }
            var item: NSMenuItem?
            for (n, title) in path.enumerated() {
                guard let i = menu.items.first(where: { $0.title == title }) else { return fail("no item \(title)") }
                item = i
                if n < path.count - 1 { guard let s = i.submenu else { return fail("no submenu \(title)") }; menu = s }
            }
            guard let item, item.isEnabled, let m = item.menu else { return fail("disabled") }
            m.performActionForItem(at: m.index(of: item))
            return ok()
        case "dismiss_toasts":
            // Hygiene between walkthrough sections (stand-in: toasts are dismissed by × in the UI).
            for t in model.commands.toasts.toasts { model.commands.toasts.dismiss(t.id) }
            return ok()
        case "select_row":

            guard let id = req["id"] as? String, model.sidebar.tree.row(id) != nil else { return fail("no row") }
            model.select(rowId: id)
            return ok()
        case "select_tab":
            // A tab of the selected workspace without a click (a read-only
            // check synthesizes no input at all).
            guard let id = req["id"] as? String, let tab = model.tabs.first(where: { $0.id == id }) else { return fail("no tab") }
            model.selectTab(tab)
            return ok()
        // Maximise or restore a pane of the selected workspace (⇧⌘↩ on it) without focusing it by a click.
        case "pane_maximize":
            guard let p = req["pane"] as? String, let m = model.window.selectedWorkspace?.machineId else { return fail("no pane") }
            model.toggleMaximize(m, p)
            return ok()
        case "insert_text":
            // Stand-in for typing into a text field (a GUI test driver's input
            // backend may not type into one): the field editor
            // inserts the text as typing does (replacing the selection), through
            // the text system, its delegate and the field's binding.
            guard let tv = NSApp.keyWindow?.firstResponder as? NSTextView, tv.isFieldEditor,
                  let text = req["text"] as? String else { return fail("no field editor") }
            tv.insertText(text, replacementRange: tv.selectedRange())
            return ok()
        case "hit_test":
            // Which AppKit views a click at a screen point (top-left points) reaches.
            let h = NSScreen.screens.first?.frame.height ?? 0
            let p = NSPoint(x: req["x"] as? Double ?? 0, y: h - (req["y"] as? Double ?? 0))
            // The app's frontmost window at that point (a sheet, Settings), else the main window.
            guard let w = NSApp.orderedWindows.first(where: { $0.isVisible && $0.frame.contains(p) }) ?? shell.window,
                  let content = w.contentView, let frame = w.contentView?.superview else { return fail("no window") }
            let inWindow = w.convertPoint(fromScreen: p)
            var chain: [String] = []
            var v = frame.hitTest(frame.convert(inWindow, from: nil))
            while let view = v, chain.count < 12 { chain.append(String(describing: type(of: view))); v = view.superview }
            return ok(["chain": chain, "content_flipped": content.isFlipped])
        case "full_screen":
            // Enter or leave full screen (the walkthrough's full-screen check).
            let want = req["on"] as? Bool ?? true
            if let w = shell.window, w.styleMask.contains(.fullScreen) != want { w.toggleFullScreen(nil) }
            return ok()
        case "window_size":
            let w = req["w"] as? Double ?? 1120, h = req["h"] as? Double ?? 740
            shell.window?.setContentSize(NSSize(width: w, height: h))
            return ok()
        case "window_origin":
            let x = req["x"] as? Double ?? 0, y = req["y"] as? Double ?? 0
            if let w = shell.window, let screen = w.screen ?? NSScreen.main {
                w.setFrameTopLeftPoint(NSPoint(x: x, y: screen.frame.height - y))
            }
            return ok()
        case "appearance":
            // A stand-in for the system's appearance ("light", "dark"; anything else: the system's
            // own): System resolves to it, an explicit theme stays (`AppAppearance.fakedSystem`).
            AppAppearance.fakedSystem = (req["name"] as? String).flatMap(ThemeAppearance.init(rawValue:))
            return ok()
        case "panel_png":
            // The toast panel's content rendered by the app itself (evidence): the
            // session daemon's screen capture leaves this borderless panel out.
            guard let v = shell.toastWindow?.contentView, v.bounds.width > 1,
                  let rep = v.bitmapImageRepForCachingDisplay(in: v.bounds) else { return fail("no panel") }
            v.cacheDisplay(in: v.bounds, to: rep)
            guard let png = rep.representation(using: .png, properties: [:]) else { return fail("no png") }
            return ok(["png": png.base64EncodedString()])
        case "glass":
            // Settings › Appearance › Glass appearance (the evidence shots of Light and Strong).
            UserDefaults.standard.set(req["name"] as? String ?? "standard", forKey: "glassAppearance")
            return ok()
        // The private test pasteboard (YahuiPasteboard): what the app copied, and a value to start from.
        case "pasteboard_get":
            return ok(["text": NSPasteboard.yahui.string(forType: .string) ?? "",
                       "types": (NSPasteboard.yahui.types ?? []).map(\.rawValue)])
        case "pasteboard_set":
            NSPasteboard.yahui.clearContents()
            NSPasteboard.yahui.setString(req["text"] as? String ?? "", forType: .string)
            return ok()
        case "activate":
            NSApp.activate()
            shell.window?.makeKeyAndOrderFront(nil)
            return ok()
        case "windows":
            return ok(["windows": NSApp.windows.map { w -> [String: Any] in
                ["class": String(describing: type(of: w)), "title": w.title, "visible": w.isVisible,
                 "frame": [w.frame.minX, w.frame.minY, w.frame.width, w.frame.height], "key": w.isKeyWindow,
                 "id": StateDump.windowName(w, shell, unnamed: "")]
            }, "active": NSApp.isActive, "policy": NSApp.activationPolicy().rawValue,
               "screen_height": NSScreen.screens.first?.frame.height ?? 0,
               "front": NSApp.orderedWindows.filter(\.isVisible).map { StateDump.windowName($0, shell) }])
        case "hide":
            NSApp.hide(nil)
            return ok()
        case "unhide":
            NSApp.unhide(nil)
            return ok()
        case "quit":
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { NSApp.terminate(nil) }
            return ok()
        default:
            return PerfChannel.handle(req["op"] as? String ?? "", req, env) ?? fail("unknown op")
        }
    }
}

/// Results of `chat_eval` by tag (page expressions answer asynchronously).
/// What the app would have opened in the browser (capture_opens).
@MainActor final class OpenedURLs {
    static let shared = OpenedURLs()
    var urls: [String] = []
}

@MainActor final class ChatEvalResults {
    static let shared = ChatEvalResults()
    var values: [String: String] = [:]
}

/// The app's own state, as the checks read it (screen rectangles are
/// top-left screen points, what the session daemon clicks).
@MainActor enum StateDump {
    /// The Changes tab's model.
    @MainActor static func changesDump(_ c: ChangesModel) -> [String: Any] {
        let s = c.status
        var out: [String: Any] = ["machine": c.machineId, "workspace": c.workspaceId, "comparison": c.comparison, "loading": c.loading,
                                  "failure": c.failure?.code ?? "", "failure_message": c.failure?.message ?? "",
                                  "selection": c.selection ?? "", "serial": c.serial]
        out["status_comparison"] = s?.comparison ?? ""
        out["stamp"] = s?.stamp ?? ""
        out["branch"] = s?.repo.branch ?? ""
        out["detached"] = s?.repo.detached ?? false
        out["operation"] = s?.repo.operation ?? ""
        out["base"] = s?.base.ref ?? ""
        out["merge_base"] = s?.base.mergeBase ?? ""
        out["truncated"] = s?.truncated ?? false
        out["first_paint_ms"] = c.firstPaint.map { $0.timeIntervalSince(c.started) * 1000 } ?? -1
        if let k = s?.counts {
            let counts: [String: UInt64] = ["uncommitted": k.uncommitted, "conflicted": k.conflicted, "staged": k.staged,
                                            "unstaged": k.unstaged, "untracked": k.untracked, "branch": k.branch ?? 0]
            out["counts"] = counts
        }
        var sections: [[String: Any]] = []
        for sec in c.sections {
            var rows: [[String: Any]] = []
            for f in sec.files.prefix(60) {
                let row: [String: Any] = ["path": f.path, "status": f.status, "letter": f.letter, "additions": f.additions ?? 0,
                                          "deletions": f.deletions ?? 0, "binary": f.binary, "old_path": f.oldPath ?? ""]
                rows.append(row)
            }
            sections.append(["section": sec.section, "files": rows])
        }
        out["sections"] = sections
        return out
    }

    static func screenRect(_ r: CGRect, in window: NSWindow?) -> [Double]? {
        guard let window, let cv = window.contentView else { return nil }
        // SwiftUI's global frames are top-left in the content view.
        let local = cv.isFlipped ? NSRect(x: r.minX, y: r.minY, width: r.width, height: r.height)
            : NSRect(x: r.minX, y: cv.bounds.height - r.maxY, width: r.width, height: r.height)
        let s = window.convertToScreen(cv.convert(local, to: nil))
        let h = NSScreen.screens.first?.frame.height ?? s.maxY
        return [s.minX, h - s.maxY, s.width, s.height].map { (Double($0) * 10).rounded() / 10 }
    }

    static func viewRect(_ v: NSView) -> [Double]? {
        guard let w = v.window else { return nil }
        let s = w.convertToScreen(v.convert(v.bounds, to: nil))
        let h = NSScreen.screens.first?.frame.height ?? s.maxY
        return [s.minX, h - s.maxY, s.width, s.height].map { (Double($0) * 10).rounded() / 10 }
    }

    static func layoutText(_ t: LayoutTree?) -> String {
        guard let t else { return "empty" }
        switch t {
        case .pane(let id): return id
        case let .split(axis, ratio, a, b): return "\(axis.rawValue)(\(String(format: "%.3f", ratio)), \(layoutText(a)), \(layoutText(b)))"
        }
    }

    /// What Settings › Machines draws of a machine's versions (`MachineVersions`): the line, each part's tone
    /// (`current`, `not_current`, `attention`), the remedies; and what it is made from.
    static func versions(_ m: MachineInfo, _ model: AppModel) -> [String: Any] {
        let v = MachineVersions.of(machine: m, name: model.machineName(m.id), runtimes: model.catalog.runtimes(m.id),
                                   hubs: model.connection.hubs, device: .mac)
        return ["line": v.text, "parts": v.parts.map(\.text), "tones": v.parts.map(\.tone.rawValue), "remedies": v.remedies,
                "gateway_version": m.gatewayVersion ?? "", "too_old": m.tooOld,
                "backend_versions": model.catalog.runtimes(m.id).map { ["backend": $0.backend, "version": $0.backendVersion ?? "",
                                                                         "live": $0.live] as [String: Any] }]
    }

    static func dump(_ shell: Shell) -> [String: Any] {
        let model = shell.model, window = shell.window
        var out: [String: Any] = [:]
        out["phase"] = "\(model.connection.phase)"
        out["refreshes"] = model.refreshCount
        out["refresh_ms"] = [model.refreshMs.last, model.refreshMs.max]
        out["hubs"] = model.connection.hubs.map { ["gateway": $0.gatewayId, "connected": $0.connected] as [String: Any] }
        out["machines"] = model.connection.machines.map {
            ["id": $0.id, "label": $0.label, "name": $0.name, "herdr_name": $0.herdrName ?? "",
             "reachable": $0.reachable, "needs_upgrade": $0.needsUpgrade,
             "read_only": $0.readOnly, "hub_key": $0.hubKey ?? "", "activity": $0.activity ?? "",
             "last_error": $0.lastError ?? "", "versions": versions($0, model)] as [String: Any]
        }
        out["hub_problem"] = model.hubProblem.map { ["code": $0.code, "message": $0.message, "remedy": $0.remedy] } ?? [:]
        if let store = model.machineStore {
            func add(_ a: AddMachineFlow) -> [String: Any] {
                var phase = "\(a.phase)", problem: [String: Any] = [:]
                if case .failed(let p) = a.phase { phase = "failed"; problem = ["code": p.code, "message": p.message, "remedy": p.remedy] }
                if case .added = a.phase { phase = "added" }
                let profiles: [[String: Any]] = a.profiles.map { p in
                    var st = "", why = ""
                    switch a.state(of: p) {
                    case .addable: st = "addable"
                    case .adding: st = "adding"
                    case .added: st = "added"
                    case .unsupported(let r): st = "unsupported"; why = r
                    }
                    return ["id": p.id, "label": p.label, "target": p.target, "session": p.session,
                            "enabled_in_herdr": p.enabledInHerdr, "state": st, "reason": why]
                }
                return ["phase": phase, "target": a.target, "label": a.label, "problem": problem,
                        "steps": a.steps.map(\.step), "disabled_reason": a.disabledReason ?? "",
                        "profiles": profiles, "profiles_loaded": a.profilesLoaded]
            }
            var setup: [String: Any] = [
                "loaded": store.loaded,
                "managed": store.machines.map { m -> [String: Any] in
                    ["id": m.id, "label": m.label, "name": model.machineName(m), "can_rename": model.canRename(m),
                     "this_mac": m.isThisMac, "target": m.target ?? "",
                     "status": "\(MachineLinkStatus.of(m, in: model.connection))"]
                },
                "notice": store.notice ?? "", "removing": store.removing?.id ?? "", "busy": Array(store.busy)
            ]
            if let f = store.setup {
                var thisMac = "\(f.thisMac)", problem: [String: Any] = [:]
                switch f.thisMac {
                case .missing(let p): thisMac = "missing"; problem = ["code": p.code, "message": p.message, "remedy": p.remedy]
                case .failed(let p): thisMac = "failed"; problem = ["code": p.code, "message": p.message, "remedy": p.remedy]
                default: break
                }
                var flow: [String: Any] = ["page": "\(f.page)", "this_mac": thisMac, "problem": problem]
                if let a = f.add { flow["add"] = add(a) }
                setup["flow"] = flow
            }
            if let a = store.addFlow, store.setup == nil { setup["add_sheet"] = add(a) }
            out["setup"] = setup
        }
        var rows: [[String: Any]] = []
        func visit(_ r: SidebarRow, _ depth: Int, _ section: String, _ parent: String = "") {
            // Status and attention as the row draws them: rolled up when collapsed, its own when expanded.
            let shown = r.shown(expanded: !r.children.isEmpty && !model.sidebar.isCollapsed(r.id))
            rows.append(["id": r.id, "parent": parent, "linked_worktree": r.linkedWorktree, "subtitle": r.subtitle ?? "", "kind": r.kind.rawValue, "title": r.title, "machine_id": r.machineId ?? "",
                         "workspace_id": r.workspaceId ?? "", "terminal_id": r.terminalId ?? "", "backend": r.backend ?? "",
                         "depth": depth, "section": section, "disabled": r.disabled, "reachable": r.reachable,
                         "stale": r.stale, "upgrade_required": r.upgradeRequired, "collapsed": r.collapsed,
                         "attention": shown.status?.attention ?? false, "attention_count": shown.attentionCount,
                         // As the row draws it (a watched conversation still working reads working).
                         "status": model.withLiveStatus(shown).status?.state ?? "",
                         // An Agents row of a muted agent: the muted glyph, no status.
                         "muted": r.muted])
            for c in r.children { visit(c, depth + 1, section, r.id) }
        }
        model.sidebar.tree.sharedProjects.forEach { visit($0, 0, "projects") }
        model.sidebar.tree.machines.forEach { visit($0, 0, "machines") }
        model.sidebar.tree.agents.forEach { visit($0, 0, "agents") }
        out["sidebar"] = rows
        let tab = model.displayedTab
        out["selection"] = [
            "row": model.window.selectedRowId ?? "", "machine": model.window.selectedWorkspace?.machineId ?? "",
            "workspace": model.window.selectedWorkspace?.workspaceId ?? "", "workspace_label": model.selectedWorkspace?.label ?? "",
            "runtime_backend": model.selectedRuntime?.backend ?? "",
            "tab": tab?.id ?? "", "tab_label": tab?.label ?? "",
            "focused_pane": tab.flatMap { model.window.focusedPane(in: $0) } ?? "",
            // The pane shown alone; this window's own maximize; Herdr's zoom (shared).
            "maximized_pane": tab.flatMap { model.shownAlone(in: $0) } ?? "",
            "local_maximized_pane": tab.flatMap { model.maximize(in: $0).local } ?? "",
            "herdr_zoomed_pane": tab.flatMap { model.maximize(in: $0).shared } ?? "",
            "herdr_zoom_note": tab.flatMap { model.herdrZoomNote($0) } ?? ""
        ] as [String: Any]
        out["tabs"] = model.tabs.map { t -> [String: Any] in
            // The tab's mute and its capsule's mark (`TabMark`): "" for none; `mark_muted`: the muted glyph.
            let mark = TabMark.of(t, in: model.displayedCatalog, model: model, machineId: model.window.selectedWorkspace?.machineId ?? "").mark
            return ["id": t.id, "label": t.label, "order": t.order, "panes": t.paneIds, "muted": t.muted,
                    "mark": mark?.state.rawValue ?? "", "mark_attention": mark?.attention ?? 0, "mark_muted": mark?.muted ?? false]
        }
        // What the client was told is drawn as chat (OnScreen.swift), as machine/conversation keys.
        out["on_screen"] = ["focused": model.onScreenTold?.focused?.key ?? "", "visible": model.onScreenTold?.visible.map(\.key) ?? []] as [String: Any]
        if let tab, let c = model.displayedCatalog {
            out["layout"] = layoutText(tab.layout)
            out["panes"] = tab.paneIds.map { id -> [String: Any] in
                let p = c.pane(id)
                let m = c.machineId
                let binding = model.chatBinding(m, id)
                var b: [String: Any] = [:]
                switch binding {
                case let .bound(conv, _, kind, name)?: b = ["state": "bound", "conversation": conv, "agent_kind": kind, "agent_name": name ?? ""]
                case let .unavailable(reason, remedies)?:
                    b = ["state": "unavailable", "reason": reason, "remedies": remedies.map { ["kind": $0.kind, "command": $0.command as Any] },
                         "toggle": model.canToggleChat(m, id).reason as Any]
                case nil: b = ["state": "none"]
                }
                // What the plate header and the sidebar say for it ("Needs approval": a pending request outranks Herdr's word).
                let t = p?.terminalId.flatMap { c.terminal($0) }.map { model.withRequests($0, machineId: m) }
                // The plate header's mark (`StatusMark.pane`: a muted pane keeps its words, the muted glyph in the mark's place).
                let mark = StatusMark.pane(t)
                return ["pane": id, "terminal": p?.terminalId ?? "", "title": p?.title ?? (p?.terminalId.flatMap { c.terminal($0)?.label } ?? ""),
                        "mode": model.paneMode(m, id).rawValue, "chat_binding": b,
                        "status_text": mark?.text ?? "", "request_need": t?.request?.rawValue ?? "",
                        // The terminal's own mute (the pane menu's Unmute Pane); its effective one (own or its tab's).
                        "muted": t?.muted ?? false, "alerts_muted": t?.alertsMuted ?? false,
                        "mark_attention": mark?.attention ?? 0, "mark_muted": mark?.muted ?? false]
            }
            out["catalog_revision"] = c.revision
        }
        out["can"] = availabilityDump(model)
        func sessionDump(_ s: TabTerminalSession) -> [String: Any] {
            let phase: String = switch s.phase {
            case .idle: "idle"
            case .opening: "opening"
            case .open: "open"
            case .ended(let code, let m): "ended \(code): \(m)"
            }
            return [
                "tab": s.tabId, "machine": s.machineId, "phase": phase, "mode": s.mode?.rawValue ?? "", "view_id": s.viewId ?? "",
                "recoveries": s.recoveries, "resets": s.resets, "opens": s.opens, "connected": s.connected,
                "size": s.size.map { [$0.cols, $0.rows] } ?? [],
                "members": s.members.map { ["terminal": $0.terminalId, "cols": $0.cols ?? 0, "rows": $0.rows ?? 0] as [String: Any] },
                "surface_ids": s.surfaceIds, "outputs": s.outputs, "inputs_sent": s.inputsSent,
                "inputs_dropped": s.inputsDropped, "resizes_sent": s.resizesSent,
                "focused_terminal": s.focusedTerminal ?? "",
                "hidden": s.hidden, "hides": s.hides, "shows": s.shows, "can_hide": s.canHide
            ] as [String: Any]
        }
        if let s = shell.pool.current { out["session"] = sessionDump(s) }
        // The layout's holds and the size reports waiting for its rest (`LayoutRest`).
        out["layout_holds"] = LayoutRest.shared.holdCount
        out["layout_waiting"] = LayoutRest.shared.waitingReports
        // Views of tabs not shown that stay connected, least recently shown first.
        out["hidden_sessions"] = shell.pool.hidden.map(sessionDump)
        out["sessions_closed"] = shell.pool.closedSessions
        out["sessions_evicted"] = shell.pool.evicted
        let responder = window?.firstResponder
        func surfaceDump(_ h: HostedSurface) -> [String: Any] {
            let z = h.view.viewSize()
            return ["terminal": h.terminalId, "mode": h.mode.rawValue, "grid": h.grid.map { [$0.cols, $0.rows] } ?? [],
                    "view_cols": z?.cols ?? 0, "view_rows": z?.rows ?? 0, "rect": viewRect(h.view) ?? [],
                    "in_window": h.view.window != nil, "first_responder": responder === h.view, "fed": h.fed,
                    "frames": h.frames, "repaints": h.view.repaintCount, "drawn_focused": h.view.surfaceFocused,
                    "cursor_shown": h.cursorShown.map { $0 ? "shown" : "hidden" } ?? "", "sessions": h.sessions,
                    "selection": h.view.selectionText() ?? "", "mouse_reporting": h.view.mouseReporting,
                    "last_mouse": h.view.lastSemanticMouse, "hidden": h.hidden,
                    // The link under the pointer with ⌘ held (its plate's pill), and the pointing hand's cell rects over it.
                    "link_hover": h.linkHover.text ?? "", "link_pointer": h.view.linkPointer, "link_rects": h.view.linkCursorRects.count]
        }
        // The shown session's surfaces; surfaces of hidden views (connected,
        // taking output) and surfaces kept from closed views (their last
        // screens) apart.
        out["surfaces"] = shell.surfaces.all.filter { !shell.surfaces.isKept($0.terminalId) && !$0.hidden }.map(surfaceDump)
        out["hidden_surfaces"] = shell.surfaces.all.filter { $0.hidden }.map(surfaceDump)
        out["kept_surfaces"] = shell.surfaces.all.filter { shell.surfaces.isKept($0.terminalId) }.map(surfaceDump)
        // The app's cursor is the pointing hand (a terminal's link under the pointer with ⌘ held).
        out["pointing_hand"] = NSCursor.current == NSCursor.pointingHand
        var frames: [String: Any] = [:]
        for (k, r) in DebugFrames.shared.frames { if let s = screenRect(r, in: frameWindow(k, shell)) { frames[k] = s } }
        out["frames"] = frames
        // Project icons: which rows stand for a project with a remote, and what the store holds.
        let iconRows = model.sidebar.tree.allRows.compactMap { r in model.projectIconRemote(r).map { (r.title, $0) } }
        out["project_icons"] = ["store": model.projectIcons != nil, "enabled": model.projectIcons?.enabled() ?? false,
                                "requests": model.projectIcons?.requests ?? 0,
                                "owners": model.projectIcons.map { Array($0.images.keys) } ?? [String](),
                                "rows": Dictionary(iconRows, uniquingKeysWith: { a, _ in a })] as [String: Any]
        out["toasts"] = model.commands.toasts.toasts.map {
            ["id": $0.id, "message": $0.message, "level": "\($0.level)", "error": $0.isError,
             "actions": $0.actions.map(\.kind.rawValue), "counting_down": $0.dismissAt != nil] as [String: Any]
        }
        out["last_outcomes"] = model.commands.lastOutcome
        out["commands_log"] = model.commands.log.map { ["kind": $0.kind, "input": $0.input.jsonText, "target": $0.target.id] as [String: Any] }
        out["tracked"] = model.commands.tracked.map {
            ["kind": $0.intent.kind, "target": $0.intent.target.id, "target_kind": $0.intent.target.kind.rawValue,
             "state": "\($0.state)", "command_id": $0.commandId ?? ""] as [String: Any]
        }
        out["unconfirmed"] = model.commands.unconfirmed.map(\.id)
        out["dialogs"] = dialogsDump(model)
        out["focus_area"] = model.focusArea.rawValue
        out["app_icon"] = model.appIcon.value.rawValue
        out["dock_icon"] = AppIconMac.applied.map { $0.choice.rawValue + ($0.dark ? "-dark" : "") } ?? ""
        out["events"] = DebugFrames.shared.events
        out["events_total"] = DebugFrames.shared.eventsTotal
        out["chat_menu"] = ChatWKWebView.lastMenu
        out["chat_menu_message"] = ChatWKWebView.lastMenuMessage
        // The last pane context menu as it tracked (after AppKit's own additions were removed).
        out["context_menu"] = ContextMenuTidy.lastShown
        out["rename_focused"] = model.dialogs.renameFocused
        // Back / Forward: the entries' panes and the current index.
        out["history"] = ["panes": model.history.entries.map(\.paneId), "index": model.history.index]
        out["first_responder"] = window?.firstResponder.map { String(describing: type(of: $0)) } ?? ""
        // What accessibility reports as focused (input tools insert text there).
        out["ax_focused"] = (NSApp.accessibilityAttributeValue(.focusedUIElement) as AnyObject?).map { String(describing: type(of: $0)) } ?? ""
        // The key window's first responder when it is a view (a field editor: the text field being typed in).
        if let v = NSApp.keyWindow?.firstResponder as? NSView {
            out["first_responder_frame"] = viewRect(v) ?? []
            out["first_responder_class"] = String(describing: type(of: v))
        }
        out["key_window"] = NSApp.keyWindow.map { windowName($0, shell) } ?? ""
        if let s = window?.attachedSheet {
            out["sheet_window"] = ["class": String(describing: type(of: s)), "title": s.title]
        }
        out["ratio_preview"] = shell.ratioDrag.preview.map { "\($0.tabId) \($0.path) \($0.ratio)" } ?? ""
        out["ratio_sent"] = shell.ratioDrag.sent
        if let window {
            out["window"] = ["frame": viewRect(window.contentView!) ?? [], "key": window.isKeyWindow,
                             "visible": window.isVisible, "zoomed": window.isZoomed, "occluded": shell.windowOccluded, "hidden": shell.appHidden,
                             "full_screen": shell.windowFullScreen, "top_inset": shell.fullScreenTopInset,
                             "lights": shell.fullScreenLights.map { [$0.minX, $0.minY, $0.width, $0.height] } ?? [],
                             "appearance": window.effectiveAppearance.name.rawValue,
                             "content": [window.contentView!.bounds.width, window.contentView!.bounds.height]] as [String: Any]
        }
        out["columns"] = ColumnDebug.state.merging(["log": ColumnDebug.log]) { a, _ in a }
        out["traffic_lights"] = [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton].compactMap {
            window?.standardWindowButton($0).flatMap(viewRect)
        }
        // Where the sidebar draws its selection (the selected row's line), to compare with a click.
        out["list_selection"] = model.window.selectedRowId.flatMap { DebugFrames.shared.frames["row:\($0)"] }
            .flatMap { screenRect($0, in: window) } ?? []
        let rec = ShortcutRecording.shared
        out["shortcuts"] = [
            "recording": rec.command?.rawValue ?? "", "last": rec.last,
            "conflict": rec.conflict.map { ["chord": $0.chord.display, "command": $0.command.rawValue, "other": $0.other.rawValue] } ?? [:],
            "chords": Dictionary(uniqueKeysWithValues: ShortcutCommand.allCases.map { ($0.rawValue, model.shortcuts.chord($0)?.display ?? "") })
        ] as [String: Any]
        out["sidebar_visible"] = model.window.sidebarVisible
        out["dock_badge"] = NSApp.dockTile.badgeLabel ?? ""
        // Needs You: the filter button's count and the agents listed (their Agents rows and panes).
        let needs = NeedsYou.sections(model: model).flatMap(\.entries)
        out["needs_you"] = ["count": needs.count, "agents": needs.map(\.agentRowId), "panes": needs.map(\.paneId)] as [String: Any]
        out["preferences"] = ["show_agent_status": model.preferences.showAgentStatus,
                               "show_inspector_on_launch": model.preferences.showInspectorOnLaunch,
                               "show_unrenderable": model.preferences.showUnrenderable,
                               "show_message_times": model.preferences.showMessageTimes,
                               "show_home_first": model.preferences.showHomeFirst,
                               "show_backends": model.preferences.showBackends,
                               "group_projects": model.preferences.groupProjects,
                               "rendering_engine": model.preferences.renderingEngine.rawValue,
                               "show_frame_rate": model.preferences.showFrameRate] as [String: Any]
        // The footer's usage meters as drawn now (id, title, quota group, bars with their period marks), and the quota
        // groups this Mac hides.
        let meters = model.usage.shown, meterNow = Date()
        out["usage_meters"] = meters.map { p -> [String: Any] in
            ["id": p.id, "title": UsageMeters.title(p, among: meters, machineName: { model.machineName($0) }),
             "kind": p.agentKind, "group": p.group ?? "", "group_name": p.groupName ?? "",
             "bars": UsageMeters.state(p, now: meterNow).bars.map { b -> [String: Any] in
                 var d: [String: Any] = ["window": b.window, "percent": b.percent, "reset": b.reset]
                 if let e = b.elapsed { d["elapsed"] = e }
                 return d
             }]
        }
        out["hidden_usage_groups"] = model.preferences.hiddenUsageGroups.sorted()
        out["tab_subtitle"] = model.displayedTab.flatMap { model.tabSubtitle($0) } ?? ""
        out["inspector_visible"] = model.window.inspectorVisible
        out["cell"] = [shell.runtime.cellSize.width, shell.runtime.cellSize.height]
        if let t = shell.terminalTheme {
            out["terminal_theme"] = ["appearance": t.appearance, "foreground": t.foreground, "background": t.background]
        }
        return out
    }
}

extension StateDump {
    /// A window's name in the dump: the shell's own window (found by identity, not by its identifier,
    /// which SwiftUI owns) is the shell's `windowIdentifier` (`yahui-main` for the app's window); any
    /// other window its identifier, else `unnamed` (nil: its class).
    static func windowName(_ w: NSWindow, _ shell: Shell, unnamed: String? = nil) -> String {
        if w === shell.window { return shell.windowIdentifier }
        return w.identifier?.rawValue ?? unnamed ?? String(describing: type(of: w))
    }

    /// Which window a recorded frame belongs to: toasts live in their panel,
    /// dialog content in the attached sheet, Settings in its own window.
    static func frameWindow(_ key: String, _ shell: Shell) -> NSWindow? {
        if key.hasPrefix("toast") { return shell.toastWindow }
        if key.hasPrefix("status-popover") || key.hasPrefix("popover-") {
            return NSApp.windows.first { String(describing: type(of: $0)).contains("Popover") && $0.isVisible } ?? shell.window
        }
        // Settings › Hub, Devices and Machines (Devices.swift, Machines.swift): their rows in the Settings
        // window, their sheets (Add Device, Rename, Revoke) attached to it.
        let settingsWindow = NSApp.windows.first(where: { $0 !== shell.window && $0 !== shell.toastWindow && $0.isVisible
            && $0.contentView != nil && $0.frame.width > 300 && !$0.isSheet })
        let settingsKeys = ["hub-", "devices-", "device-", "device:", "machine-direct:", "machine-direct-note:", "machine-sync:", "add-device-",
                            "rename-field", "rename-confirm", "revoke-", "relay-", "machine-relay:", "app-icon:", "machine-row:", "machine-menu:",
                            "machines-"]
        if settingsKeys.contains(where: { key.hasPrefix($0) }), let w = settingsWindow {
            if ["add-device-", "rename-", "revoke-"].contains(where: { key.hasPrefix($0) }), let sheet = w.attachedSheet { return sheet }
            return w
        }
        let sheetKeys = ["sheet", "field-", "open-it", "worktree-row:", "worktree-options", "alert-",
                         "toggle-worktree", "worktree-caption", "machine:", "recent:", "crumb:", "new-workspace-",
                         // The agent choice (AgentPick.swift) in New Workspace, New Worktree, New Tab and the splits.
                         "agent-tile:", "agent-yolo", "agent-pick",
                         // The folder list under New Workspace's and New Worktree's Folder (PathSuggestionsList).
                         "folder-",
                         // The app's own machines (Machines.swift): first launch, Add Machine, removal (from the
                         // sidebar on the main window, from Settings › Machines on the Settings window).
                         "setup-", "add-", "remove-", "problem", "link:", "herdr-"]
        if sheetKeys.contains(where: { key.hasPrefix($0) }), let s = shell.window?.attachedSheet ?? settingsWindow?.attachedSheet {
            return s
        }
        // The Network Debug window (its own scene: SwiftUI names its window after the scene id).
        if key.hasPrefix("network-debug") {
            return NSApp.windows.first { $0.isVisible && ($0.identifier?.rawValue ?? "").hasPrefix("network-debug") }
                ?? NSApp.windows.first { $0.isVisible && $0.title == NetStrings.t("network.title") }
        }
        if key.hasPrefix("settings") {
            return NSApp.windows.first { $0 !== shell.window && $0 !== shell.toastWindow && $0.isVisible && $0.attachedSheet == nil
                && $0.contentView != nil && $0.frame.width > 300 }
        }
        return shell.window
    }

    static func availabilityDump(_ model: AppModel) -> [String: Any] {
        func word(_ a: Availability) -> String {
            switch a {
            case .hidden: "hidden"
            case .enabled: "enabled"
            case .disabled(let r): "disabled: \(r)"
            }
        }
        var out: [String: Any] = ["new_workspace": word(model.canNewWorkspace), "set_ratio": model.canSetRatio]
        if let ws = model.menuWorkspace {
            out["new_tab"] = word(model.canNewTab(ws))
            out["rename_workspace"] = word(model.canRenameWorkspace(ws))
            out["close_workspace"] = word(model.canCloseWorkspace(ws))
            out["new_worktree"] = word(model.canNewWorktree(ws))
            out["open_worktree"] = word(model.canOpenWorktree(ws))
            out["remove_worktree"] = word(model.canRemoveWorktree(ws))
            out["move_workspace_up"] = word(model.canMoveWorkspace(ws, up: true))
        }
        if let m = model.window.selectedWorkspace?.machineId, let t = model.displayedTab {
            out["close_tab"] = word(model.canCloseTab(m, t.id))
            out["rename_tab"] = word(model.canRenameTab(m, t.id))
            out["move_tab_left"] = word(model.canMoveTab(m, t.id, left: true))
            out["close_other_tabs"] = word(model.canCloseOtherTabs(m, t.id))
            out["mute_tab"] = word(model.canMuteTab(m, t.id))
            if let p = model.focusedPaneId {
                out["mute_pane"] = word(model.canMutePane(m, p))
                out["split"] = word(model.canSplit(m, p))
                out["close_pane"] = word(model.canClosePane(m, p))
                out["rename_pane"] = word(model.canRenamePane(m, p))
                out["swap_pane"] = word(model.canSwapPane(m, p))
                out["move_pane"] = word(model.canMovePane(m, p))
                out["maximize"] = word(model.canMaximize(m, p))
                out["hide_pane"] = word(model.canHidePane(m, p))
            }
        }
        return out
    }

    /// The folder list under New Workspace › Folder or New Worktree › Options › Folder (`PathSuggestions`).
    static func folderListDump(_ s: PathSuggestions?) -> [String: Any] {
        guard let s else { return [:] }
        let status = switch s.status {
        case .idle: "idle"
        case .loading: "loading"
        case .ready: "ready"
        case .failed(let code): "failed:\(code)"
        }
        return ["open": s.open, "dir": s.query?.dir ?? "", "status": status,
                "rows": s.rows.map { ["name": $0.name, "hidden": $0.hidden] as [String: Any] },
                "highlighted": s.highlighted ?? "", "show_hidden": s.showHidden, "offers_show_hidden": s.offersShowHidden]
    }

    static func dialogsDump(_ model: AppModel) -> [String: Any] {
        let d = model.dialogs
        var out: [String: Any] = ["presented": d.presented ?? "", "last_closed": d.lastClosed?.rawValue ?? "", "closes": d.closeCount]
        if let f = d.newWorkspace {
            out["new_workspace"] = ["machine": f.machineId, "runtime": f.runtimeId, "folder": f.folder, "name": f.name,
                                    "name_placeholder": f.derivedName, "submitting": f.submitting,
                                    "name_error": f.nameError ?? "", "folder_caption": f.folderCaption(machineLabel: model.machineName(f.machineId)) ?? "",
                                    "form_error": f.formError ?? "", "disabled_reason": model.newWorkspaceDisabledReason(f) ?? "",
                                    "recent": model.newWorkspaceRecentFolders(machineId: f.machineId, runtimeId: f.runtimeId),
                                    "crumbs": FolderCrumb.crumbs(f.folder).map(\.label),
                                    "git": model.newWorkspaceGitState(f) ?? "",
                                    "worktree": { (a: Availability) -> String in
                                        switch a {
                                        case .hidden: "hidden"
                                        case .enabled: "enabled"
                                        case .disabled(let r): "disabled: \(r)"
                                        }
                                    }(model.newWorkspaceWorktreeAvailability(f)),
                                    "worktree_on": model.newWorkspaceMakesWorktree(f), "branch": f.branch,
                                    "worktree_caption": model.newWorkspaceWorktreeCaption(f) ?? "",
                                    "folder_list": folderListDump(model.pathSuggestions)] as [String: Any]
        }
        if let f = d.newWorktree {
            out["new_worktree"] = ["source": f.sourceWorkspaceId, "branch": f.branch, "submitting": f.submitting,
                                   "title": L10n.t("sheet.newWorktree.title", model.repoName(machineId: f.machineId, workspaceId: f.sourceWorkspaceId)),
                                   "caption": f.branchCaption ?? f.info ?? "", "disabled_reason": f.disabledReason ?? "",
                                   "offers_open": f.offersOpenExisting, "form_error": f.formError ?? "", "primary": f.primaryTitle,
                                   "folder_error": f.folderError ?? "", "folder": f.folder, "options_expanded": f.optionsExpanded,
                                   "folder_list": folderListDump(model.pathSuggestions)] as [String: Any]
        }
        if let l = d.openWorktree {
            out["open_worktree"] = ["source": l.sourceWorkspaceId, "loading": l.loading, "filter": l.filter,
                                    "highlighted": l.highlighted ?? "", "opening": l.opening ?? "", "error": l.error ?? l.loadError ?? "",
                                    "rows": l.visible.map { ["path": $0.path, "branch": $0.branch ?? "", "workspace": $0.workspaceId ?? "",
                                                             "main": $0.isMain ?? false] as [String: Any] }] as [String: Any]
        }
        if let a = d.removeWorktree {
            let c = model.content(of: a)
            out["remove_worktree"] = ["workspace": a.workspaceId, "dirty": a.isDirty, "submitting": a.submitting, "error": a.error ?? "",
                                      "title": c?.title ?? "", "message": c?.message ?? "", "primary": c?.primary ?? "",
                                      "return_confirms": c?.returnConfirms ?? false, "focus_cancel": a.focusCancel] as [String: Any]
        }
        if let conf = d.confirm {
            let c = model.content(of: conf)
            out["confirm"] = ["id": conf.id, "title": c?.title ?? "", "message": c?.message ?? "", "primary": c?.primary ?? "",
                              "keep": c?.keep ?? ""] as [String: Any]
        }
        if let r = d.rename {
            out["rename"] = ["object": r.object.rawValue, "id": r.id, "draft": r.draft, "submitting": r.submitting,
                             "taken_error": r.takenError ?? ""] as [String: Any]
        }
        return out
    }
}

/// A Unix socket server.

final class SocketServer: @unchecked Sendable {
    typealias Handler = @Sendable (Data) -> Data
    let path: String
    let handler: Handler
    private var fd: Int32 = -1

    init(path: String, handler: @escaping Handler) {
        self.path = path
        self.handler = handler
    }

    func start() throws {
        unlink(path)
        fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { throw NSError(domain: "ctl", code: 1) }
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(path.utf8)
        guard bytes.count < MemoryLayout.size(ofValue: addr.sun_path) else { throw NSError(domain: "ctl path too long", code: 2) }
        withUnsafeMutableBytes(of: &addr.sun_path) { buf in
            for (i, b) in bytes.enumerated() { buf[i] = b }
            buf[bytes.count] = 0
        }
        let len = socklen_t(MemoryLayout<sockaddr_un>.size)
        let fd = self.fd
        let r = withUnsafePointer(to: &addr) { p in
            p.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, len) }
        }
        guard r == 0, listen(fd, 16) == 0 else { throw NSError(domain: "ctl bind", code: Int(errno)) }
        let t = Thread { [self] in acceptLoop() }
        t.name = "control"
        t.start()
    }

    private func acceptLoop() {
        while true {
            let c = accept(fd, nil, nil)
            if c < 0 { continue }
            Thread { [self] in serve(c) }.start()
        }
    }

    private func serve(_ c: Int32) {
        defer { close(c) }
        var data = Data()
        var buf = [UInt8](repeating: 0, count: 65536)
        while !data.contains(0x0A) {
            let n = read(c, &buf, buf.count)
            if n <= 0 { break }
            data.append(contentsOf: buf[0..<n])
        }
        var out: Data
        if let line = data.split(separator: 0x0A).first {
            out = handler(Data(line))
        } else {
            out = Data("{\"ok\":false,\"error\":\"bad request\"}".utf8)
        }
        out.append(0x0A)
        out.withUnsafeBytes { p in
            var off = 0
            while off < p.count {
                let n = write(c, p.baseAddress! + off, p.count - off)
                if n <= 0 { break }
                off += n
            }
        }
    }
}
#endif
