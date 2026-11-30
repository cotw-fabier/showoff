/// How shortcuts are written for people.
///
/// The global capture shortcut is registered by the Swift runner from
/// `Settings.primaryShortcut`; Dart only displays it.
library;

const _modifierGlyphs = {
  'ctrl': '⌃',
  'control': '⌃',
  'alt': '⌥',
  'option': '⌥',
  'shift': '⇧',
  'cmd': '⌘',
  'command': '⌘',
  'super': '⌘',
};

// Apple's order: control, option, shift, command.
const _modifierOrder = ['⌃', '⌥', '⇧', '⌘'];

const _keyGlyphs = {
  'space': 'Space',
  'tab': '⇥',
  'enter': '↩',
  'escape': '⎋',
  'esc': '⎋',
  'backspace': '⌫',
  'delete': '⌦',
  'up': '↑',
  'down': '↓',
  'left': '←',
  'right': '→',
  'home': '↖',
  'end': '↘',
  'pageup': '⇞',
  'pagedown': '⇟',
};

/// `cmd+shift+2` as `⇧⌘2`. Text that is not an accelerator comes back as is.
String formatAccelerator(String accelerator) {
  final parts = accelerator.trim().toLowerCase().split('+');
  if (parts.isEmpty || parts.last.isEmpty) return accelerator;
  final modifiers = <String>{};
  for (final part in parts.take(parts.length - 1)) {
    final glyph = _modifierGlyphs[part];
    if (glyph == null) return accelerator;
    modifiers.add(glyph);
  }
  final key = _keyGlyphs[parts.last] ?? parts.last.toUpperCase();
  return '${_modifierOrder.where(modifiers.contains).join()}$key';
}
