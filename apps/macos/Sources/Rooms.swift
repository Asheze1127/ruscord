import AppKit

extension App {
    func layout() {
        guard let content = window.contentView else { return }
        content.place(login, 0, 0, 750, 560)
        content.place(call, 0, 0, 750, 560)
        call.isHidden = true
        loginForm()
        lobby()
        errorLabel = content.label("", 14, 5, 722, 12, .medium, .systemRed)
        errorLabel.alignment = .center
    }

    private func loginForm() {
        _ = login.badge("waveform.circle.fill", 222, 445, 53)
        login.label("Pico Voice", 286, 455, 310, 28, .bold)
        login.label("招待コードで、この Mac を登録します。", 230, 414, 360, 13, .regular, .secondaryLabelColor)
        func field(_ editor: NSTextField, _ title: String, _ prompt: String, _ y: Int) {
            login.label(title, 230, y + 35, 300, 12, .medium)
            editor.controlSize = .large
            editor.bezelStyle = .roundedBezel
            editor.placeholderString = prompt
            editor.setAccessibilityLabel(title)
            login.place(editor, 228, y, 294, 32)
        }
        field(address, "サーバー URL", "https://voice.example.com", 342)
        field(username, "表示名", "32 文字以内", 270)
        field(invite, "招待コード", "管理者から受け取ったコード", 198)
        address.stringValue = session.origin
        register = login.action("登録して続ける", "arrow.right.circle", self, #selector(redeem), 225, 140, 300)
        register.keyEquivalent = "\r"
        test = login.action("マイクをテスト", "mic", self, #selector(loopback), 225, 85, 300)
        login.label("オフラインで自分の声を確認します。ヘッドセット推奨。", 216, 53, 380, 11, .regular, .secondaryLabelColor)
        login.action("設定", "gearshape", self, #selector(settings), 629, 506, 102)
    }

    private func lobby() {
        let sidebar = call.place(NSVisualEffectView(), 0, 0, 202, 560)
        sidebar.material = .sidebar
        _ = sidebar.badge("waveform.circle.fill", 17, 490, 37)
        sidebar.label("Pico Voice", 63, 491, 130, 20, .bold)
        status = sidebar.label("", 24, 449, 160, 13, .medium, .secondaryLabelColor)
        sidebar.label("ルーム", 24, 389, 150, 11, .semibold, .secondaryLabelColor)
        for (index, icon) in ["bubble.left.and.bubble.right", "gamecontroller", "hammer"].enumerated() {
            let box = sidebar.action("", icon, self, #selector(join(_:)), 13, 341 - index*49, 176)
            box.alignment = .left
            rooms.append(box)
        }
        sidebar.action("設定", "gearshape", self, #selector(settings), 14, 42, 174)
        title = call.label("", 235, 488, 400, 23, .bold)
        empty = call.label("", 236, 425, 476, 14, .regular, .secondaryLabelColor)
        call.place(members, 236, 143, 480, 325)
        hideMic = call.action("", "mic", self, #selector(mute), 225, 92, 152)
        silence = call.action("", "speaker.wave.2", self, #selector(deafen), 384, 92, 165)
        leaveCall = call.action("退出", "phone.down.fill", self, #selector(exitRoom), 556, 92, 168)
        leaveCall.contentTintColor = .systemRed
        share = call.action("画面共有", "rectangle.on.rectangle", self, #selector(sharing), 225, 49, 152)
        watch = call.action("視聴する", "play.rectangle", self, #selector(watching), 384, 49, 165)
        call.action("統計を保存", "square.and.arrow.down", self, #selector(exportStats), 556, 49, 168)
        stats = call.label("", 228, 28, 502, 11, .regular, .secondaryLabelColor)
    }

    func render(_ state: Snapshot) {
        let registering = state.state == "offline" || (state.state == "connecting" && state.device_id.isEmpty)
        login.isHidden = !registering
        call.isHidden = registering
        register.isEnabled = state.state == "offline"
        test.isEnabled = register.isEnabled
        register.title = register.isEnabled ? "登録して続ける" : "接続中…"
        let message = [session.error, devices.error, state.error].first(where: { !$0.isEmpty }) ?? ""
        errorLabel.stringValue = message
        errorLabel.toolTip = message
        guard !registering else { return }
        status.stringValue = state.status
        status.textColor = state.state == "connected" ? .systemGreen : .secondaryLabelColor
        title.stringValue = state.selected?.name ?? (state.state == "loopback" ? "マイクテスト" : "ルームを選択")
        for (index, button) in rooms.enumerated() {
            button.isHidden = index >= state.rooms.count
            if button.isHidden { continue }
            let room = state.rooms[index]
            button.title = "\(room.name)    \(room.members.count) / 10"
            button.identifier = NSUserInterfaceItemIdentifier(room.room_id)
            button.isEnabled = room.room_id != state.room && ["ready","connected"].contains(state.state)
            button.bezelColor = room.room_id == state.room ? .systemIndigo : nil
        }
        renderMembers(state)
        controls(state)
    }

    private func controls(_ state: Snapshot) {
        hideMic.title = state.mute || state.deafen ? "マイクをオン" : "ミュート"
        hideMic.isEnabled = !state.deafen
        silence.title = state.deafen ? "消音を解除" : "すべて消音"
        leaveCall.title = state.state == "loopback" ? "テスト終了" : "退出"
        leaveCall.isEnabled = state.state != "ready"
        share.title = state.sharing ? "共有停止" : "画面共有"
        share.isEnabled = state.state == "connected" && (state.sharing || state.screen == nil) && !state.watching
        watch.title = state.watching ? "視聴停止" : "視聴する"
        watch.isEnabled = state.state == "connected" && state.screen != nil && !state.sharing
    }

    private func renderMembers(_ state: Snapshot) {
        let list = Array((state.selected?.members ?? []).prefix(10))
        empty.isHidden = !list.isEmpty
        empty.stringValue = state.state == "loopback"
            ? "自分のマイク音声だけを再生中です。外部送信はありません。"
            : "左のルームをクリックすると通話に参加できます。"
        if rows.map(\.device) != list.map(\.device_id) {
            rows.forEach { $0.removeFromSuperview() }
            rows = list.enumerated().map { index, member in
                let row = MemberRow(member, mine: member.device_id == state.device_id,
                    target: self, slider: #selector(volume(_:)), gain: gains[member.device_id] ?? 1)
                return members.place(row, 0, 288 - index * 32, 466, 38)
            }
        }
        for (row, member) in zip(rows, list) { row.update(member, screen: state.screen) }
    }

    @objc func redeem() {
        guard let origin = Registration.origin(address.stringValue), let name = Registration.name(username.stringValue),
              !invite.stringValue.isEmpty else {
            session.error = "HTTPS のサーバー URL、表示名、招待コードを確認してください。"
            return
        }
        session.error = ""
        if session.send("login", ["endpoint": origin, "name": name, "invite": invite.stringValue]) {
            invite.stringValue = ""
            schedule(fast: true)
        }
    }

    @objc func join(_ sender: NSButton) {
        guard let id = sender.identifier?.rawValue else { return }
        media.stop()
        session.error = ""
        session.send("join", ["room": id])
        schedule(fast: true)
    }

    @objc func loopback() {
        session.error = ""
        session.send("loopback")
        schedule(fast: true)
    }

    @objc func mute() { session.send("mute", ["value": !(snapshot?.mute ?? false)]) }
    @objc func deafen() { session.send("deafen", ["value": !(snapshot?.deafen ?? false)]) }
    @objc func exitRoom() { media.stop(); devices.reset(); session.send("leave") }

    @objc func volume(_ slider: NSSlider) {
        guard let id = slider.identifier?.rawValue else { return }
        if session.send("volume", ["device": id, "gain": slider.doubleValue]) { gains[id] = slider.doubleValue }
    }

    @objc func watching() {
        if snapshot?.watching == true { media.stop() }
        else if let screen = snapshot?.screen { media.watch(track: screen.id) }
    }

    @objc func sharing() {
        guard snapshot?.sharing != true else { media.stop(); return }
        let panel = NSAlert()
        panel.messageText = "共有の設定"
        panel.informativeText = "視聴者がいる間だけ配信します。共有音声にはこの Mac のほかのアプリの音が含まれる場合があります。"
        panel.addButton(withTitle: "共有元を選択")
        panel.addButton(withTitle: "キャンセル")
        let content = NSView(frame: NSRect(x: 0, y: 0, width: 320, height: 70))
        let quality = content.place(NSPopUpButton(), 0, 39, 210, 28)
        quality.addItems(withTitles: ["720p · 30 fps", "1080p · 30 fps"])
        let audio = content.place(NSButton(checkboxWithTitle: "ゲーム音声も共有", target: nil, action: nil), 2, 5, 250, 24)
        audio.state = .off
        panel.accessoryView = content
        panel.beginSheetModal(for: window) { [weak self] result in
            if result == .alertFirstButtonReturn {
                self?.media.share(quality: quality.indexOfSelectedItem == 0 ? 720 : 1080, audio: audio.state == .on)
            }
        }
    }
}
