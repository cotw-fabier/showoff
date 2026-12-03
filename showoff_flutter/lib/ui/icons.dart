import 'package:flutter/widgets.dart';

/// The one icon set (DESIGN.md section 5, Icons): Lucide, from the font
/// bundled at `assets/icons/lucide.ttf` (lucide-static 1.85.0, ISC).
///
/// Views use these names, never a raw code point or a Material icon. The
/// same names, with the same code points, are in
/// `macos/Runner/Icons.swift`; `test/icons_test.dart` and the Swift
/// `IconsTests` check both against `assets/icons/lucide.css`. The comment
/// after each entry is its Lucide name.
abstract final class ShowOffIcons {
  /// The font family declared in `pubspec.yaml`.
  static const String family = 'Lucide';

  /// Icons in controls are 16 points.
  static const double size = 16;

  /// Add, more, thicker.
  static const IconData add = IconData(0xe13d, fontFamily: family); // plus

  /// Remove, less, thinner.
  static const IconData remove = IconData(0xe11c, fontFamily: family); // minus

  /// Close, dismiss, cancel, done.
  static const IconData close = IconData(0xe1b2, fontFamily: family); // x

  /// Information.
  static const IconData info = IconData(0xe0f9, fontFamily: family); // info

  /// An error beside its words.
  static const IconData error = IconData(
    0xe077,
    fontFamily: family,
  ); // circle-alert

  /// A warning beside its words.
  static const IconData warning = IconData(
    0xe193,
    fontFamily: family,
  ); // triangle-alert

  /// Drag to reorder.
  static const IconData dragHandle = IconData(
    0xe0eb,
    fontFamily: family,
  ); // grip-vertical

  /// Search field.
  static const IconData search = IconData(0xe151, fontFamily: family); // search

  /// Undo.
  static const IconData undo = IconData(0xe2a1, fontFamily: family); // undo-2

  /// Redo.
  static const IconData redo = IconData(0xe2a0, fontFamily: family); // redo-2

  /// Delete, clear, discard.
  static const IconData trash = IconData(0xe18e, fontFamily: family); // trash-2

  /// Copy.
  static const IconData copy = IconData(0xe09e, fontFamily: family); // copy

  /// Save to a file.
  static const IconData save = IconData(0xe0b2, fontFamily: family); // download

  /// Reveal in Finder.
  static const IconData reveal = IconData(
    0xe247,
    fontFamily: family,
  ); // folder-open

  /// Retry.
  static const IconData retry = IconData(
    0xe145,
    fontFamily: family,
  ); // refresh-cw

  /// Remove from a list.
  static const IconData removeItem = IconData(
    0xe07e,
    fontFamily: family,
  ); // circle-minus

  /// Import files.
  static const IconData importFiles = IconData(
    0xe0c5,
    fontFamily: family,
  ); // file-input

  /// An imported item.
  static const IconData imported = IconData(
    0xe22f,
    fontFamily: family,
  ); // import

  /// Exported since the last edit.
  static const IconData exported = IconData(
    0xe155,
    fontFamily: family,
  ); // share

  /// Add from the library.
  static const IconData addFromLibrary = IconData(
    0xe1f7,
    fontFamily: family,
  ); // image-plus

  /// A picture or slide.
  static const IconData image = IconData(0xe0f6, fontFamily: family); // image

  /// A video clip.
  static const IconData clip = IconData(0xe0d0, fontFamily: family); // film

  /// A video recording.
  static const IconData video = IconData(0xe1a5, fontFamily: family); // video

  /// A storyboard.
  static const IconData storyboard = IconData(
    0xe4ce,
    fontFamily: family,
  ); // gallery-horizontal

  /// A show.
  static const IconData show = IconData(
    0xe4ae,
    fontFamily: family,
  ); // presentation

  /// A whole display.
  static const IconData display = IconData(
    0xe11d,
    fontFamily: family,
  ); // monitor

  /// One window.
  static const IconData window = IconData(
    0xe426,
    fontFamily: family,
  ); // app-window

  /// A region of the screen, or a fill crop.
  static const IconData region = IconData(
    0xe1cb,
    fontFamily: family,
  ); // square-dashed

  /// Speaker notes.
  static const IconData notes = IconData(
    0xe599,
    fontFamily: family,
  ); // notepad-text

  /// Play, resume.
  static const IconData play = IconData(0xe13c, fontFamily: family); // play

  /// Pause.
  static const IconData pause = IconData(0xe12e, fontFamily: family); // pause

  /// Stop.
  static const IconData stop = IconData(0xe167, fontFamily: family); // square

  /// Recording, kept in the recording.
  static const IconData record = IconData(
    0xe345,
    fontFamily: family,
  ); // circle-dot

  /// Add a marker.
  static const IconData marker = IconData(0xe0d1, fontFamily: family); // flag

  /// Restart.
  static const IconData restart = IconData(
    0xe148,
    fontFamily: family,
  ); // rotate-ccw

  /// Go to the start.
  static const IconData skipBack = IconData(
    0xe15f,
    fontFamily: family,
  ); // skip-back

  /// Back a second.
  static const IconData rewind = IconData(0xe147, fontFamily: family); // rewind

  /// Back a frame.
  static const IconData stepBack = IconData(
    0xe06e,
    fontFamily: family,
  ); // chevron-left

  /// Forward a frame.
  static const IconData stepForward = IconData(
    0xe06f,
    fontFamily: family,
  ); // chevron-right

  /// Forward a second.
  static const IconData fastForward = IconData(
    0xe0bd,
    fontFamily: family,
  ); // fast-forward

  /// Go to the end.
  static const IconData skipForward = IconData(
    0xe160,
    fontFamily: family,
  ); // skip-forward

  /// Opens a menu.
  static const IconData chevronDown = IconData(
    0xe06d,
    fontFamily: family,
  ); // chevron-down

  /// Zoom in.
  static const IconData zoomIn = IconData(
    0xe1b6,
    fontFamily: family,
  ); // zoom-in

  /// Zoom out.
  static const IconData zoomOut = IconData(
    0xe1b7,
    fontFamily: family,
  ); // zoom-out

  /// Fit to the window.
  static const IconData fit = IconData(0xe112, fontFamily: family); // maximize

  /// Crop.
  static const IconData crop = IconData(0xe0ab, fontFamily: family); // crop

  /// Microphone, voiceover.
  static const IconData mic = IconData(0xe118, fontFamily: family); // mic

  /// Microphone off.
  static const IconData micOff = IconData(
    0xe119,
    fontFamily: family,
  ); // mic-off

  /// System audio.
  static const IconData volume = IconData(
    0xe1ab,
    fontFamily: family,
  ); // volume-2

  /// System audio off.
  static const IconData volumeOff = IconData(
    0xe1ac,
    fontFamily: family,
  ); // volume-x

  /// The pointer left out.
  static const IconData pointerOff = IconData(
    0xe5e7,
    fontFamily: family,
  ); // mouse-pointer-ban

  /// Delay or countdown before a capture.
  static const IconData timer = IconData(0xe1e0, fontFamily: family); // timer

  /// Text recognition: the Text kind and Copy text.
  static const IconData scanText = IconData(
    0xe538,
    fontFamily: family,
  ); // scan-text

  /// Listen back.
  static const IconData headphones = IconData(
    0xe0f1,
    fontFamily: family,
  ); // headphones

  /// Drawing on the screen.
  static const IconData drawing = IconData(
    0xe1f9,
    fontFamily: family,
  ); // pencil

  /// Select tool.
  static const IconData select = IconData(
    0xe1c3,
    fontFamily: family,
  ); // mouse-pointer-2

  /// Arrow tool.
  static const IconData arrow = IconData(
    0xe04d,
    fontFamily: family,
  ); // arrow-up-right

  /// Line tool.
  static const IconData line = IconData(0xe51d, fontFamily: family); // slash

  /// Rectangle tool.
  static const IconData rectangle = IconData(
    0xe167,
    fontFamily: family,
  ); // square

  /// Ellipse tool.
  static const IconData ellipse = IconData(
    0xe076,
    fontFamily: family,
  ); // circle

  /// Pen tool.
  static const IconData pen = IconData(
    0xe67a,
    fontFamily: family,
  ); // line-squiggle

  /// Text tool.
  static const IconData text = IconData(0xe198, fontFamily: family); // type

  /// Callout tool.
  static const IconData callout = IconData(
    0xe117,
    fontFamily: family,
  ); // message-square

  /// Step number tool.
  static const IconData step = IconData(0xe804, fontFamily: family); // numbers

  /// Highlight tool.
  static const IconData highlight = IconData(
    0xe0f4,
    fontFamily: family,
  ); // highlighter

  /// Spotlight annotation.
  static const IconData spotlight = IconData(
    0xe4b1,
    fontFamily: family,
  ); // circle-dot-dashed

  /// Blur tool.
  static const IconData blur = IconData(0xe0b5, fontFamily: family); // droplets

  /// Pixelate tool.
  static const IconData pixelate = IconData(
    0xe0e9,
    fontFamily: family,
  ); // grid-3x3

  /// Strokes fade.
  static const IconData fade = IconData(0xe1f5, fontFamily: family); // history

  /// Laser pointer.
  static const IconData laser = IconData(0xe7cc, fontFamily: family); // laser

  /// Spotlight pointer.
  static const IconData spotlightPointer = IconData(
    0xe0d3,
    fontFamily: family,
  ); // flashlight

  /// Zoom lens.
  static const IconData lens = IconData(0xe1b6, fontFamily: family); // zoom-in

  /// Play badge on a recording's picture.
  static const IconData playBadge = IconData(
    0xe080,
    fontFamily: family,
  ); // circle-play

  /// Every icon by its ShowOff name.
  static const Map<String, IconData> all = {
    'add': add,
    'remove': remove,
    'close': close,
    'info': info,
    'error': error,
    'warning': warning,
    'dragHandle': dragHandle,
    'search': search,
    'undo': undo,
    'redo': redo,
    'trash': trash,
    'copy': copy,
    'save': save,
    'reveal': reveal,
    'retry': retry,
    'removeItem': removeItem,
    'importFiles': importFiles,
    'imported': imported,
    'exported': exported,
    'addFromLibrary': addFromLibrary,
    'image': image,
    'clip': clip,
    'video': video,
    'storyboard': storyboard,
    'show': show,
    'display': display,
    'window': window,
    'region': region,
    'notes': notes,
    'play': play,
    'pause': pause,
    'stop': stop,
    'record': record,
    'marker': marker,
    'restart': restart,
    'skipBack': skipBack,
    'rewind': rewind,
    'stepBack': stepBack,
    'stepForward': stepForward,
    'fastForward': fastForward,
    'skipForward': skipForward,
    'chevronDown': chevronDown,
    'zoomIn': zoomIn,
    'zoomOut': zoomOut,
    'fit': fit,
    'crop': crop,
    'mic': mic,
    'micOff': micOff,
    'volume': volume,
    'volumeOff': volumeOff,
    'pointerOff': pointerOff,
    'timer': timer,
    'scanText': scanText,
    'headphones': headphones,
    'drawing': drawing,
    'select': select,
    'arrow': arrow,
    'line': line,
    'rectangle': rectangle,
    'ellipse': ellipse,
    'pen': pen,
    'text': text,
    'callout': callout,
    'step': step,
    'highlight': highlight,
    'spotlight': spotlight,
    'blur': blur,
    'pixelate': pixelate,
    'fade': fade,
    'laser': laser,
    'spotlightPointer': spotlightPointer,
    'lens': lens,
    'playBadge': playBadge,
  };
}
