import AppKit

@main
final class App: NSObject, NSApplicationDelegate, NSWindowDelegate {
    let session = Session()
    lazy var media = Media(session)
    let devices = Devices()
    var snapshot: Snapshot?
    var login = NSView(), call = NSView()
    var address = NSTextField(), invite = NSSecureTextField(), username = NSTextField()
    var register = NSButton(), test = NSButton()
    var status = NSTextField(), errorLabel = NSTextField(), title = NSTextField(), stats = NSTextField()
    var hideMic = NSButton(), silence = NSButton(), leaveCall = NSButton(), share = NSButton(), watch = NSButton()
    var members = NSView(), rows = [MemberRow](), empty = NSTextField()
    var rooms = [NSButton]()
    var gains = [String: Double]()
    var window: NSWindow!
    var tray: NSStatusItem!
    var preferences: NSPanel?
    var inputs = NSPopUpButton(), outputs = NSPopUpButton()
    private var timer: Timer?
    private var nextStats = Date.distantPast
    private var quick = false
    private let smoke = CommandLine.arguments.contains("--smoke-test")

    static func main() {
        pico_init()
        if CommandLine.arguments.contains("--self-test") {
            let ok = Diagnostics.run()
            pico_shutdown()
            exit(ok ? 0 : 2)
        }
        let native = NSApplication.shared
        let app = App()
        if CommandLine.arguments.contains("--layout-test") {
            app.window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 750, height: 560),
                                  styleMask: [.titled], backing: .buffered, defer: false)
            app.layout()
            guard let state = app.session.snapshot() else { exit(3) }
            app.render(state)
            guard app.register.isEnabled, !app.login.isHidden, app.call.isHidden else { exit(4) }
            print("AppKit window, registration and Rust snapshot OK")
            pico_shutdown()
            return
        }
        native.setActivationPolicy(.regular)
        native.delegate = app
        withExtendedLifetime(app) { native.run() }
    }

    func applicationDidFinishLaunching(_ note: Notification) {
        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 750, height: 560),
                          styleMask: [.titled, .closable, .miniaturizable], backing: .buffered, defer: false)
        window.title = "Pico Voice"
        window.isReleasedWhenClosed = false
        window.delegate = self
        window.center()
        menu()
        layout()
        if smoke {
            guard session.snapshot() != nil, let engine = Media.make() else { exit(2) }
            engine.stop()
            window.displayIfNeeded()
            print("Pico Voice • AppKit + Rust + video bridge OK")
            NSApp.terminate(nil)
            return
        }
        show()
        session.resume()
        devices.changed = { [weak self] in self?.listDevices() }
        schedule(fast: false)
        tick()
    }

    private func menu() {
        let menu = NSMenu()
        let base = NSMenu()
        base.addItem(withTitle: "Pico Voice を表示", action: #selector(show), keyEquivalent: "1").target = self
        base.addItem(withTitle: "設定…", action: #selector(settings), keyEquivalent: ",").target = self
        base.addItem(.separator())
        base.addItem(withTitle: "Pico Voice を終了", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        menu.addItem(withTitle: "Pico Voice", action: nil, keyEquivalent: "").submenu = base
        let edit = NSMenu(title: "編集")
        for (title, action, shortcut) in [("切り取り", "cut:", "x"), ("コピー","copy:","c"),
                                          ("ペースト","paste:","v"), ("すべて選択","selectAll:","a")] {
            edit.addItem(withTitle: title, action: Selector(action), keyEquivalent: shortcut)
        }
        menu.addItem(withTitle: "編集", action: nil, keyEquivalent: "").submenu = edit
        NSApp.mainMenu = menu
        tray = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        tray.button?.image = NSImage(systemSymbolName: "waveform.circle.fill", accessibilityDescription: "Pico Voice")
        tray.menu = base.copy() as? NSMenu
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        sender.orderOut(nil)
        return false
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        show(); return true
    }

    @objc func show() {
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        tick()
    }

    func applicationWillTerminate(_ note: Notification) {
        timer?.invalidate()
        media.stop()
        devices.reset()
        session.persist(force: true)
        pico_shutdown()
    }

    func schedule(fast: Bool) {
        quick = fast
        timer?.invalidate()
        let timer = Timer(timeInterval: fast ? 0.15 : 1, repeats: true) { [weak self] _ in self?.tick() }
        timer.tolerance = fast ? 0.02 : 0.1
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
    }

    func tick() {
        session.persist()
        guard let next = session.snapshot() else { return }
        devices.update(active: next.audio)
        media.update(next)
        snapshot = next
        let fast = next.audio || next.sharing || next.watching || next.state == "connecting"
        if quick != fast { schedule(fast: fast) }
        guard window.isVisible, !window.isMiniaturized else { return }
        render(next)
        if nextStats <= Date() {
            stats.stringValue = next.stats.label
            nextStats = Date().addingTimeInterval(1)
        }
    }
}
