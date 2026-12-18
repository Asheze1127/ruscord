import AppKit
import UniformTypeIdentifiers

extension App {
    @objc func settings() {
        if let panel = preferences {
            listDevices()
            panel.makeKeyAndOrderFront(nil)
            return
        }
        let panel = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 444, height: 323),
                            styleMask: [.titled, .closable], backing: .buffered, defer: false)
        panel.title = "Pico Voice の設定"
        panel.isReleasedWhenClosed = false
        guard let view = panel.contentView else { return }
        view.label("音声デバイス", 24, 268, 350, 19, .semibold)
        for (label, button, y) in [("マイク", inputs, 216), ("出力先", outputs, 172)] {
            view.label(label, 24, y+3, 105)
            view.place(button, 128, y, 291, 28)
            button.setAccessibilityLabel(label)
            button.target = self
            button.action = #selector(changeDevice(_:))
        }
        view.label("共有音声", 24, 122, 104)
        let slider = NSSlider(value: gains["screen_audio"] ?? 1, minValue: 0, maxValue: 2,
                              target: self, action: #selector(volume(_:)))
        slider.identifier = NSUserInterfaceItemIdentifier("screen_audio")
        slider.setAccessibilityLabel("共有音声の音量")
        view.place(slider, 130, 122, 280, 23)
        view.label("音声デバイスを変更すると通話にすぐ反映されます。", 24, 82, 407, 12, .regular, .secondaryLabelColor)
        view.action("ログアウト", "rectangle.portrait.and.arrow.right", self, #selector(logout), 20, 20, 165)
        view.action("閉じる", "checkmark", panel, #selector(NSWindow.performClose(_:)), 300, 20, 122)
        preferences = panel
        listDevices()
        panel.center()
        panel.makeKeyAndOrderFront(nil)
    }

    func listDevices() {
        guard preferences != nil else { return }
        for (key, button) in [("input", inputs), ("output", outputs)] {
            let selected = UserDefaults.standard.string(forKey: key) ?? ""
            button.removeAllItems()
            button.addItem(withTitle: "システムの既定")
            for device in Device.list(input: key == "input") {
                let item = NSMenuItem(title: device.name, action: nil, keyEquivalent: "")
                item.representedObject = device.id
                button.menu?.addItem(item)
                if selected == device.id { button.select(item) }
            }
            if !selected.isEmpty, button.indexOfSelectedItem == 0 {
                button.addItem(withTitle: "未接続のデバイス")
                button.lastItem?.representedObject = selected
                button.select(button.lastItem)
            }
        }
    }

    @objc func changeDevice(_ button: NSPopUpButton) {
        UserDefaults.standard.set(button.selectedItem?.representedObject as? String,
                                  forKey: button === inputs ? "input" : "output")
        devices.reset()
        tick()
    }

    @objc func logout() {
        media.stop()
        devices.reset()
        session.logout()
        gains.removeAll()
        preferences?.close()
        preferences = nil
        address.stringValue = ""
        show()
    }

    @objc func exportStats() {
        guard let values = snapshot?.stats else { return }
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.json]
        panel.nameFieldStringValue = "Pico-Voice-stats.json"
        panel.beginSheetModal(for: window) { [weak self] answer in
            guard answer == .OK, let url = panel.url else { return }
            do {
                try JSONEncoder().encode(values).write(to: url, options: .atomic)
            } catch {
                self?.session.error = "統計を書き込めません。保存場所を確認してください。"
            }
        }
    }
}
