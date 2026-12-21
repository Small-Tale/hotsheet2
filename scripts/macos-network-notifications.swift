// HS2-V01C3H: observe native network-state notifications without reading their values.
import Foundation
import SystemConfiguration

let started = DispatchTime.now().uptimeNanoseconds
let timestamp = ISO8601DateFormatter()
timestamp.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
let limit = 4096
var emitted = 0

func writeEvent(_ event: String, counts: [String: Int] = [:]) {
    let elapsed = (DispatchTime.now().uptimeNanoseconds - started) / 1_000_000
    let record: [String: Any] = [
        "event": event, "utc": timestamp.string(from: Date()),
        "observer_elapsed_ms": elapsed, "counts": counts,
    ]
    guard let bytes = try? JSONSerialization.data(withJSONObject: record, options: [.sortedKeys]) else { return }
    FileHandle.standardOutput.write(bytes + Data([0x0a]))
}

func categoryCounts(_ keys: [String]) -> [String: Int] {
    var counts: [String: Int] = [:]
    for key in keys {
        // Do not retain or emit the key itself, even for an unexpected notification.
        let category: String
        if key.hasPrefix("State:/Network/Global/") { category = "global" }
        else if key.hasPrefix("State:/Network/Interface/") { category = "interface" }
        else if key.hasPrefix("State:/Network/Service/") { category = "service" }
        else { category = "other" }
        let kind: String
        switch key.split(separator: "/").last {
        case "IPv4": kind = "ipv4"
        case "IPv6": kind = "ipv6"
        case "Link": kind = "link"
        case "DNS": kind = "dns"
        case "Proxies": kind = "proxies"
        default: kind = "other"
        }
        let safeCategory = category == "other" ? category : "\(category)_\(kind)"
        counts[safeCategory, default: 0] += 1
    }
    return counts
}

func recordNotification(_ keys: [String]) {
    if emitted < limit {
        writeEvent("network-state-notification", counts: categoryCounts(keys))
        emitted += 1
    } else if emitted == limit {
        writeEvent("notification-limit-reached")
        emitted += 1
    }
}

if CommandLine.arguments.dropFirst() == ["--self-test"] {
    recordNotification(["State:/Network/Global/IPv4", "State:/Network/Interface/synthetic-interface/Link",
                        "State:/Network/Service/synthetic-service/DNS", "unexpected-synthetic-key"])
    for _ in 0..<limit { recordNotification(["State:/Network/Global/IPv6"]) }
    exit(0)
}

let keys = ["State:/Network/Global/IPv4", "State:/Network/Global/IPv6", "State:/Network/Global/DNS", "State:/Network/Global/Proxies"]
let patterns = ["State:/Network/Interface/[^/]+/(IPv4|IPv6|Link)", "State:/Network/Service/[^/]+/(IPv4|IPv6|DNS|Proxies)"]
let callback: SCDynamicStoreCallBack = { _, changedKeys, _ in
    recordNotification(changedKeys as? [String] ?? [])
}
guard let store = SCDynamicStoreCreate(nil, "Hot Sheet CI network witness" as CFString, callback, nil),
      SCDynamicStoreSetNotificationKeys(store, keys as CFArray, patterns as CFArray),
      let source = SCDynamicStoreCreateRunLoopSource(nil, store, 0) else {
    writeEvent("observer-unavailable")
    exit(1)
}
CFRunLoopAddSource(CFRunLoopGetCurrent(), source, .defaultMode)
writeEvent("ready")
CFRunLoopRun()
