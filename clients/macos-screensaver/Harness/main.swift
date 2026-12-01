import AppKit
import WebKit

// Hosting check for HotSheet.saver (HS2-MZM988): renders the saver view in a window at several sizes
// and proves the page loads from the bundle resources and that a snapshot file written afterwards
// reaches the page, without launching the real screen saver engine (which takes over the display).
// Usage: harness <standby-page-dir> <snapshot-home-dir> <snapshot-fixture.json> [capture-prefix]
// With a capture prefix it also writes a PNG of the rendered page at each size, for visual review.

let arguments = CommandLine.arguments
guard arguments.count == 4 || arguments.count == 5 else {
    FileHandle.standardError.write(Data("usage: harness <standby-page-dir> <home-dir> <snapshot.json> [capture-prefix]\n".utf8))
    exit(2)
}
SnapshotLocation.home = arguments[2]
PageLocation.override = URL(fileURLWithPath: arguments[1], isDirectory: true)

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data("FAIL: \(message)\n".utf8))
    exit(1)
}

/// Run the main loop until `condition` holds or `seconds` pass.
func waitFor(_ seconds: Double, _ condition: () -> Bool) -> Bool {
    let deadline = Date().addingTimeInterval(seconds)
    while Date() < deadline {
        if condition() { return true }
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
    }
    return condition()
}

func evaluate(_ view: WKWebView, _ script: String) -> String? {
    var result: String?
    var done = false
    view.evaluateJavaScript(script) { value, _ in
        result = value.map { "\($0)" }
        done = true
    }
    _ = waitFor(5) { done }
    return result
}

let app = NSApplication.shared
app.setActivationPolicy(.accessory)

// HS2-5MV3PJ: the real engine begins with a snapshot the server wrote before the saver starts.
// Put that file in place before constructing the view so its first watcher read races page load.
let directory = SnapshotLocation.directory()
try! FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
let fixture = try! Data(contentsOf: URL(fileURLWithPath: arguments[3]))
try! fixture.write(to: SnapshotLocation.file(), options: .atomic)

let saver = HotSheetSaverView(frame: NSRect(x: 0, y: 0, width: 1280, height: 800), isPreview: false)!
let window = NSWindow(
    contentRect: saver.frame, styleMask: [.titled], backing: .buffered, defer: false)
window.contentView = saver
window.orderBack(nil)

// Real-engine attachment can precede animation. Require a presented frame before calling it.
guard saver.webView != nil else { fail("the saver has no web view") }
func bitmap(_ image: NSImage?) -> NSBitmapImageRep? {
    image?.tiffRepresentation.flatMap { NSBitmapImageRep(data: $0) }
}

func hasVisibleContent(_ image: NSImage?) -> Bool {
    guard let frame = bitmap(image), frame.pixelsWide > 0, frame.pixelsHigh > 0 else { return false }
    // Sample across the frame to catch the real-engine all-black symptom.
    for y in stride(from: 0, to: frame.pixelsHigh, by: max(1, frame.pixelsHigh / 32)) {
        for x in stride(from: 0, to: frame.pixelsWide, by: max(1, frame.pixelsWide / 32)) {
            if let color = frame.colorAt(x: x, y: y)?.usingColorSpace(.deviceRGB),
                color.alphaComponent > 0.5, color.redComponent > 0.15
            {
                return true
            }
        }
    }
    return false
}

func capture(_ name: String) {
    guard arguments.count == 5 else { return }
    guard let rep = bitmap(saver.presentedImage),
        let png = rep.representation(using: .png, properties: [:])
    else { fail("the native frame could not be captured at \(name)") }
    try! png.write(to: URL(fileURLWithPath: "\(arguments[4])-\(name).png"))
}

func text(_ script: String) -> String? { saver.webView.flatMap { evaluate($0, script) } }
func number(_ script: String) -> Int? { text(script).flatMap { Int($0) } }

guard waitFor(15, { text("document.readyState") == "complete" && text("typeof window.hotsheetSaver") == "object" })
else { fail("the standby page did not load from the bundle resources") }
// The pre-existing snapshot reaches the page promptly, even if the watcher reads it before JS is ready.
guard number("document.querySelectorAll('[data-component=\"standby-screen\"]').length") == 1
else { fail("the page did not render the standby screen") }
guard waitFor(10, { number("document.querySelectorAll('[data-role=\"standby-row\"]').length") == 2 })
else { fail("the pre-existing snapshot never reached the page") }
guard text("document.querySelector('[data-role=\"standby-freshness\"]').dataset.live") == "true"
else { fail("the pre-existing fresh snapshot must read as live") }
guard number("document.querySelector('[data-role=\"standby-updated-count\"] svg text').textContent") == 28
else { fail("the pre-existing snapshot did not deliver its nonzero synthetic count") }
guard waitFor(10, { saver.presentedImage != nil })
else { fail("window attachment alone did not present a native frame") }
guard hasVisibleContent(saver.presentedImage)
else { fail("the native image from window attachment was black") }
_ = text("window.__attachmentMarker = true")
saver.startAnimation()
guard text("typeof window.__attachmentMarker") == "boolean"
else { fail("animation start reloaded the attached page") }

// A snapshot arrives as the server writes it: atomically, by rename.
let originalFrame = saver.presentedImage
let temporary = directory.appendingPathComponent("standby-snapshot.json.tmp")
var oneStore = try! JSONSerialization.jsonObject(with: fixture) as! [String: Any]
var live = oneStore["live"] as! [String: Any]
var stores = live["stores"] as! [[String: Any]]
stores.removeLast()
live["stores"] = stores
oneStore["live"] = live
try! JSONSerialization.data(withJSONObject: oneStore).write(to: temporary)
_ = try! FileManager.default.replaceItemAt(SnapshotLocation.file(), withItemAt: temporary)
guard waitFor(10, {
    number("document.querySelectorAll('[data-role=\"standby-row\"]').length") == 1 &&
        saver.presentedImage != nil && saver.presentedImage !== originalFrame
})
else { fail("the atomic replacement never produced a new presented frame") }
let changedFrame = saver.presentedImage
try! fixture.write(to: temporary)
_ = try! FileManager.default.replaceItemAt(SnapshotLocation.file(), withItemAt: temporary)
guard waitFor(10, {
    number("document.querySelectorAll('[data-role=\"standby-row\"]').length") == 2 &&
        saver.presentedImage != nil && saver.presentedImage !== changedFrame
})
else { fail("the restored snapshot written by rename never reached native presentation") }
guard number("document.querySelectorAll('[data-role=\"standby-alert\"]').length") == 2
else { fail("the stalled and waiting stores did not raise alerts") }
guard text("document.querySelector('[data-role=\"standby-freshness\"]').dataset.live") == "true"
else { fail("a fresh snapshot must read as live") }
guard text("document.querySelector('[data-role=\"standby-scope\"]').textContent") == "All projects"
else { fail("the scope label is not the standby one") }

// Let a visible, fresh snapshot expire without another file write.
let beforeExpiry = saver.presentedImage
var expiring = try! JSONSerialization.jsonObject(with: fixture) as! [String: Any]
expiring["valid_until_ms"] = Int(Date().addingTimeInterval(6).timeIntervalSince1970 * 1000)
try! JSONSerialization.data(withJSONObject: expiring).write(to: temporary)
_ = try! FileManager.default.replaceItemAt(SnapshotLocation.file(), withItemAt: temporary)
guard waitFor(5, { saver.presentedImage != nil && saver.presentedImage !== beforeExpiry }),
    text("document.querySelector('[data-role=\"standby-freshness\"]').dataset.live") == "true"
else { fail("the short-lived snapshot was not presented while fresh") }
guard waitFor(25, { text("document.querySelector('[data-role=\"standby-freshness\"]').dataset.live") == "false" })
else { fail("the page did not refresh its freshness after an idle expiry") }
let beforeStaleFrame = saver.presentedImage
guard waitFor(20, { saver.presentedImage != nil && saver.presentedImage !== beforeStaleFrame })
else { fail("the native image did not refresh after the page became stale") }
let staleFrame = saver.presentedImage
try! fixture.write(to: temporary)
_ = try! FileManager.default.replaceItemAt(SnapshotLocation.file(), withItemAt: temporary)
guard waitFor(10, {
    text("document.querySelector('[data-role=\"standby-freshness\"]').dataset.live") == "true" &&
        saver.presentedImage != nil && saver.presentedImage !== staleFrame
})
else { fail("a later fresh snapshot did not restore live freshness") }

// Simulate the WebKit content-process callback and verify the host replays the latest file.
let priorProcessFrame = saver.presentedImage
_ = text("window.__recoveryMarker = true")
guard let previousRenderer = saver.webView else { fail("no renderer to recover") }
saver.webViewWebContentProcessDidTerminate(previousRenderer)
guard waitFor(15, {
    saver.webView != nil && saver.webView !== previousRenderer &&
        text("typeof window.__recoveryMarker") == "undefined" &&
        number("document.querySelectorAll('[data-role=\"standby-row\"]').length") == 2 &&
        saver.presentedImage != nil && saver.presentedImage !== priorProcessFrame
})
else { fail("the snapshot was not replayed after page recovery") }

// Text that is not JSON never reaches the page, and valid JSON that is not a snapshot leaves the last good one.
try! Data("alert(1)".utf8).write(to: SnapshotLocation.file())
RunLoop.main.run(until: Date().addingTimeInterval(0.5))
try! Data(#"{"unrelated":true}"#.utf8).write(to: SnapshotLocation.file())
RunLoop.main.run(until: Date().addingTimeInterval(0.5))
guard number("document.querySelectorAll('[data-role=\"standby-row\"]').length") == 2
else { fail("an invalid snapshot replaced the last good one") }

// The screen fills the view it is given, wide to narrow to wide. A window cannot outgrow its display, so the
// widest size is the display's own.
let display = NSScreen.main?.visibleFrame.size ?? NSSize(width: 1440, height: 900)
for size in [display, NSSize(width: 800, height: 500), NSSize(width: 1280, height: 800)] {
    let previousSize = saver.bounds.size
    let previousFrame = saver.presentedImage
    window.setContentSize(size)
    saver.layoutSubtreeIfNeeded()
    if saver.bounds.size != previousSize {
        guard waitFor(10, { saver.presentedImage != nil && saver.presentedImage !== previousFrame })
        else { fail("resizing did not update the native frame") }
    }
    let width = Int(saver.bounds.width), height = Int(saver.bounds.height)
    guard width > 0, height > 0 else { fail("the saver view has no size at \(Int(size.width)) points") }
    guard number("Math.round(document.querySelector('.standby-screen').getBoundingClientRect().width)") == width,
        number("Math.round(document.querySelector('.standby-screen').getBoundingClientRect().height)") == height
    else {
        let actual = text("(r=>r.width+'x'+r.height)(document.querySelector('.standby-screen').getBoundingClientRect())") ?? "?"
        fail("the standby screen is \(actual), not the \(width)x\(height) view")
    }
    // Every region, down to the last alert callout, project row, and the freshness line, lies inside the
    // view: a short display must not clip them under the page's hidden overflow (HS2-D9F3CA).
    let clipped = text("""
        (() => { const screen = document.querySelector('.standby-screen').getBoundingClientRect();
          return [...document.querySelectorAll('.standby-screen__top, .standby-screen__gauge, .standby-screen__count, \
        [data-role="standby-alert"], [data-role="standby-row"], [data-role="standby-freshness"]')]
            .filter(node => { const r = node.getBoundingClientRect();
              return r.height === 0 || r.top < screen.top || r.left < screen.left || r.bottom > screen.bottom || r.right > screen.right; })
            .map(node => (node.dataset.role || node.className) + '@' + Math.round(node.getBoundingClientRect().bottom)).join(' '); })()
        """) ?? "?"
    guard clipped.isEmpty else { fail("regions fall outside the \(width)x\(height) view: \(clipped)") }
    capture("\(width)x\(height)")
}
window.contentView = NSView(frame: saver.frame)
guard saver.presentedImage == nil && saver.webView == nil
else { fail("detaching did not release the native frame and renderer") }
saver.stopAnimation()

// HS2-5MV3PJ: a page missing its bundled script must stop after bounded recovery and show a
// native explanation. A didFinish/evaluation-error cycle must not reload WebKit forever.
try! fixture.write(to: SnapshotLocation.file(), options: .atomic)
let brokenPage = URL(fileURLWithPath: arguments[2], isDirectory: true)
    .appendingPathComponent("page-without-script", isDirectory: true)
try! FileManager.default.createDirectory(at: brokenPage, withIntermediateDirectories: true)
try! Data("<html><body><main id='app'></main></body></html>".utf8)
    .write(to: brokenPage.appendingPathComponent("index.html"))
PageLocation.override = brokenPage
let brokenSaver = HotSheetSaverView(frame: NSRect(x: 0, y: 0, width: 800, height: 500), isPreview: false)!
let brokenWindow = NSWindow(contentRect: brokenSaver.frame, styleMask: [.titled], backing: .buffered, defer: false)
brokenWindow.contentView = brokenSaver
brokenWindow.orderBack(nil)
brokenSaver.startAnimation()
guard waitFor(15, { brokenSaver.failureLabel?.isHidden == false })
else { fail("a page without the standby script did not show the native failure state") }
guard brokenSaver.pageRecoveryAttempts == 2
else { fail("the missing script did not exhaust the bounded recovery budget") }
RunLoop.main.run(until: Date().addingTimeInterval(0.5))
guard brokenSaver.pageRecoveryAttempts == 2, brokenSaver.failureLabel?.isHidden == false
else { fail("a permanent page error restarted WebKit after the recovery budget") }
brokenSaver.stopAnimation()
print("OK")
exit(0)
