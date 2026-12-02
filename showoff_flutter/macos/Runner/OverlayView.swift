import AppKit
import IOSurface
import QuartzCore

/// Everything one display's overlay shows, computed by `OverlayController`.
/// Rects and points are in the view's coordinates (points, y up).
struct OverlayViewState: Equatable {
  /// Video mode (`V`): the selection arms a recording.
  var video = false
  /// Pick mode (wave 20261201054417): the selection becomes a show scene.
  var pick = false
  /// The undimmed area: the selection, the hovered window or the display.
  var hole: CGRect?
  var crosshair: CGPoint?
  /// Pixel size of the selection, drawn beside it.
  var readout: String?
  /// Name of the hovered window or display, drawn inside the hole.
  var tag: String?
  /// An armed region: resize handles on the hole (wave 20261202082141).
  var handles = false
}

/// Marks drawn straight onto the frozen screen to measure it: the dim, the
/// crosshair, the loupe's grid. They are part of the picture being aimed at,
/// not chrome, so they are not float tokens (wave 20261201183521).
enum OverlayInk {
  static let dim = CGColor(gray: 0, alpha: 0.32)
  static let crosshair = CGColor(gray: 1, alpha: 0.85)
  static let selection = CGColor(gray: 1, alpha: 1)
  static let grid = CGColor(gray: 1, alpha: 0.16)
  /// The latency bench's corner patch (`OverlayBench`), never shown to users.
  static let benchPatch = CGColor(red: 1, green: 0, blue: 1, alpha: 1)
}

/// A label on the float backing (the No Bare Pixels Rule), in the
/// tooltip's shape.
final class PillLabel: CALayer {
  private let text = CATextLayer()
  private var inset = CGSize(width: Tok.Floats.tooltipPaddingH, height: Tok.Floats.tooltipPaddingV)
  private var radius = Tok.Floats.tooltipRadius

  init(scale: CGFloat) {
    super.init()
    MainActor.assumeIsolated { FloatLayerStyle.apply(to: self, radius: radius) }
    text.contentsScale = scale
    text.isWrapped = true
    text.alignmentMode = .center
    addSublayer(text)
    isHidden = true
  }

  override init(layer: Any) { super.init(layer: layer) }
  required init?(coder: NSCoder) { fatalError("not used") }

  /// Control with tabular digits: pixel sizes and coordinates do not jitter.
  static let font = Tok.Typography.control.nsDigitsFont()

  func set(_ plain: String) {
    set(NSAttributedString(string: plain, attributes: [.font: Self.font, .foregroundColor: Tok.Colors.floatText.ns]))
  }

  /// Sets the text and resizes to fit. Position it afterwards.
  func set(_ string: NSAttributedString) {
    // The backing follows Increase Contrast and Reduce Transparency.
    MainActor.assumeIsolated { FloatLayerStyle.apply(to: self, radius: radius) }
    text.string = string
    let size = string.boundingRect(
      with: CGSize(width: 2000, height: 400), options: [.usesLineFragmentOrigin, .usesFontLeading]
    ).size
    bounds = CGRect(
      x: 0, y: 0, width: ceil(size.width) + inset.width * 2, height: ceil(size.height) + inset.height * 2)
    text.frame = bounds.insetBy(dx: inset.width, dy: inset.height)
  }
}

/// The loupe beside the cursor in region mode: a nearest-neighbour zoom of
/// the display snapshot taken when the overlay opened, a pixel grid, and the
/// cursor's pixel coordinates. The snapshot is an IOSurface used directly as
/// layer contents; moving the loupe only changes `contentsRect`, so no pixel
/// is copied per mouse move.
final class MagnifierLayer: CALayer {
  static let cells = 17
  static let cellSize: CGFloat = 8
  static let side = CGFloat(cells) * cellSize
  static let labelGap: CGFloat = 6

  private let lens = CALayer()
  private let image = CALayer()
  private let grid = CAShapeLayer()
  private let centre = CAShapeLayer()
  private let coordinates: PillLabel
  private var surfaceSize: (width: Int, height: Int)?

  init(scale: CGFloat) {
    coordinates = PillLabel(scale: scale)
    super.init()
    let side = Self.side
    lens.frame = CGRect(x: 0, y: 0, width: side, height: side)
    lens.cornerRadius = Tok.Radius.md
    lens.masksToBounds = true
    lens.borderWidth = 1.5
    lens.borderColor = Tok.Colors.floatText.cgColor
    lens.backgroundColor = Tok.Colors.wellDark.cgColor
    addSublayer(lens)

    image.frame = lens.bounds
    image.magnificationFilter = .nearest
    image.minificationFilter = .nearest
    image.contentsGravity = .resize
    // A snapshot can carry alpha below 255 in a few pixels; draw it opaque
    // (the lens behind it is near-black as well).
    image.isOpaque = true
    lens.addSublayer(image)

    let lines = CGMutablePath()
    for i in 1..<Self.cells {
      let offset = CGFloat(i) * Self.cellSize
      lines.move(to: CGPoint(x: offset, y: 0))
      lines.addLine(to: CGPoint(x: offset, y: side))
      lines.move(to: CGPoint(x: 0, y: offset))
      lines.addLine(to: CGPoint(x: side, y: offset))
    }
    grid.path = lines
    grid.strokeColor = OverlayInk.grid
    grid.lineWidth = 0.5
    grid.fillColor = nil
    grid.frame = lens.bounds
    grid.contentsScale = scale
    lens.addSublayer(grid)

    let middle = CGFloat(Self.cells / 2) * Self.cellSize
    centre.path = CGPath(
      rect: CGRect(x: middle, y: middle, width: Self.cellSize, height: Self.cellSize), transform: nil)
    centre.strokeColor = Tok.Colors.floatText.cgColor
    centre.lineWidth = 1.5
    centre.fillColor = nil
    centre.frame = lens.bounds
    centre.contentsScale = scale
    lens.addSublayer(centre)

    addSublayer(coordinates)
    coordinates.isHidden = false
    isHidden = true
  }

  override init(layer: Any) {
    coordinates = PillLabel(scale: 1)
    super.init(layer: layer)
  }
  required init?(coder: NSCoder) { fatalError("not used") }

  /// The still to zoom into, or nil to show coordinates only.
  func setSurface(_ surface: IOSurface?, widthPx: Int, heightPx: Int) {
    image.contents = surface
    surfaceSize = surface == nil ? nil : (widthPx, heightPx)
    lens.isHidden = surface == nil
  }

  var hasSurface: Bool { surfaceSize != nil }

  /// Centre the loupe on a pixel (display-local, origin top-left) and place
  /// the whole layer near `cursor` inside `bounds` (view coordinates, y up).
  func update(pixelX: Int, pixelY: Int, displayPixels: CGSize, cursor: CGPoint, in bounds: CGRect) {
    coordinates.set("\(pixelX), \(pixelY)")
    let side = Self.side
    let lensShown = surfaceSize != nil
    let height = coordinates.bounds.height + (lensShown ? side + Self.labelGap : 0)
    let width = lensShown ? side : coordinates.bounds.width
    if let size = surfaceSize, displayPixels.width > 0, displayPixels.height > 0 {
      // The snapshot may not be exactly the display's pixel size.
      let sx = CGFloat(size.width) / displayPixels.width
      let sy = CGFloat(size.height) / displayPixels.height
      let half = CGFloat(Self.cells / 2)
      let cells = CGFloat(Self.cells)
      // `contentsRect` is in the layer's unit space, which is y-up here: its
      // origin is the bottom-left of the (upright) image.
      image.contentsRect = CGRect(
        x: (CGFloat(pixelX) * sx - half) / CGFloat(size.width),
        y: (CGFloat(size.height) - (CGFloat(pixelY) * sy + half + 1)) / CGFloat(size.height),
        width: cells / CGFloat(size.width),
        height: cells / CGFloat(size.height))
    }
    // Below and to the right of the cursor; flipped at the screen's edges.
    var origin = CGPoint(x: cursor.x + 18, y: cursor.y - 18 - height)
    if origin.x + width > bounds.maxX - 4 { origin.x = cursor.x - 18 - width }
    if origin.y < bounds.minY + 4 { origin.y = cursor.y + 18 }
    frame = CGRect(origin: origin, size: CGSize(width: width, height: height))
    lens.frame = CGRect(x: 0, y: height - side, width: side, height: side)
    coordinates.position = CGPoint(x: width / 2, y: coordinates.bounds.height / 2)
  }
}

/// One display's overlay content. Plain Core Animation: shape, text and
/// solid-colour layers with no bitmap backing of their own.
final class OverlayView: NSView {
  weak var controller: OverlayController?
  let scale: CGFloat
  let magnifier: MagnifierLayer

  private let dim = CAShapeLayer()
  private let border = CAShapeLayer()
  private let hLine = CALayer()
  private let vLine = CALayer()
  private let readout: PillLabel
  private let tagLabel: PillLabel
  /// The armed region's resize handles.
  private let handleLayer = CAShapeLayer()
  /// The capture bar's arrival ring (`CaptureBarPulse`), under the bar.
  let ring = CAShapeLayer()
  private var state: OverlayViewState?

  /// A resize handle's square, and the grace around it for the mouse.
  static let handleSide: CGFloat = 8
  static let handleSlop: CGFloat = 4

  override var acceptsFirstResponder: Bool { false }
  override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

  /// `benchPatch` adds the opaque corner patch the latency bench watches.
  init(frame: NSRect, scale: CGFloat, benchPatch: Bool) {
    self.scale = scale
    magnifier = MagnifierLayer(scale: scale)
    readout = PillLabel(scale: scale)
    tagLabel = PillLabel(scale: scale)
    super.init(frame: frame)
    let root = CALayer()
    root.contentsScale = scale
    layer = root
    wantsLayer = true

    dim.fillColor = OverlayInk.dim
    dim.fillRule = .evenOdd
    dim.frame = bounds
    root.addSublayer(dim)

    border.fillColor = nil
    border.strokeColor = OverlayInk.selection
    border.lineWidth = 1
    border.frame = bounds
    border.contentsScale = scale
    root.addSublayer(border)

    for line in [hLine, vLine] {
      line.backgroundColor = OverlayInk.crosshair
      root.addSublayer(line)
    }
    handleLayer.fillColor = OverlayInk.selection
    handleLayer.strokeColor = Tok.Colors.textLight.cgColor
    handleLayer.lineWidth = 1
    handleLayer.contentsScale = scale
    handleLayer.frame = bounds
    root.addSublayer(handleLayer)
    root.addSublayer(tagLabel)
    root.addSublayer(readout)
    root.addSublayer(magnifier)
    ring.contentsScale = scale
    ring.opacity = 0
    root.addSublayer(ring)

    if benchPatch {
      let patch = CALayer()
      patch.backgroundColor = OverlayInk.benchPatch
      patch.frame = CGRect(x: 0, y: 0, width: 24, height: 24)
      root.addSublayer(patch)
    }
    addTrackingArea(
      NSTrackingArea(
        rect: .zero, options: [.mouseMoved, .mouseEnteredAndExited, .activeAlways, .inVisibleRect, .cursorUpdate],
        owner: self, userInfo: nil))
  }

  required init?(coder: NSCoder) { fatalError("not used") }

  /// Apply a state. The caller wraps this in a transaction with actions off.
  func apply(_ new: OverlayViewState) {
    let old = state
    state = new

    if old?.hole != new.hole || old == nil {
      let path = CGMutablePath()
      path.addRect(bounds)
      if let hole = new.hole, hole.width > 0, hole.height > 0 {
        path.addRect(hole)
        // Just outside the hole, so the line is not part of the capture area.
        border.path = CGPath(rect: hole.insetBy(dx: -0.5, dy: -0.5), transform: nil)
      } else {
        border.path = nil
      }
      dim.path = path
    }
    if old?.video != new.video || old?.pick != new.pick || old == nil {
      // Video mode: a Recording Red selection border (the bar says so too).
      // Pick mode: the accent.
      border.strokeColor =
        new.pick
        ? MainActor.assumeIsolated { FloatAppearance.shared.accent.cgColor }
        : new.video ? Tok.Colors.recordingRed.cgColor : OverlayInk.selection
      border.lineWidth = new.video || new.pick ? 2 : 1
    }

    if let point = new.crosshair {
      hLine.isHidden = false
      vLine.isHidden = false
      let thickness = 1 / scale
      hLine.frame = CGRect(x: 0, y: point.y, width: bounds.width, height: thickness)
      vLine.frame = CGRect(x: point.x, y: 0, width: thickness, height: bounds.height)
    } else {
      hLine.isHidden = true
      vLine.isHidden = true
    }

    if let text = new.readout, let hole = new.hole {
      if old?.readout != text { readout.set(text) }
      readout.isHidden = false
      let size = readout.bounds.size
      var origin = CGPoint(x: hole.maxX - size.width, y: hole.minY - size.height - 6)
      if origin.y < bounds.minY + 4 { origin.y = hole.minY + 6 }
      origin.x = min(max(origin.x, bounds.minX + 4), bounds.maxX - size.width - 4)
      readout.frame.origin = origin
    } else {
      readout.isHidden = true
    }

    if let text = new.tag, let hole = new.hole {
      if old?.tag != text { tagLabel.set(text) }
      tagLabel.isHidden = false
      tagLabel.position = CGPoint(x: hole.midX, y: hole.midY)
    } else {
      tagLabel.isHidden = true
    }

    if old?.hole != new.hole || old?.handles != new.handles || old == nil {
      if new.handles, let hole = new.hole {
        let path = CGMutablePath()
        for (_, square) in SelectionGeometry.handles(of: hole, side: Self.handleSide) {
          path.addRect(square.insetBy(dx: 0.5, dy: 0.5))
        }
        handleLayer.path = path
      } else {
        handleLayer.path = nil
      }
    }
  }

  /// The magnifier follows the mouse more often than the rest changes, so it
  /// is driven apart from `apply`.
  func setMagnifier(at point: CGPoint?) {
    guard let point else {
      magnifier.isHidden = true
      return
    }
    let pixels = CGSize(width: bounds.width * scale, height: bounds.height * scale)
    let px = min(max(Int((point.x * scale).rounded(.down)), 0), Int(pixels.width) - 1)
    let py = min(max(Int(((bounds.height - point.y) * scale).rounded(.down)), 0), Int(pixels.height) - 1)
    magnifier.isHidden = false
    magnifier.update(pixelX: px, pixelY: py, displayPixels: pixels, cursor: point, in: bounds)
  }

  // MARK: Input. The panel is never key; the mouse still arrives.

  private func location(_ event: NSEvent) -> CGPoint { convert(event.locationInWindow, from: nil) }

  // The crosshair cursor only takes effect while ShowOff is the active app
  // (one of its Flutter windows is frontmost). A background app cannot set
  // the system cursor through public API, so over another app the arrow
  // stays and the drawn crosshair lines mark the point.
  override func resetCursorRects() { addCursorRect(bounds, cursor: .crosshair) }
  override func cursorUpdate(with event: NSEvent) { NSCursor.crosshair.set() }
  override func mouseEntered(with event: NSEvent) { controller?.mouseMoved() }
  override func mouseExited(with event: NSEvent) { controller?.mouseMoved() }
  override func mouseMoved(with event: NSEvent) { controller?.mouseMoved() }
  override func mouseDown(with event: NSEvent) { controller?.mouseDown(in: self, at: location(event)) }
  override func mouseDragged(with event: NSEvent) {
    controller?.mouseDragged(
      in: self, at: location(event), shift: event.modifierFlags.contains(.shift),
      option: event.modifierFlags.contains(.option))
  }
  override func mouseUp(with event: NSEvent) { controller?.mouseUp(in: self, at: location(event)) }
  override func rightMouseDown(with event: NSEvent) { controller?.close() }
}
