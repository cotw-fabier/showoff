import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../app/core_provider.dart';

/// The settings, kept current from `settings.changed` whichever front-end
/// made the change.
class SettingsController extends AsyncNotifier<Settings> {
  @override
  Future<Settings> build() async {
    final core = ref.watch(coreProvider);
    final events = core.events.listen((event) {
      if (event is SettingsChanged) state = AsyncData(event.settings);
    });
    ref.onDispose(events.cancel);
    return core.getSettings();
  }

  /// Applies [patch]. Throws the core's [CoreException] if it is refused, so
  /// the control that asked can say why.
  Future<void> change(SettingsPatch patch) async {
    final settings = await ref.read(coreProvider).setSettings(patch);
    if (ref.mounted) state = AsyncData(settings);
  }
}

/// The settings.
final settingsProvider = AsyncNotifierProvider<SettingsController, Settings>(
  SettingsController.new,
  retry: (_, _) => null,
);

/// The privacy permissions ShowOff needs.
class PermissionController extends AsyncNotifier<PermissionStatus> {
  @override
  Future<PermissionStatus> build() =>
      ref.watch(coreProvider).permissionStatus();

  /// Asks macOS for [kind].
  Future<void> request(PermissionKind kind) async {
    state = await AsyncValue.guard(
      () => ref.read(coreProvider).requestPermission(kind),
    );
  }

  /// Reads the status again (the user may have changed it in System
  /// Settings).
  Future<void> recheck() async {
    state = await AsyncValue.guard(ref.read(coreProvider).permissionStatus);
  }
}

/// The permission status. Read afresh each time a window that shows it opens.
final permissionProvider =
    AsyncNotifierProvider.autoDispose<PermissionController, PermissionStatus>(
      PermissionController.new,
      retry: (_, _) => null,
    );

/// The audio inputs, kept current from `audio.devices`.
class AudioDevicesController extends AsyncNotifier<List<AudioDevice>> {
  @override
  Future<List<AudioDevice>> build() async {
    final core = ref.watch(coreProvider);
    final events = core.events.listen((event) {
      if (event is AudioDevicesChanged) state = AsyncData(event.inputs);
    });
    ref.onDispose(events.cancel);
    return core.audioDevices();
  }
}

/// The audio inputs. Lives while a window that shows them is open.
final audioDevicesProvider =
    AsyncNotifierProvider.autoDispose<
      AudioDevicesController,
      List<AudioDevice>
    >(AudioDevicesController.new, retry: (_, _) => null);

/// The displays, for the presenter display picker. Read afresh each time a
/// window that shows them opens; empty where they cannot be listed.
final displaysProvider = FutureProvider.autoDispose<List<CaptureDisplay>>((
  ref,
) async {
  try {
    return (await ref.watch(coreProvider).captureContent()).displays;
  } on CoreException {
    return const [];
  }
});
