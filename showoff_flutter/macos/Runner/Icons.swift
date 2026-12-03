import Foundation

#if canImport(AppKit)
  import AppKit
  import CoreText
  import SwiftUI
#endif

// The one icon set (DESIGN.md section 5, Icons): Lucide, from the font file
// Flutter bundles (`showoff_flutter/assets/icons/lucide.ttf`, lucide-static
// 1.85.0, ISC). Views use these names, never a raw code point or an SF
// Symbol. The same names, with the same code points, are in
// `lib/ui/icons.dart`; `RunnerTests/IconsTests.swift` checks this table
// against `assets/icons/lucide.css` and against `icons.dart`.
//
// The table (this enum and `IconFont`'s paths) uses Foundation only, so the
// tests can compile this file outside the app.

/// A ShowOff icon by its semantic name.
enum ShowOffIcon: String, CaseIterable {
  /// Add, more, thicker.
  case add
  /// Remove, less, thinner.
  case remove
  /// Close, dismiss, cancel, done.
  case close
  /// Information.
  case info
  /// An error beside its words.
  case error
  /// A warning beside its words.
  case warning
  /// Drag to reorder.
  case dragHandle
  /// Search field.
  case search
  /// Undo.
  case undo
  /// Redo.
  case redo
  /// Delete, clear, discard.
  case trash
  /// Copy.
  case copy
  /// Save to a file.
  case save
  /// Reveal in Finder.
  case reveal
  /// Retry.
  case retry
  /// Remove from a list.
  case removeItem
  /// Import files.
  case importFiles
  /// An imported item.
  case imported
  /// Exported since the last edit.
  case exported
  /// Add from the library.
  case addFromLibrary
  /// A picture or slide.
  case image
  /// A video clip.
  case clip
  /// A video recording.
  case video
  /// A storyboard.
  case storyboard
  /// A show.
  case show
  /// A whole display.
  case display
  /// One window.
  case window
  /// A region of the screen, or a fill crop.
  case region
  /// Speaker notes.
  case notes
  /// Play, resume.
  case play
  /// Pause.
  case pause
  /// Stop.
  case stop
  /// Recording, kept in the recording.
  case record
  /// Add a marker.
  case marker
  /// Restart.
  case restart
  /// Go to the start.
  case skipBack
  /// Back a second.
  case rewind
  /// Back a frame.
  case stepBack
  /// Forward a frame.
  case stepForward
  /// Forward a second.
  case fastForward
  /// Go to the end.
  case skipForward
  /// Opens a menu.
  case chevronDown
  /// Zoom in.
  case zoomIn
  /// Zoom out.
  case zoomOut
  /// Fit to the window.
  case fit
  /// Crop.
  case crop
  /// Microphone, voiceover.
  case mic
  /// Microphone off.
  case micOff
  /// System audio.
  case volume
  /// System audio off.
  case volumeOff
  /// The pointer left out.
  case pointerOff
  /// Delay or countdown before a capture.
  case timer
  /// Text recognition: the Text kind and Copy text.
  case scanText
  /// Listen back.
  case headphones
  /// Drawing on the screen.
  case drawing
  /// Select tool.
  case select
  /// Arrow tool.
  case arrow
  /// Line tool.
  case line
  /// Rectangle tool.
  case rectangle
  /// Ellipse tool.
  case ellipse
  /// Pen tool.
  case pen
  /// Text tool.
  case text
  /// Callout tool.
  case callout
  /// Step number tool.
  case step
  /// Highlight tool.
  case highlight
  /// Spotlight annotation.
  case spotlight
  /// Blur tool.
  case blur
  /// Pixelate tool.
  case pixelate
  /// Strokes fade.
  case fade
  /// Laser pointer.
  case laser
  /// Spotlight pointer.
  case spotlightPointer
  /// Zoom lens.
  case lens
  /// Play badge on a recording's picture.
  case playBadge

  /// The glyph's code point in the Lucide font.
  var codePoint: UInt32 { lucide.codePoint }

  /// The glyph's Lucide name (`lucide.css`, `.icon-<name>`).
  var lucideName: String { lucide.name }

  /// The glyph as a one-character string in the Lucide font.
  var glyph: String { Unicode.Scalar(codePoint).map { String(Character($0)) } ?? "" }

  private var lucide: (codePoint: UInt32, name: String) {
    switch self {
    case .add: return (0xE13D, "plus")
    case .remove: return (0xE11C, "minus")
    case .close: return (0xE1B2, "x")
    case .info: return (0xE0F9, "info")
    case .error: return (0xE077, "circle-alert")
    case .warning: return (0xE193, "triangle-alert")
    case .dragHandle: return (0xE0EB, "grip-vertical")
    case .search: return (0xE151, "search")
    case .undo: return (0xE2A1, "undo-2")
    case .redo: return (0xE2A0, "redo-2")
    case .trash: return (0xE18E, "trash-2")
    case .copy: return (0xE09E, "copy")
    case .save: return (0xE0B2, "download")
    case .reveal: return (0xE247, "folder-open")
    case .retry: return (0xE145, "refresh-cw")
    case .removeItem: return (0xE07E, "circle-minus")
    case .importFiles: return (0xE0C5, "file-input")
    case .imported: return (0xE22F, "import")
    case .exported: return (0xE155, "share")
    case .addFromLibrary: return (0xE1F7, "image-plus")
    case .image: return (0xE0F6, "image")
    case .clip: return (0xE0D0, "film")
    case .video: return (0xE1A5, "video")
    case .storyboard: return (0xE4CE, "gallery-horizontal")
    case .show: return (0xE4AE, "presentation")
    case .display: return (0xE11D, "monitor")
    case .window: return (0xE426, "app-window")
    case .region: return (0xE1CB, "square-dashed")
    case .notes: return (0xE599, "notepad-text")
    case .play: return (0xE13C, "play")
    case .pause: return (0xE12E, "pause")
    case .stop: return (0xE167, "square")
    case .record: return (0xE345, "circle-dot")
    case .marker: return (0xE0D1, "flag")
    case .restart: return (0xE148, "rotate-ccw")
    case .skipBack: return (0xE15F, "skip-back")
    case .rewind: return (0xE147, "rewind")
    case .stepBack: return (0xE06E, "chevron-left")
    case .stepForward: return (0xE06F, "chevron-right")
    case .fastForward: return (0xE0BD, "fast-forward")
    case .skipForward: return (0xE160, "skip-forward")
    case .chevronDown: return (0xE06D, "chevron-down")
    case .zoomIn: return (0xE1B6, "zoom-in")
    case .zoomOut: return (0xE1B7, "zoom-out")
    case .fit: return (0xE112, "maximize")
    case .crop: return (0xE0AB, "crop")
    case .mic: return (0xE118, "mic")
    case .micOff: return (0xE119, "mic-off")
    case .volume: return (0xE1AB, "volume-2")
    case .volumeOff: return (0xE1AC, "volume-x")
    case .pointerOff: return (0xE5E7, "mouse-pointer-ban")
    case .timer: return (0xE1E0, "timer")
    case .scanText: return (0xE538, "scan-text")
    case .headphones: return (0xE0F1, "headphones")
    case .drawing: return (0xE1F9, "pencil")
    case .select: return (0xE1C3, "mouse-pointer-2")
    case .arrow: return (0xE04D, "arrow-up-right")
    case .line: return (0xE51D, "slash")
    case .rectangle: return (0xE167, "square")
    case .ellipse: return (0xE076, "circle")
    case .pen: return (0xE67A, "line-squiggle")
    case .text: return (0xE198, "type")
    case .callout: return (0xE117, "message-square")
    case .step: return (0xE804, "numbers")
    case .highlight: return (0xE0F4, "highlighter")
    case .spotlight: return (0xE4B1, "circle-dot-dashed")
    case .blur: return (0xE0B5, "droplets")
    case .pixelate: return (0xE0E9, "grid-3x3")
    case .fade: return (0xE1F5, "history")
    case .laser: return (0xE7CC, "laser")
    case .spotlightPointer: return (0xE0D3, "flashlight")
    case .lens: return (0xE1B6, "zoom-in")
    case .playBadge: return (0xE080, "circle-play")
    }
  }
}

/// Where the Lucide font is. Swift registers the file Flutter already
/// bundles in `App.framework` (no second copy in the app); it is there
/// whether or not a Flutter engine is running.
enum IconFont {
  /// The font's PostScript and family name.
  static let name = "lucide"

  /// The font inside `App.framework/Resources` (pubspec `fonts:` entry).
  static let flutterAssetPath = "flutter_assets/assets/icons/lucide.ttf"

  /// The bundled font file, if the app has one.
  static func url(in bundle: Bundle = .main) -> URL? {
    guard let frameworks = bundle.privateFrameworksURL,
      let app = Bundle(url: frameworks.appendingPathComponent("App.framework")),
      let resources = app.resourceURL
    else { return nil }
    let url = resources.appendingPathComponent(flutterAssetPath)
    return FileManager.default.fileExists(atPath: url.path) ? url : nil
  }
}

#if canImport(AppKit)
  extension IconFont {
    /// Registers the font for this process, once, on first use of an icon.
    static let isRegistered: Bool = register()

    @discardableResult
    static func register(url: URL? = IconFont.url()) -> Bool {
      guard let url else {
        NSLog("ShowOff: icon font not found in App.framework (\(flutterAssetPath))")
        return false
      }
      var error: Unmanaged<CFError>?
      if CTFontManagerRegisterFontsForURL(url as CFURL, .process, &error) { return true }
      let cfError = error?.takeRetainedValue()
      if let cfError, CFErrorGetCode(cfError) == CTFontManagerError.alreadyRegistered.rawValue { return true }
      NSLog("ShowOff: icon font not registered: \(cfError.map { String(describing: $0) } ?? "unknown error")")
      return false
    }
  }

  /// A Lucide icon in SwiftUI: 16 points in controls (DESIGN.md section 5),
  /// coloured by the environment's foreground colour like text.
  struct IconView: View {
    let icon: ShowOffIcon
    var size: CGFloat

    init(_ icon: ShowOffIcon, size: CGFloat = 16) {
      self.icon = icon
      self.size = size
    }

    var body: some View {
      let _ = IconFont.isRegistered
      // The font's em box is its ascent (descent 0), so a size by size
      // frame holds the whole 24-unit Lucide canvas.
      Text(verbatim: icon.glyph)
        .font(.custom(IconFont.name, fixedSize: size))
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
  }

  extension ShowOffIcon {
    /// The icon as a template image for AppKit views (`contentTintColor`
    /// colours it), size by size points.
    func image(size: CGFloat = 16, accessibilityDescription: String? = nil) -> NSImage {
      _ = IconFont.isRegistered
      let glyph = self.glyph
      let image = NSImage(size: NSSize(width: size, height: size), flipped: false) { rect in
        guard let font = NSFont(name: IconFont.name, size: size) else { return false }
        let text = NSAttributedString(string: glyph, attributes: [.font: font, .foregroundColor: NSColor.black])
        text.draw(at: NSPoint(x: rect.minX + (rect.width - text.size().width) / 2, y: rect.minY))
        return true
      }
      image.isTemplate = true
      image.accessibilityDescription = accessibilityDescription
      return image
    }
  }
#endif
