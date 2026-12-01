import 'dart:async';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:showoff_core/showoff_core.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import 'app/appearance.dart';
import 'app/core_provider.dart';
import 'app/import_center.dart';
import 'app/ui_router.dart';
import 'app/window/window_host.dart';

/// ShowOff starts with no window. The Swift runner owns the status item, the
/// global shortcut and the capture overlay; it asks for the library, settings
/// and editor windows with `ui.request`, which [UiRouter] turns into windows.
Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  // Swift created the core at launch (`so_core_init`); this attaches to it.
  final core = await RealCore.open();
  final host = WindowHost();
  UiRouter(core: core, windows: host).start();
  // After the router: the runner sends `SHOWOFF_DEBUG_OPEN` once this
  // answers `ping` on `showoff/files`.
  final imports = ImportCenter(core)..attach();
  // The system accent and accessibility options; the fallback until the
  // runner answers.
  unawaited(AppearanceSource.instance.attach());

  _debugHooks(core);

  runWidget(
    ProviderScope(
      overrides: [
        coreProvider.overrideWithValue(core),
        importCenterProvider.overrideWithValue(imports),
      ],
      child: WindowHostRoot(host: host),
    ),
  );
}

/// DEBUG HOOKS, for scripted runs from a terminal. Inert unless set.
/// (`SHOWOFF_DEBUG_OPEN` is the runner's: it sends those `ui.request`s
/// itself once Dart listens.)
///
/// - `SHOWOFF_DEBUG_EDIT=latest` (or a capture id): open that capture in
///   the editor at launch.
/// - `SHOWOFF_DEBUG_KEYS=1`: print every key event the framework receives,
///   and whether it believes Command is down, to stdout. Logical 0x0 is an
///   event the embedder chose to ignore.
void _debugHooks(RealCore core) {
  final environment = Platform.environment;
  final edit = environment['SHOWOFF_DEBUG_EDIT'];
  if (edit != null && edit.isNotEmpty) {
    Future<void>(() async {
      final id = edit == 'latest'
          ? (await core.libraryList(const LibraryQuery(limit: 1)))
                .items
                .firstOrNull
                ?.id
          : edit;
      if (id != null) {
        await core.uiRequest(UiAction.editorOpen, args: {'id': id});
      }
    }).ignore();
  }
  if (environment['SHOWOFF_DEBUG_KEYS'] != null) {
    // The binding installs its own handler late; wrap it once it has.
    Future<void>.delayed(const Duration(seconds: 2), () {
      final dispatcher = WidgetsBinding.instance.platformDispatcher;
      final next = dispatcher.onKeyData;
      dispatcher.onKeyData = (data) {
        final handled = next?.call(data) ?? false;
        // ignore: avoid_print
        print(
          'showoff: key ${data.type.name} '
          'logical=0x${data.logical.toRadixString(16)} '
          '${data.synthesized ? 'synthesized ' : ''}'
          'meta=${HardwareKeyboard.instance.isMetaPressed}',
        );
        return handled;
      };
    });
  }
}
