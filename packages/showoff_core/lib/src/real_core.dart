import 'dart:async';
import 'dart:convert';
import 'dart:ffi';
import 'dart:isolate';
import 'dart:typed_data';

import 'package:ffi/ffi.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import 'bindings.dart';

/// Op codes. Mirrors `showoff_types::Op`; codes are never reused.
abstract final class _Op {
  static const corePing = 1;
  static const coreInfo = 2;
  static const hotkeyRegister = 10;
  static const hotkeyUnregister = 11;
  static const settingsGet = 20;
  static const settingsSet = 21;
  static const permissionStatus = 30;
  static const permissionRequest = 31;
  static const captureContent = 40;
  // 41, capture.snapshot, is Swift's: its reply is an IOSurface token.
  static const captureTake = 42;
  static const captureText = 43;
  static const libraryList = 50;
  static const libraryGet = 51;
  static const libraryDelete = 52;
  static const libraryReveal = 53;
  static const libraryOpen = 54;
  static const libraryAckRecovered = 55;
  static const libraryImport = 56;
  static const exportRun = 60;
  static const editOpen = 70;
  static const editApply = 71;
  static const editEndGesture = 72;
  static const editUndo = 73;
  static const editRedo = 74;
  static const editAttachTexture = 75;
  static const editClose = 76;
  static const editHitTest = 77;
  static const editRevert = 78;
  // 79 is free.
  static const uiRequest = 80;
  static const recordPrepare = 90;
  static const recordStart = 91;
  static const recordPause = 92;
  static const recordResume = 93;
  static const recordStop = 94;
  static const recordDiscard = 95;
  static const recordRestart = 96;
  static const recordMarker = 97;
  static const recordStatus = 98;
  static const recordSetMic = 99;
  static const audioDevices = 100;
  static const recordMeter = 101;
  static const videoOpen = 110;
  static const videoApply = 111;
  static const videoEndGesture = 112;
  static const videoUndo = 113;
  static const videoRedo = 114;
  static const videoAttachTexture = 115;
  static const videoClose = 116;
  static const videoHitTest = 117;
  static const videoRevert = 118;
  static const videoPlay = 119;
  static const videoPause = 120;
  static const videoSeek = 121;
  static const videoStep = 122;
  static const videoWaveform = 123;
  static const videoFilmstrip = 124;
  static const videoAnglesAttach = 125;
  static const videoAnglesDetach = 126;
  static const exportPresets = 130;
  static const exportPresetSave = 131;
  static const exportPresetDelete = 132;
  static const exportEnqueue = 133;
  static const exportJobs = 134;
  static const exportCancel = 135;
  static const exportRetry = 136;
  static const exportRemove = 137;
  static const storyboardCreate = 140;
  static const videoAddMedia = 141;
  static const voiceStart = 145;
  static const voiceStop = 146;
  static const voiceCancel = 147;
  static const narrateStart = 150;
  static const narrateNext = 151;
  static const narratePrev = 152;
  static const narrateAnnot = 153;
  static const narrateClear = 154;
  static const narratePause = 155;
  static const narrateResume = 156;
  static const narrateStop = 157;
  static const narrateCancel = 158;
  static const narrateHitTest = 159;
  static const showCreate = 160;
  static const showGet = 161;
  static const showEdit = 162;
  static const showStart = 163;
  static const showSwitch = 164;
  static const showNext = 165;
  static const showPrev = 166;
  static const showAnnot = 167;
  static const showClear = 168;
  static const showPause = 169;
  static const showResume = 170;
  static const showMarker = 171;
  static const showStop = 172;
  static const showCancel = 173;
  static const showHitTest = 174;
  static const liveStart = 180;
  static const liveMode = 181;
  static const liveTool = 182;
  static const liveGesture = 183;
  static const liveAnnot = 184;
  static const liveClear = 185;
  static const liveUndo = 186;
  static const liveRedo = 187;
  static const liveHitTest = 188;
  static const livePointer = 189;
  static const liveStop = 190;
  static const liveScene = 191;
  static const liveLens = 192;
}

/// The core that lives in Rust.
///
/// One instance per isolate is enough; the Rust core itself is one per
/// process, shared with the Swift side.
final class RealCore implements CoreApi {
  RealCore._(this._port, this._sink) {
    _port.handler = _onMessage;
  }

  /// Attaches to the core, starting it if this is the first front-end.
  ///
  /// In the app Swift has already created the core, and this only attaches.
  /// Where Dart is first (tests, tools), [dataDir] is the data root the core
  /// is created with; `SHOWOFF_DATA_DIR` in the environment overrides it. The
  /// core is one per process and the first caller's root wins: a later call
  /// naming a different [dataDir] throws.
  ///
  /// [testAudio] (tests only, first caller only) plays the editor's preview
  /// without sound and records a generated tone instead of the microphone.
  ///
  /// Throws a [CoreException] if the native library speaks a different ABI.
  static Future<RealCore> open({
    String? dataDir,
    bool testAudio = false,
  }) async {
    final abi = soAbiVersion();
    if (abi != showoffAbiVersion) {
      throw CoreException(
        CoreErrorCode.internal,
        'native core speaks ABI $abi, this package speaks $showoffAbiVersion',
      );
    }
    final config = utf8.encode(
      jsonEncode({
        'data_dir': ?dataDir,
        if (testAudio) 'silent': true,
        if (testAudio) 'tone_mic': true,
      }),
    );
    final configBuffer = calloc<Uint8>(config.length);
    try {
      configBuffer.asTypedList(config.length).setAll(0, config);
      _check(soCoreInit(configBuffer, config.length), 'so_core_init');
    } finally {
      calloc.free(configBuffer);
    }
    _check(soInitDart(NativeApi.postCObject.cast()), 'so_init_dart');
    final port = RawReceivePort(null, 'showoff-core');
    final out = calloc<Uint32>();
    try {
      _check(
        soAttachDartPort(port.sendPort.nativePort, out),
        'so_attach_dart_port',
      );
      return RealCore._(port, out.value);
    } catch (_) {
      port.close();
      rethrow;
    } finally {
      calloc.free(out);
    }
  }

  final RawReceivePort _port;
  final int _sink;
  final _pending = <int, Completer<Object?>>{};
  final _events = StreamController<CoreEvent>.broadcast();
  var _nextId = 1;
  var _closed = false;

  static void _check(int status, String what) {
    if (status == 0) return;
    final message = soLastError();
    try {
      throw CoreException(
        CoreErrorCode.internal,
        '$what failed ($status): '
        '${message == nullptr ? 'no detail' : message.toDartString()}',
      );
    } finally {
      if (message != nullptr) soFreeString(message);
    }
  }

  // An exception thrown from a port handler is unhandled and takes the
  // isolate down, so everything is caught here.
  void _onMessage(Object? message) {
    try {
      if (message is! Uint8List) return;
      final envelope = jsonDecode(utf8.decode(message)) as Map<String, Object?>;
      switch (envelope['k']) {
        case 'res':
          final completer = _pending.remove(envelope['id']);
          if (completer == null) return;
          final err = envelope['err'] as Map<String, Object?>?;
          if (err == null) {
            completer.complete(envelope['ok']);
          } else {
            completer.completeError(
              CoreException(
                CoreErrorCode.fromWire(err['code']! as String),
                err['message']! as String,
              ),
            );
          }
        case 'evt':
          final event = CoreEvent.fromWire(
            envelope['t']! as String,
            (envelope['v'] as Map<String, Object?>?) ?? const {},
          );
          if (event != null && !_events.isClosed) _events.add(event);
      }
    } on Object catch (error, stack) {
      if (!_events.isClosed) _events.addError(error, stack);
    }
  }

  Future<Object?> _call(int op, [Object? payload]) {
    if (_closed) {
      throw const CoreException(CoreErrorCode.internal, 'core is closed');
    }
    final id = _nextId++;
    final completer = Completer<Object?>();
    _pending[id] = completer;
    final bytes = payload == null
        ? Uint8List(0)
        : utf8.encode(jsonEncode(payload));
    final buffer = calloc<Uint8>(bytes.isEmpty ? 1 : bytes.length);
    try {
      buffer.asTypedList(bytes.length).setAll(0, bytes);
      _check(soCall(_sink, id, op, buffer, bytes.length), 'so_call');
    } catch (_) {
      _pending.remove(id);
      rethrow;
    } finally {
      // Rust copied the payload before returning.
      calloc.free(buffer);
    }
    return completer.future;
  }

  Future<Map<String, Object?>> _callMap(int op, [Object? payload]) async =>
      ((await _call(op, payload))! as Map).cast<String, Object?>();

  @override
  Future<PingReply> ping() async =>
      PingReply.fromJson(await _callMap(_Op.corePing));

  @override
  Future<CoreInfo> info() async =>
      CoreInfo.fromJson(await _callMap(_Op.coreInfo));

  @override
  Future<void> registerHotkey(HotkeyBinding binding) =>
      _call(_Op.hotkeyRegister, binding.toJson());

  @override
  Future<void> unregisterHotkey(String id) =>
      _call(_Op.hotkeyUnregister, {'id': id});

  @override
  Future<Settings> getSettings() async =>
      Settings.fromJson(await _callMap(_Op.settingsGet));

  @override
  Future<Settings> setSettings(SettingsPatch patch) async =>
      Settings.fromJson(await _callMap(_Op.settingsSet, patch.toJson()));

  @override
  Future<PermissionStatus> permissionStatus() async =>
      PermissionStatus.fromJson(await _callMap(_Op.permissionStatus));

  @override
  Future<PermissionStatus> requestPermission(PermissionKind kind) async =>
      PermissionStatus.fromJson(
        await _callMap(_Op.permissionRequest, {'kind': kind.wire}),
      );

  @override
  Future<CaptureContent> captureContent() async =>
      CaptureContent.fromJson(await _callMap(_Op.captureContent));

  @override
  Future<CaptureItem> take(
    CaptureTarget target, {
    bool? copy,
    bool? save,
    bool? cursor,
    bool? edit,
    bool? copyText,
  }) async => CaptureItem.fromJson(
    await _callMap(_Op.captureTake, {
      'target': target.toJson(),
      'copy': ?copy,
      'save': ?save,
      'cursor': ?cursor,
      'edit': ?edit,
      'copy_text': ?copyText,
    }),
  );

  @override
  Future<CaptureTextResult> captureText({
    CaptureTarget? target,
    String? id,
    bool copy = true,
  }) async => CaptureTextResult.fromJson(
    await _callMap(_Op.captureText, {
      'target': ?target?.toJson(),
      'id': ?id,
      'copy': copy,
    }),
  );

  @override
  Future<LibraryPage> libraryList(LibraryQuery query) async =>
      LibraryPage.fromJson(await _callMap(_Op.libraryList, query.toJson()));

  @override
  Future<CaptureItem> libraryGet(String id) async =>
      CaptureItem.fromJson(await _callMap(_Op.libraryGet, {'id': id}));

  @override
  Future<void> libraryDelete(String id) => _call(_Op.libraryDelete, {'id': id});

  @override
  Future<void> libraryReveal(String id) => _call(_Op.libraryReveal, {'id': id});

  @override
  Future<void> libraryOpen(String id) => _call(_Op.libraryOpen, {'id': id});

  @override
  Future<CaptureItem> libraryAckRecovered(String id) async =>
      CaptureItem.fromJson(await _callMap(_Op.libraryAckRecovered, {'id': id}));

  @override
  Future<ExportResult> export(ExportRequest request) async {
    // `{}` and an absent `ok` both mean "no path".
    final reply = await _call(_Op.exportRun, request.toJson());
    return ExportResult.fromJson(
      reply is Map ? reply.cast<String, Object?>() : const {},
    );
  }

  Future<EditState> _edit(int op, Map<String, Object?> payload) async =>
      EditState.fromJson(await _callMap(op, payload));

  @override
  Future<EditState> editOpen(String id) => _edit(_Op.editOpen, {'id': id});

  @override
  Future<EditState> editApply(
    int session,
    EditCommand command, {
    int? gesture,
  }) => _edit(_Op.editApply, {
    'session': session,
    'command': command.toJson(),
    'gesture': ?gesture,
  });

  @override
  Future<EditState> editEndGesture(int session) =>
      _edit(_Op.editEndGesture, {'session': session});

  @override
  Future<EditState> editUndo(int session) =>
      _edit(_Op.editUndo, {'session': session});

  @override
  Future<EditState> editRedo(int session) =>
      _edit(_Op.editRedo, {'session': session});

  @override
  Future<void> editAttachTexture(int session, int texture) =>
      _call(_Op.editAttachTexture, {'session': session, 'texture': texture});

  @override
  Future<CaptureItem> editClose(int session) async =>
      CaptureItem.fromJson(await _callMap(_Op.editClose, {'session': session}));

  @override
  Future<List<int>> editHitTest(
    int session,
    PixelPoint point, {
    double tolerance = 4,
  }) async {
    final reply = await _callMap(_Op.editHitTest, {
      'session': session,
      'point': point.toJson(),
      'tolerance': tolerance,
    });
    return [for (final id in reply['ids']! as List) id as int];
  }

  @override
  Future<EditState> editRevert(int session) =>
      _edit(_Op.editRevert, {'session': session});

  Future<RecordingState> _record(int op, [Object? payload]) async =>
      RecordingState.fromJson(await _callMap(op, payload));

  @override
  Future<void> recordPrepare({CaptureTarget? target}) =>
      _call(_Op.recordPrepare, {'target': ?target?.toJson()});

  @override
  Future<RecordingState> recordStart(
    CaptureTarget target, {
    bool? mic,
    bool? systemAudio,
    int? countdownS,
    bool? cursor,
    bool? edit,
  }) => _record(_Op.recordStart, {
    'target': target.toJson(),
    'mic': ?mic,
    'system_audio': ?systemAudio,
    'countdown_s': ?countdownS,
    'cursor': ?cursor,
    'edit': ?edit,
  });

  @override
  Future<RecordingState> recordPause() => _record(_Op.recordPause);

  @override
  Future<RecordingState> recordResume() => _record(_Op.recordResume);

  @override
  Future<CaptureItem> recordStop() async =>
      CaptureItem.fromJson(await _callMap(_Op.recordStop));

  @override
  Future<void> recordDiscard() => _call(_Op.recordDiscard);

  @override
  Future<RecordingState> recordRestart() => _record(_Op.recordRestart);

  @override
  Future<int> recordMarker({String? label}) async =>
      (await _callMap(_Op.recordMarker, {'label': ?label}))['at_ms']! as int;

  @override
  Future<RecordingState?> recordStatus() async {
    final state = (await _callMap(_Op.recordStatus))['state'];
    return state == null
        ? null
        : RecordingState.fromJson((state as Map).cast<String, Object?>());
  }

  @override
  Future<RecordingState> recordSetMic({
    bool? enabled,
    Change<String?>? device,
  }) => _record(_Op.recordSetMic, {
    'enabled': ?enabled,
    if (device != null) 'device': device.value,
  });

  @override
  Future<void> recordMeter({required bool on}) async {
    await _callMap(_Op.recordMeter, {'on': on});
  }

  @override
  Future<List<AudioDevice>> audioDevices() async {
    final reply = await _callMap(_Op.audioDevices);
    return [
      for (final d in reply['inputs']! as List)
        AudioDevice.fromJson((d as Map).cast<String, Object?>()),
    ];
  }

  Future<VideoState> _video(int op, Map<String, Object?> payload) async =>
      VideoState.fromJson(await _callMap(op, payload));

  @override
  Future<VideoState> videoOpen(String id) => _video(_Op.videoOpen, {'id': id});

  @override
  Future<VideoState> videoApply(
    int session,
    VideoCommand command, {
    int? gesture,
  }) => _video(_Op.videoApply, {
    'session': session,
    'command': command.toJson(),
    'gesture': ?gesture,
  });

  @override
  Future<VideoState> videoEndGesture(int session) =>
      _video(_Op.videoEndGesture, {'session': session});

  @override
  Future<VideoState> videoUndo(int session) =>
      _video(_Op.videoUndo, {'session': session});

  @override
  Future<VideoState> videoRedo(int session) =>
      _video(_Op.videoRedo, {'session': session});

  @override
  Future<void> videoAttachTexture(int session, int texture) =>
      _call(_Op.videoAttachTexture, {'session': session, 'texture': texture});

  @override
  Future<CaptureItem> videoClose(int session) async => CaptureItem.fromJson(
    await _callMap(_Op.videoClose, {'session': session}),
  );

  @override
  Future<List<int>> videoHitTest(
    int session,
    PixelPoint point, {
    double tolerance = 4,
  }) async {
    final reply = await _callMap(_Op.videoHitTest, {
      'session': session,
      'point': point.toJson(),
      'tolerance': tolerance,
    });
    return [for (final id in reply['ids']! as List) id as int];
  }

  @override
  Future<VideoState> videoRevert(int session) =>
      _video(_Op.videoRevert, {'session': session});

  @override
  Future<VideoState> videoPlay(int session, {double? rate}) =>
      _video(_Op.videoPlay, {'session': session, 'rate': ?rate});

  @override
  Future<VideoState> videoPause(int session) =>
      _video(_Op.videoPause, {'session': session});

  @override
  Future<VideoState> videoSeek(int session, int atUs, {bool scrub = false}) =>
      _video(_Op.videoSeek, {
        'session': session,
        'at_us': atUs,
        if (scrub) 'scrub': true,
      });

  @override
  Future<VideoState> videoStep(int session, int frames) =>
      _video(_Op.videoStep, {'session': session, 'frames': frames});

  @override
  Future<List<double>> videoWaveform(
    int session,
    int track,
    int buckets,
  ) async {
    final reply = await _callMap(_Op.videoWaveform, {
      'session': session,
      'track': track,
      'buckets': buckets,
    });
    return [for (final p in reply['peaks']! as List) (p as num).toDouble()];
  }

  @override
  Future<List<FilmstripFrame>> videoFilmstrip(
    int session,
    int count,
    int heightPx,
  ) async {
    final reply = await _callMap(_Op.videoFilmstrip, {
      'session': session,
      'count': count,
      'height_px': heightPx,
    });
    return [
      for (final f in reply['frames']! as List)
        FilmstripFrame.fromJson((f as Map).cast<String, Object?>()),
    ];
  }

  @override
  Future<List<ExportPreset>> exportPresets() async {
    final reply = await _callMap(_Op.exportPresets);
    return [
      for (final p in reply['presets']! as List)
        ExportPreset.fromJson((p as Map).cast<String, Object?>()),
    ];
  }

  @override
  Future<ExportPreset> exportPresetSave(ExportPreset preset) async =>
      ExportPreset.fromJson(
        await _callMap(_Op.exportPresetSave, preset.toJson()),
      );

  @override
  Future<void> exportPresetDelete(String id) =>
      _call(_Op.exportPresetDelete, {'id': id});

  @override
  Future<ExportJob> exportEnqueue(ExportEnqueue request) async =>
      ExportJob.fromJson(await _callMap(_Op.exportEnqueue, request.toJson()));

  @override
  Future<List<ExportJob>> exportJobs() async {
    final reply = await _callMap(_Op.exportJobs);
    return [
      for (final j in reply['jobs']! as List)
        ExportJob.fromJson((j as Map).cast<String, Object?>()),
    ];
  }

  @override
  Future<ExportJob> exportCancel(int job) async =>
      ExportJob.fromJson(await _callMap(_Op.exportCancel, {'job': job}));

  @override
  Future<ExportJob> exportRetry(int job) async =>
      ExportJob.fromJson(await _callMap(_Op.exportRetry, {'job': job}));

  @override
  Future<void> exportRemove(int job) => _call(_Op.exportRemove, {'job': job});

  @override
  Future<ImportResult> libraryImport(List<String> paths, {int? openIn}) async =>
      ImportResult.fromJson(
        await _callMap(_Op.libraryImport, {'paths': paths, 'open_in': ?openIn}),
      );

  @override
  Future<CaptureItem> storyboardCreate(
    List<String> ids, {
    String? title,
  }) async => CaptureItem.fromJson(
    await _callMap(_Op.storyboardCreate, {'ids': ids, 'title': ?title}),
  );

  @override
  Future<VideoState> videoAddMedia(
    int session,
    List<String> ids, {
    int? atIndex,
  }) => _video(_Op.videoAddMedia, {
    'session': session,
    'ids': ids,
    'at_index': ?atIndex,
  });

  @override
  Future<VoiceState> voiceStart(
    int session, {
    int? atUs,
    int? outUs,
    int? prerollMs,
  }) async => VoiceState.fromJson(
    await _callMap(_Op.voiceStart, {
      'session': session,
      'at_us': ?atUs,
      'out_us': ?outUs,
      'preroll_ms': ?prerollMs,
    }),
  );

  @override
  Future<VideoState> voiceStop(int session) =>
      _video(_Op.voiceStop, {'session': session});

  @override
  Future<VideoState> voiceCancel(int session) =>
      _video(_Op.voiceCancel, {'session': session});

  Future<NarrateState> _narrate(int op, Map<String, Object?> payload) async =>
      NarrateState.fromJson(await _callMap(op, payload));

  @override
  Future<NarrateState> narrateStart(
    int session,
    int texture, {
    int? countdownS,
  }) => _narrate(_Op.narrateStart, {
    'session': session,
    'texture': texture,
    'countdown_s': ?countdownS,
  });

  @override
  Future<NarrateState> narrateNext(int session) =>
      _narrate(_Op.narrateNext, {'session': session});

  @override
  Future<NarrateState> narratePrev(int session) =>
      _narrate(_Op.narratePrev, {'session': session});

  @override
  Future<NarrateAnnotReply> narrateAnnot(
    int session,
    EditCommand command, {
    int? gesture,
  }) async => NarrateAnnotReply.fromJson(
    await _callMap(_Op.narrateAnnot, {
      'session': session,
      'command': command.toJson(),
      'gesture': ?gesture,
    }),
  );

  @override
  Future<NarrateState> narrateClear(int session) =>
      _narrate(_Op.narrateClear, {'session': session});

  @override
  Future<NarrateState> narratePause(int session) =>
      _narrate(_Op.narratePause, {'session': session});

  @override
  Future<NarrateState> narrateResume(int session) =>
      _narrate(_Op.narrateResume, {'session': session});

  @override
  Future<VideoState> narrateStop(int session) =>
      _video(_Op.narrateStop, {'session': session});

  @override
  Future<VideoState> narrateCancel(int session) =>
      _video(_Op.narrateCancel, {'session': session});

  @override
  Future<List<int>> narrateHitTest(
    int session,
    PixelPoint point, {
    double tolerance = 4,
  }) async {
    final reply = await _callMap(_Op.narrateHitTest, {
      'session': session,
      'point': point.toJson(),
      'tolerance': tolerance,
    });
    return [for (final id in reply['ids']! as List) id as int];
  }

  @override
  Future<AnglesInfo> videoAnglesAttach(
    int session,
    int texture, {
    int? width,
  }) async => AnglesInfo.fromJson(
    await _callMap(_Op.videoAnglesAttach, {
      'session': session,
      'texture': texture,
      'width': ?width,
    }),
  );

  @override
  Future<void> videoAnglesDetach(int session) =>
      _call(_Op.videoAnglesDetach, {'session': session});

  @override
  Future<CaptureItem> showCreate(List<String> ids, {String? title}) async =>
      CaptureItem.fromJson(
        await _callMap(_Op.showCreate, {'ids': ids, 'title': ?title}),
      );

  @override
  Future<ShowInfo> showGet(String id) async =>
      ShowInfo.fromJson(await _callMap(_Op.showGet, {'id': id}));

  @override
  Future<ShowInfo> showEdit(String id, PlanCommand command) async =>
      ShowInfo.fromJson(
        await _callMap(_Op.showEdit, {'id': id, 'command': command.toJson()}),
      );

  Future<ShowState> _show(int op, Map<String, Object?> payload) async =>
      ShowState.fromJson(await _callMap(op, payload));

  @override
  Future<ShowState> showStart(
    String id,
    int texture, {
    int? countdownS,
    String? scene,
  }) => _show(_Op.showStart, {
    'id': id,
    'texture': texture,
    'countdown_s': ?countdownS,
    'scene': ?scene,
  });

  @override
  Future<ShowState> showSwitch(int show, String scene, {int? hostNs}) =>
      _show(_Op.showSwitch, {'show': show, 'scene': scene, 'host_ns': ?hostNs});

  @override
  Future<ShowState> showNext(int show, {int? hostNs}) =>
      _show(_Op.showNext, {'show': show, 'host_ns': ?hostNs});

  @override
  Future<ShowState> showPrev(int show, {int? hostNs}) =>
      _show(_Op.showPrev, {'show': show, 'host_ns': ?hostNs});

  @override
  Future<ShowAnnotReply> showAnnot(
    int show,
    EditCommand command, {
    int? gesture,
  }) async => ShowAnnotReply.fromJson(
    await _callMap(_Op.showAnnot, {
      'show': show,
      'command': command.toJson(),
      'gesture': ?gesture,
    }),
  );

  @override
  Future<ShowState> showClear(int show) => _show(_Op.showClear, {'show': show});

  @override
  Future<ShowState> showPause(int show) => _show(_Op.showPause, {'show': show});

  @override
  Future<ShowState> showResume(int show) =>
      _show(_Op.showResume, {'show': show});

  @override
  Future<ShowState> showMarker(int show, {String? label}) =>
      _show(_Op.showMarker, {'show': show, 'label': ?label});

  @override
  Future<ShowResult> showStop(int show) async =>
      ShowResult.fromJson(await _callMap(_Op.showStop, {'show': show}));

  @override
  Future<void> showCancel(int show) => _call(_Op.showCancel, {'show': show});

  @override
  Future<List<int>> showHitTest(
    int show,
    PixelPoint point, {
    double tolerance = 4,
  }) async {
    final reply = await _callMap(_Op.showHitTest, {
      'show': show,
      'point': point.toJson(),
      'tolerance': tolerance,
    });
    return [for (final id in reply['ids']! as List) id as int];
  }

  Future<LiveState> _live(
    int op, [
    Map<String, Object?> payload = const {},
  ]) async => LiveState.fromJson(await _callMap(op, payload));

  @override
  Future<LiveState> liveStart({LiveMode? mode, LivePointer? pointer}) =>
      _live(_Op.liveStart, {'mode': ?mode?.name, 'pointer': ?pointer?.name});

  @override
  Future<LiveState> liveMode(LiveMode mode) =>
      _live(_Op.liveMode, {'mode': mode.name});

  @override
  Future<LiveState> liveTool({
    String? tool,
    AnnotColor? color,
    double? width,
    bool? fade,
    LivePointer? pointer,
  }) => _live(_Op.liveTool, {
    'tool': ?tool,
    'color': ?color?.hex,
    'width': ?width,
    'fade': ?fade,
    'pointer': ?pointer?.name,
  });

  @override
  Future<LiveGestureReply> liveGesture(LiveGesture gesture) async =>
      LiveGestureReply.fromJson(
        await _callMap(_Op.liveGesture, gesture.toJson()),
      );

  @override
  Future<LiveAnnotReply> liveAnnot(EditCommand command, {int? gesture}) async =>
      LiveAnnotReply.fromJson(
        await _callMap(_Op.liveAnnot, {
          'command': command.toJson(),
          'gesture': ?gesture,
        }),
      );

  @override
  Future<LiveState> liveClear() => _live(_Op.liveClear);

  @override
  Future<LiveState> liveUndo() => _live(_Op.liveUndo);

  @override
  Future<LiveState> liveRedo() => _live(_Op.liveRedo);

  @override
  Future<List<int>> liveHitTest(
    PixelPoint point, {
    double tolerance = 4,
  }) async {
    final reply = await _callMap(_Op.liveHitTest, {
      'point': point.toJson(),
      'tolerance': tolerance,
    });
    return [for (final id in reply['ids']! as List) (id as num).toInt()];
  }

  @override
  Future<void> livePointer(PixelPoint point, int hostNs) =>
      _call(_Op.livePointer, {'point': point.toJson(), 'host_ns': hostNs});

  @override
  Future<void> liveStop() => _call(_Op.liveStop, const {});

  @override
  Future<LiveScene> liveScene() async =>
      LiveScene.fromJson(await _callMap(_Op.liveScene, const {}));

  @override
  Future<LiveLens> liveLens({
    required bool on,
    int? display,
    int? token,
  }) async => LiveLens.fromJson(
    await _callMap(_Op.liveLens, {
      'on': on,
      'display': ?display,
      'token': ?token,
    }),
  );

  @override
  Future<void> uiRequest(String action, {Map<String, Object?>? args}) =>
      _call(_Op.uiRequest, {'action': action, 'args': ?args});

  @override
  Stream<CoreEvent> get events => _events.stream;

  @override
  Future<void> close() async {
    if (_closed) return;
    _closed = true;
    soDetach(_sink);
    _port.close();
    for (final completer in _pending.values) {
      completer.completeError(
        const CoreException(CoreErrorCode.internal, 'core closed mid-call'),
      );
    }
    _pending.clear();
    await _events.close();
  }
}
