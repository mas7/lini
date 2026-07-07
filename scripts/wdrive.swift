// wdrive — post keyboard events to a specific macOS process by PID (no focus steal), and list
// windows by owner. Compiled on demand by scripts/lini-live.sh. macOS-only; the controlling
// terminal needs Accessibility permission. Drives a backgrounded app via CGEvent.postToPid.
import Cocoa
import CoreGraphics

let args = CommandLine.arguments

func listWindows(owner: String) {
    let opts = CGWindowListOption(arrayLiteral: .optionOnScreenOnly)
    guard let list = CGWindowListCopyWindowInfo(opts, kCGNullWindowID) as? [[String: Any]] else { return }
    for w in list {
        let name = (w[kCGWindowOwnerName as String] as? String) ?? ""
        if name.lowercased().contains(owner.lowercased()) {
            let wid = (w[kCGWindowNumber as String] as? Int) ?? -1
            let pid = (w[kCGWindowOwnerPID as String] as? Int) ?? -1
            print("windowID=\(wid) pid=\(pid) owner=\(name)")
        }
    }
}

func postKey(pid: pid_t, kc: CGKeyCode, flags: CGEventFlags) {
    let src = CGEventSource(stateID: .hidSystemState)
    guard let down = CGEvent(keyboardEventSource: src, virtualKey: kc, keyDown: true),
          let up   = CGEvent(keyboardEventSource: src, virtualKey: kc, keyDown: false) else { return }
    down.flags = flags; up.flags = flags
    down.postToPid(pid)
    usleep(25000)
    up.postToPid(pid)
    usleep(25000)
}

switch args.count > 1 ? args[1] : "" {
case "list":
    listWindows(owner: args.count > 2 ? args[2] : "lini")
case "key":
    let pid = pid_t(args[2])!
    let kc = CGKeyCode(UInt16(args[3])!)
    var f: CGEventFlags = []
    if args.contains("cmd")   { f.insert(.maskCommand) }
    if args.contains("shift") { f.insert(.maskShift) }
    if args.contains("opt")   { f.insert(.maskAlternate) }
    if args.contains("ctrl")  { f.insert(.maskControl) }
    postKey(pid: pid, kc: kc, flags: f)
default:
    print("usage: wdrive list [owner] | key <pid> <keycode> [cmd shift opt ctrl]")
}
