import AppKit
import ScreenSaver
import WebKit

/// Where the Hot Sheet server leaves the standby snapshot (HS2-MZM988). The saver host is sandboxed
/// and holds no server secret, so it reads one credential-free JSON file from its own container and
/// never opens a network connection. `NSHomeDirectory()` is that container's `Data` directory.
enum SnapshotLocation {
    static let directoryName = "HotSheet"
    static let fileName = "standby-snapshot.json"
    /// Only the test harness changes this; the saver itself always reads its own container.
    nonisolated(unsafe) static var home: String = NSHomeDirectory()

    static func directory() -> URL {
        URL(fileURLWithPath: home, isDirectory: true)
            .appendingPathComponent("Library/Application Support", isDirectory: true)
            .appendingPathComponent(directoryName, isDirectory: true)
    }

    static func file() -> URL {
        directory().appendingPathComponent(fileName)
    }
}

/// Where the bundled standby page lives. Only the test harness changes `override`.
enum PageLocation {
    nonisolated(unsafe) static var override: URL?

    static func root(for bundleClass: AnyClass) -> URL {
        override ?? Bundle(for: bundleClass).resourceURL!.appendingPathComponent("standby", isDirectory: true)
    }
}

/// Reads the snapshot when it changes. It watches the containing directory, because the writer
/// replaces the file atomically (a rename), which a watch on the file itself would miss. Nothing is
/// polled: an idle machine wakes the saver for nothing.
final class SnapshotWatcher {
    private let directory: URL
    private let file: URL
    private let onSnapshot: (String) -> Void
    private var source: DispatchSourceFileSystemObject?
    private var descriptor: Int32 = -1

    init(directory: URL, file: URL, onSnapshot: @escaping (String) -> Void) {
        self.directory = directory
        self.file = file
        self.onSnapshot = onSnapshot
    }

    func start() {
        guard source == nil else { return }
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        descriptor = open(directory.path, O_EVTONLY)
        guard descriptor >= 0 else {
            read()
            return
        }
        let source = DispatchSource.makeFileSystemObjectSource(
            fileDescriptor: descriptor, eventMask: [.write, .rename, .extend], queue: .main)
        source.setEventHandler { [weak self] in self?.read() }
        source.setCancelHandler { [descriptor] in close(descriptor) }
        source.resume()
        self.source = source
        read()
    }

    func stop() {
        source?.cancel()
        source = nil
        descriptor = -1
    }

    /// Hands over the file only when it is valid JSON, so a half-written or foreign file is ignored
    /// and the page never evaluates arbitrary text.
    func read() {
        guard let data = try? Data(contentsOf: file),
            (try? JSONSerialization.jsonObject(with: data)) != nil,
            let text = String(data: data, encoding: .utf8)
        else { return }
        onSnapshot(text)
    }
}

/// The Hot Sheet screen saver: the real standby screen, rendered by the bundled web page, fed by the
/// snapshot file (HS2-MZM988, docs/34-glance-surfaces.md §34.5). The page does the drawing and the
/// model derivation, so the saver cannot drift from standby.
@objc(HotSheetSaverView)
public final class HotSheetSaverView: ScreenSaverView, WKNavigationDelegate {
    private static let maxPageRecoveries = 2
    private static let frameRefreshSeconds: TimeInterval = 15
    private(set) var webView: WKWebView?
    private(set) var failureLabel: NSTextField?
    var presentedImage: NSImage? { frameView?.image }
    private var frameView: NSImageView?
    private var frameTimer: Timer?
    private var presentation = SaverPresentation()
    private var viewport = NSSize.zero
    private var watcher: SnapshotWatcher?
    private var currentNavigation: WKNavigation?
    private var pending: String?
    private var snapshotRevision = 0
    private var deliveredRevision = 0
    private var pageGeneration = 0
    private var deliveryInFlight = false
    private(set) var pageRecoveryAttempts = 0

    public override init?(frame: NSRect, isPreview: Bool) {
        super.init(frame: frame, isPreview: isPreview)
        configure()
    }

    public required init?(coder: NSCoder) {
        super.init(coder: coder)
        configure()
    }

    deinit {
        frameTimer?.invalidate()
        watcher?.stop()
    }

    private func configure() {
        wantsLayer = true
        layer?.backgroundColor = NSColor.black.cgColor
        // The engine's animation callback does not drive WebKit or native presentation.
        animationTimeInterval = 1
        // The legacy engine can acknowledge page updates while the WebKit layer stays black.
        // Keep WebKit in the view hierarchy and present its drawing via a native image.
        let frameView = NSImageView(frame: bounds)
        frameView.autoresizingMask = [.width, .height]
        frameView.imageScaling = .scaleAxesIndependently
        frameView.wantsLayer = true
        frameView.layer?.backgroundColor = NSColor.black.cgColor
        addSubview(frameView)
        self.frameView = frameView
        let failure = NSTextField(labelWithString: "Hot Sheet screen saver could not load")
        failure.textColor = .white
        failure.font = .systemFont(ofSize: 18)
        failure.alignment = .center
        failure.translatesAutoresizingMaskIntoConstraints = false
        failure.isHidden = true
        addSubview(failure)
        NSLayoutConstraint.activate([
            failure.centerXAnchor.constraint(equalTo: centerXAnchor),
            failure.centerYAnchor.constraint(equalTo: centerYAnchor),
            failure.leadingAnchor.constraint(greaterThanOrEqualTo: leadingAnchor, constant: 20),
            failure.trailingAnchor.constraint(lessThanOrEqualTo: trailingAnchor, constant: -20),
        ])
        failureLabel = failure
        watcher = SnapshotWatcher(directory: SnapshotLocation.directory(), file: SnapshotLocation.file()) {
            [weak self] text in self?.deliver(text)
        }
    }

    public override func startAnimation() {
        super.startAnimation()
        startContent()
    }

    public override func stopAnimation() {
        stopContent()
        super.stopAnimation()
    }

    public override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window == nil {
            stopContent()
        } else {
            startContent()
            captureFrame()
        }
    }

    public override func layout() {
        super.layout()
        guard viewport != bounds.size else { return }
        viewport = bounds.size
        requestFrame()
    }

    private func startContent() {
        guard presentation.start() else { return }
        loadPage()
        watcher?.start()
        // The page already advances the clock and freshness locally on this cadence.
        // A native frame must pick up those changes even while the snapshot file is idle.
        frameTimer = Timer.scheduledTimer(withTimeInterval: Self.frameRefreshSeconds, repeats: true) {
            [weak self] _ in self?.requestFrame()
        }
    }

    private func stopContent() {
        guard presentation.stop() else { return }
        frameTimer?.invalidate()
        frameTimer = nil
        watcher?.stop()
        pageGeneration += 1
        disposeWebView()
        deliveryInFlight = false
        pending = nil
        snapshotRevision = 0
        deliveredRevision = 0
        pageRecoveryAttempts = 0
        frameView?.image = nil
        failureLabel?.isHidden = true
    }

    public override func animateOneFrame() {}

    public override var hasConfigureSheet: Bool { false }

    private func loadPage() {
        guard presentation.isActive, let frameView else { return }
        let webView = WKWebView(frame: bounds, configuration: WKWebViewConfiguration())
        webView.autoresizingMask = [.width, .height]
        webView.setValue(false, forKey: "drawsBackground")
        addSubview(webView, positioned: .below, relativeTo: frameView)
        self.webView = webView
        let root = PageLocation.root(for: HotSheetSaverView.self)
        webView.navigationDelegate = self
        currentNavigation = webView.loadFileURL(
            root.appendingPathComponent("index.html"), allowingReadAccessTo: root)
        if currentNavigation == nil {
            recoverPage(reason: "page load")
        }
    }

    private func disposeWebView() {
        currentNavigation = nil
        if let previousView = webView {
            webView = nil
            previousView.navigationDelegate = nil
            previousView.stopLoading()
            previousView.removeFromSuperview()
        }
        presentation.rendererDidDispose()
    }

    private func deliver(_ text: String) {
        guard presentation.isActive else { return }
        // The watcher can read an existing snapshot before the page's classic script has installed
        // window.hotsheetSaver. Keep the latest file through page load and WebKit process recovery.
        pending = text
        snapshotRevision += 1
        presentation.requestFrame()
        flushSnapshot()
    }

    private func flushSnapshot() {
        guard presentation.isPageReady, !deliveryInFlight, snapshotRevision > deliveredRevision,
              let webView, let pending else { return }
        let revision = snapshotRevision
        let generation = pageGeneration
        deliveryInFlight = true
        // The watcher validated JSON, so `pending` is a valid expression and carries no executable text.
        webView.evaluateJavaScript("window.hotsheetSaver.update(\(pending))") { [weak self] _, error in
            guard let self, self.pageGeneration == generation else { return }
            self.deliveryInFlight = false
            if let error {
                self.recoverPage(reason: "snapshot delivery", error: error)
                return
            }
            self.deliveredRevision = revision
            self.flushSnapshot()
            self.captureFrame()
        }
    }

    private func requestFrame() {
        presentation.requestFrame()
        captureFrame()
    }

    private func captureFrame() {
        guard window != nil, !deliveryInFlight, snapshotRevision == deliveredRevision,
              let webView, !webView.bounds.isEmpty,
              let frame = presentation.beginFrame()
        else { return }
        let configuration = WKSnapshotConfiguration()
        configuration.rect = webView.bounds
        configuration.afterScreenUpdates = true
        webView.takeSnapshot(with: configuration) { [weak self, weak webView] image, error in
            guard let self, let webView, self.webView === webView else { return }
            if self.presentation.finishFrame(frame) {
                if let image, error == nil {
                    self.frameView?.image = image
                    // A delivered JavaScript update alone does not prove presentation recovered.
                    self.pageRecoveryAttempts = 0
                    self.failureLabel?.isHidden = true
                } else {
                    self.recoverPage(reason: "native presentation", error: error)
                }
            }
            self.captureFrame()
        }
    }

    private func recoverPage(reason: String, error: Error? = nil) {
        guard presentation.isActive else { return }
        if let error {
            let failure = error as NSError
            NSLog("Hot Sheet screen saver %@ failed (%@:%ld)", reason, failure.domain, failure.code)
        } else {
            NSLog("Hot Sheet screen saver %@ failed", reason)
        }
        presentation.invalidatePage()
        pageGeneration += 1
        deliveryInFlight = false
        disposeWebView()
        guard pageRecoveryAttempts < Self.maxPageRecoveries else {
            // A missing bundled script or denied file must not keep restarting WebKit indefinitely.
            failureLabel?.isHidden = false
            return
        }
        pageRecoveryAttempts += 1
        loadPage()
    }

    public func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        guard let navigation, currentNavigation === navigation else { return }
        presentation.pageDidFinish()
        deliveryInFlight = false
        deliveredRevision = 0
        flushSnapshot()
        captureFrame()
    }

    public func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        guard let navigation, currentNavigation === navigation else { return }
        let failure = error as NSError
        guard failure.domain != NSURLErrorDomain || failure.code != NSURLErrorCancelled else { return }
        recoverPage(reason: "page navigation", error: error)
    }

    public func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        guard let navigation, currentNavigation === navigation else { return }
        let failure = error as NSError
        guard failure.domain != NSURLErrorDomain || failure.code != NSURLErrorCancelled else { return }
        recoverPage(reason: "page load", error: error)
    }

    public func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        guard self.webView === webView else { return }
        // WKWebView can lose its process while the real legacyScreenSaver engine remains on screen.
        // Reload the bundled page; didFinish replays the latest snapshot without a server request.
        recoverPage(reason: "web content process")
    }
}
