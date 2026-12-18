import AppKit

extension NSView {
    @discardableResult
    func place<T: NSView>(_ item: T, _ x: Int, _ y: Int, _ width: Int, _ height: Int) -> T {
        item.frame = NSRect(x: x, y: y, width: width, height: height)
        addSubview(item)
        return item
    }

    @discardableResult
    func label(_ title: String, _ x: Int, _ y: Int, _ width: Int, _ size: CGFloat = 13,
               _ weight: NSFont.Weight = .regular, _ color: NSColor = .labelColor) -> NSTextField {
        let field = NSTextField(labelWithString: title)
        field.font = .systemFont(ofSize: size, weight: weight)
        field.textColor = color
        field.lineBreakMode = .byTruncatingTail
        return place(field, x, y, width, Int(size * 1.6))
    }

    @discardableResult
    func action(_ title: String, _ icon: String, _ target: AnyObject, _ selector: Selector,
                _ x: Int, _ y: Int, _ width: Int) -> NSButton {
        let item = NSButton(title: title, target: target, action: selector)
        item.bezelStyle = .rounded
        item.controlSize = .large
        item.image = NSImage(systemSymbolName: icon, accessibilityDescription: nil)
        item.imagePosition = .imageLeading
        return place(item, x, y, width, 38)
    }

    func badge(_ icon: String, _ x: Int, _ y: Int, _ side: Int) -> NSImageView {
        let image = NSImageView()
        image.image = NSImage(systemSymbolName: icon, accessibilityDescription: nil)
        image.contentTintColor = .systemIndigo
        image.imageScaling = .scaleProportionallyUpOrDown
        return place(image, x, y, side, side)
    }
}

final class MemberRow: NSView {
    let device: String
    let name: NSTextField
    let state: NSTextField
    let icon: NSImageView

    init(_ member: Snapshot.Member, mine: Bool, target: AnyObject, slider: Selector, gain: Double) {
        device = member.device_id
        name = NSTextField(labelWithString: member.display_name + (mine ? "  （自分）" : ""))
        state = NSTextField(labelWithString: "")
        icon = NSImageView()
        super.init(frame: .zero)
        name.font = .systemFont(ofSize: 14, weight: .medium)
        name.lineBreakMode = .byTruncatingTail
        name.toolTip = member.display_name
        state.font = .systemFont(ofSize: 12)
        place(icon, 0, 9, 22, 22)
        place(name, 33, 8, 194, 22)
        place(state, 231, 8, 97, 21)
        if !mine {
            let volume = NSSlider(value: gain, minValue: 0, maxValue: 2, target: target, action: slider)
            volume.identifier = NSUserInterfaceItemIdentifier(device)
            volume.setAccessibilityLabel(member.display_name + " の音量")
            place(volume, 330, 8, 128, 23)
        }
    }

    required init?(coder: NSCoder) { nil }

    func update(_ member: Snapshot.Member, screen: Snapshot.Track?) {
        let sharing = screen?.owner_device_id == device
        let active = member.speaking && !member.mute && !member.deafen
        let mark = member.deafen ? "speaker.slash.fill" : member.mute ? "mic.slash.fill" : active ? "waveform" : "mic"
        icon.image = NSImage(systemSymbolName: mark, accessibilityDescription: nil)
        icon.contentTintColor = active ? .systemGreen : .secondaryLabelColor
        state.textColor = sharing ? .systemIndigo : icon.contentTintColor
        state.stringValue = sharing ? "画面共有中" : member.deafen ? "消音中" : member.mute ? "ミュート" : active ? "発話中" : ""
    }
}
