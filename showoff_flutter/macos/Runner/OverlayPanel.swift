import AppKit

/// The capture overlay's window: one per display.
///
/// The configuration is the one measured in the M0 overlay spike
/// (docs/notes/20261130141126-4.md) with one difference decided for M1: the
/// panel never takes key status, so the frontmost app's window stays key and
/// keeps drawing active while the overlay is up. Keys reach the overlay as
/// temporary global hotkeys instead (`TemporaryHotkeys`).
final class OverlayPanel: NSPanel {
  override var canBecomeKey: Bool { false }
  override var canBecomeMain: Bool { false }

  init(screen: NSScreen) {
    super.init(
      contentRect: screen.frame, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
    isOpaque = false
    backgroundColor = .clear
    hasShadow = false
    // Order matters: isFloatingPanel resets the level to .floating, which is
    // under the Dock and the menu bar. Set the level after it.
    isFloatingPanel = true
    level = .screenSaver
    collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
    hidesOnDeactivate = false
    isReleasedWhenClosed = false
    animationBehavior = .none
    isMovable = false
    acceptsMouseMovedEvents = true
    setFrame(screen.frame, display: false)
  }
}

extension NSScreen {
  var displayID: CGDirectDisplayID {
    (deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)?.uint32Value ?? 0
  }
}

/// Conversions between AppKit's global space (origin bottom-left of the
/// primary screen, y up) and CoreGraphics' (origin top-left, y down), which
/// is what the contract uses for global rects.
enum ScreenSpace {
  static var primaryHeight: CGFloat { NSScreen.screens.first?.frame.height ?? 0 }

  static func appKit(fromCG rect: CGRect) -> CGRect {
    CGRect(x: rect.minX, y: primaryHeight - rect.maxY, width: rect.width, height: rect.height)
  }

  static func cg(fromAppKit point: CGPoint) -> CGPoint {
    CGPoint(x: point.x, y: primaryHeight - point.y)
  }
}
