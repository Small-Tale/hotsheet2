/// Coalesces the native saver view's frame requests while WebKit renders asynchronously.
struct SaverPresentation {
    private(set) var isActive = false
    private(set) var isPageReady = false
    private var revision = 0
    private var pending = false
    private var inFlight: Int?

    mutating func start() -> Bool {
        guard !isActive else { return false }
        isActive = true
        return true
    }

    mutating func stop() -> Bool {
        guard isActive else { return false }
        isActive = false
        invalidatePage()
        return true
    }

    mutating func invalidatePage() {
        isPageReady = false
        pending = false
        revision += 1
        // A request retains its slot until completion or disposal of the renderer.
    }

    /// A removed renderer might never complete its request. Its frame token is obsolete.
    mutating func rendererDidDispose() {
        inFlight = nil
    }

    mutating func pageDidFinish() {
        guard isActive else { return }
        isPageReady = true
        requestFrame()
    }

    mutating func requestFrame() {
        guard isActive else { return }
        revision += 1
        pending = true
    }

    mutating func beginFrame() -> Int? {
        guard isActive, isPageReady, pending, inFlight == nil else { return nil }
        pending = false
        inFlight = revision
        return revision
    }

    /// Returns whether the completed frame is still current and can become visible.
    mutating func finishFrame(_ frame: Int) -> Bool {
        guard inFlight == frame else { return false }
        inFlight = nil
        return isActive && isPageReady && revision == frame
    }
}
