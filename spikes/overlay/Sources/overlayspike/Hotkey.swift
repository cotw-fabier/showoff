import AppKit
import Carbon.HIToolbox

/// Carbon global hotkey (no TCC permission needed).
/// action(handlerEntryTime, carbonEventTime) both on the mach clock, seconds.
var hotKeyAction: ((Double, Double) -> Void)?
/// Synthetic presses posted at launch to warm the Carbon dispatch path; ignored by the handler.
var hotKeyWarmupsPending = 0
func warmHotKeyPath() {
    hotKeyWarmupsPending += 1
    _ = postSyntheticCarbonHotKey()
}
private var hotKeyRef: EventHotKeyRef?
private var hotKeyHandlerRef: EventHandlerRef?
let hotKeyID = EventHotKeyID(signature: OSType(0x53484F46) /* 'SHOF' */, id: 1)

let keyCodes: [String: Int] = [
    "f13": kVK_F13, "f14": kVK_F14, "9": kVK_ANSI_9, "o": kVK_ANSI_O, "2": kVK_ANSI_2,
]

@discardableResult
func registerHotKey(keyCode: Int, modifiers: Int = controlKey | optionKey | cmdKey) -> OSStatus {
    var spec = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
    let st1 = InstallEventHandler(GetApplicationEventTarget(), { _, event, _ -> OSStatus in
        let t = nowS()
        if hotKeyWarmupsPending > 0 { hotKeyWarmupsPending -= 1; return noErr }
        let et = event.map { GetEventTime($0) } ?? 0
        hotKeyAction?(t, et)
        return noErr
    }, 1, &spec, nil, &hotKeyHandlerRef)
    let st2 = RegisterEventHotKey(UInt32(keyCode), UInt32(modifiers), hotKeyID, GetApplicationEventTarget(), 0, &hotKeyRef)
    return st1 != noErr ? st1 : st2
}

func unregisterHotKey() {
    if let r = hotKeyRef { UnregisterEventHotKey(r) }
    hotKeyRef = nil
}

/// Posts a kEventHotKeyPressed Carbon event to the main event queue: the same
/// event the WindowServer delivers for a real press, minus the HID and
/// WindowServer hop. Exercises queue -> NSApp run loop -> Carbon dispatcher ->
/// our handler.
func postSyntheticCarbonHotKey() -> OSStatus {
    var ev: EventRef?
    var st = CreateEvent(nil, OSType(kEventClassKeyboard), UInt32(kEventHotKeyPressed),
                         GetCurrentEventTime(), EventAttributes(kEventAttributeNone), &ev)
    guard st == noErr, let ev else { return st }
    var hk = hotKeyID
    st = SetEventParameter(ev, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID),
                           MemoryLayout<EventHotKeyID>.size, &hk)
    guard st == noErr else { return st }
    st = PostEventToQueue(GetMainEventQueue(), ev, EventPriority(kEventPriorityStandard))
    ReleaseEvent(ev)
    return st
}

/// Real key event through the HID tap. Needs Accessibility / post-event access
/// for the responsible (launching) process.
/// Created once at launch so its setup cost is not charged to the first trigger.
let cgSource = CGEventSource(stateID: .hidSystemState)

func postCGKey(keyCode: Int, flags: CGEventFlags) {
    let env = ProcessInfo.processInfo.environment
    let src = cgSource
    let tap: CGEventTapLocation = env["CG_TAP"] == "session" ? .cgSessionEventTap : .cghidEventTap
    var f = flags
    // Function keys carry the fn flag on a real keyboard; without it the
    // synthetic F13 does not match the registered hotkey (observed on 26.3).
    if keyCode == kVK_F13 || keyCode == kVK_F14 { f.insert(.maskSecondaryFn) }
    if let d = CGEvent(keyboardEventSource: src, virtualKey: CGKeyCode(keyCode), keyDown: true) {
        d.flags = f
        d.post(tap: tap)
    }
    if let u = CGEvent(keyboardEventSource: src, virtualKey: CGKeyCode(keyCode), keyDown: false) {
        u.flags = f
        u.post(tap: tap)
    }
}
