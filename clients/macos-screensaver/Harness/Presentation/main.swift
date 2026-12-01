func require(_ condition: Bool, _ message: String) {
    guard condition else { fatalError(message) }
}

var presentation = SaverPresentation()
require(presentation.beginFrame() == nil, "an unattached saver cannot capture frames")
require(presentation.start(), "window attachment starts the saver")
require(!presentation.start(), "animation start after attachment is idempotent")
presentation.requestFrame()
require(presentation.beginFrame() == nil, "the page must finish before any capture")
presentation.pageDidFinish()
let first = presentation.beginFrame()!
presentation.requestFrame()
presentation.requestFrame()
require(presentation.beginFrame() == nil, "changes must coalesce until the first capture returns")
require(!presentation.finishFrame(first), "a superseded frame cannot replace the image")
let latest = presentation.beginFrame()!
require(!presentation.finishFrame(first), "a late duplicate cannot affect an active frame")
require(presentation.finishFrame(latest), "show the latest successful frame")
require(presentation.beginFrame() == nil, "a successful frame drains all coalesced work")

presentation.requestFrame()
let replacedPage = presentation.beginFrame()!
presentation.invalidatePage()
require(presentation.beginFrame() == nil, "an invalidated page cannot start another capture")
presentation.rendererDidDispose()
presentation.pageDidFinish()
let recoveredFrame = presentation.beginFrame()!
require(!presentation.finishFrame(replacedPage), "late completion cannot affect the replacement renderer")
require(presentation.finishFrame(recoveredFrame), "recovery can present without waiting for the old renderer")

presentation.requestFrame()
let detachedFrame = presentation.beginFrame()!
require(presentation.stop(), "window detach stops the saver")
require(!presentation.stop(), "a later animation stop is idempotent")
presentation.rendererDidDispose()
presentation.pageDidFinish()
presentation.requestFrame()
require(presentation.beginFrame() == nil, "late work after detach cannot start a capture")

require(presentation.start(), "reattach starts a fresh page")
presentation.pageDidFinish()
let reattached = presentation.beginFrame()!
require(!presentation.finishFrame(detachedFrame), "reattach cannot accept the detached frame")
require(presentation.finishFrame(reattached), "the reattached page can present its own frame")
print("OK: saver presentation lifecycle and capture coalescing")
