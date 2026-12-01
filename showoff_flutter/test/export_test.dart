import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:showoff_flutter/app/platform_bridge.dart';
import 'package:showoff_flutter/features/export/export_controller.dart';
import 'package:showoff_flutter/features/export/export_panel.dart';
import 'package:showoff_flutter/features/export/render_queue_view.dart';

import 'support.dart';

/// A window with one button that opens the export panel for [id], and keeps
/// what it returned.
class _Opener extends StatelessWidget {
  const _Opener(this.id, this.results);

  final String id;
  final List<ExportJob?> results;

  @override
  Widget build(BuildContext context) => Center(
    child: Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        TextButton(
          onPressed: () async =>
              results.add(await showExportPanel(context, itemId: id)),
          child: const Text('Open panel'),
        ),
        TextButton(
          onPressed: () async =>
              results.add(await exportWithLastSettings(context, itemId: id)),
          child: const Text('Again'),
        ),
      ],
    ),
  );
}

void main() {
  const size = Size(900, 700);

  Future<(FakeCore, CaptureItem, List<ExportJob?>, ProviderContainer)> open(
    WidgetTester tester, {
    FakeBridge? bridge,
  }) async {
    final core = FakeCore();
    final item = core.addItem(title: 'Demo', kind: CaptureKind.video);
    final results = <ExportJob?>[];
    final container = await pumpWindow(
      tester,
      core,
      _Opener(item.id, results),
      size: size,
      bridge: bridge,
    );
    await tester.tap(find.text('Open panel'));
    await tester.pumpAndSettle();
    return (core, item, results, container);
  }

  group('export panel', () {
    testWidgets('opens on the default preset; Return queues it to a file', (
      tester,
    ) async {
      final (core, item, results, container) = await open(tester);
      expect(find.text('Export “Demo”'), findsOneWidget);
      expect(find.text('MP4 – source (default)'), findsOneWidget);
      expect(find.text('The default preset'), findsOneWidget);
      expect(find.text('HEVC'), findsOneWidget);
      await press(tester, LogicalKeyboardKey.enter);
      final job = results.single!;
      expect(job.itemId, item.id);
      expect(job.presetId, 'mp4-source');
      expect(job.destination, JobDestination.file);
      expect(core.jobs.single.id, job.id);
      expect(find.byType(ExportPanel), findsNothing);
      expect(container.read(lastExportProvider)!.presetId, 'mp4-source');
    });

    testWidgets('Esc cancels and queues nothing', (tester) async {
      final (core, _, results, _) = await open(tester);
      await press(tester, LogicalKeyboardKey.escape);
      expect(results, [null]);
      expect(core.jobs, isEmpty);
    });

    testWidgets('a changed setting is custom; it can be saved as a preset '
        'and made the default', (tester) async {
      final (core, _, results, _) = await open(tester);
      await tester.tap(find.text('GIF'));
      await tester.pumpAndSettle();
      expect(find.text('Custom'), findsOneWidget);
      expect(find.text('Codec'), findsNothing);
      await tester.tap(find.text('Save as Preset…'));
      await tester.pumpAndSettle();
      await tester.enterText(find.byKey(ExportPanel.presetNameKey), 'Tiny GIF');
      await tester.testTextInput.receiveAction(TextInputAction.done);
      await tester.pumpAndSettle();
      final presets = await core.exportPresets();
      final saved = presets.last;
      expect(saved.name, 'Tiny GIF');
      expect(saved.format, ExportFormat.gif);
      expect(saved.audio, isFalse);
      expect(find.text('Tiny GIF'), findsOneWidget);
      await tester.tap(find.text('Use as Default'));
      await tester.pumpAndSettle();
      expect(core.settings.exportPreset, saved.id);
      await tester.tap(find.byKey(ExportPanel.exportKey));
      await tester.pumpAndSettle();
      expect(results.single!.presetId, saved.id);
    });

    testWidgets('custom settings are sent in full, not saved', (tester) async {
      final (core, _, _, container) = await open(tester);
      await tester.tap(find.text('H.264'));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(ExportPanel.exportKey));
      await tester.pumpAndSettle();
      final job = core.jobs.single;
      expect(job.presetId, isEmpty, reason: 'no saved preset');
      expect(
        container.read(lastExportProvider)!.preset!.codec,
        ExportCodec.h264,
      );
      expect((await core.exportPresets()).where((p) => !p.builtin), isEmpty);
    });

    testWidgets('destination and file: Choose… sets the path; clipboard '
        'needs none', (tester) async {
      final bridge = FakeBridge(savePath: '/tmp/somewhere/demo.mp4');
      final (core, _, results, container) = await open(tester, bridge: bridge);
      await tester.tap(find.text('Choose…'));
      await tester.pumpAndSettle();
      // Keys typed just after a panel are the panel's.
      await tester.pump(PlatformBridge.panelKeyGrace);
      expect(bridge.suggestedNames.single, 'Demo.mp4');
      expect(find.text('/tmp/somewhere/demo.mp4'), findsOneWidget);
      await tester.tap(find.text('Both'));
      await tester.pumpAndSettle();
      await press(tester, LogicalKeyboardKey.enter);
      expect(results.single!.path, '/tmp/somewhere/demo.mp4');
      expect(results.single!.destination, JobDestination.both);

      // ⇧⌘E: the same settings again.
      await tester.tap(find.text('Again'));
      await tester.pumpAndSettle();
      expect(results.last!.destination, JobDestination.both);
      expect(results.last!.presetId, 'mp4-source');
      expect(core.jobs, hasLength(2));
      expect(
        container.read(lastExportProvider)!.destination,
        JobDestination.both,
      );
    });

    testWidgets('a user preset can be deleted', (tester) async {
      final core = FakeCore();
      final item = core.addItem(title: 'Demo', kind: CaptureKind.video);
      final mine = await core.exportPresetSave(
        const ExportPreset(name: 'Mine', format: ExportFormat.webp),
      );
      await core.setSettings(SettingsPatch(exportPreset: mine.id));
      await pumpWindow(tester, core, _Opener(item.id, []), size: size);
      await tester.tap(find.text('Open panel'));
      await tester.pumpAndSettle();
      expect(find.text('Mine (default)'), findsOneWidget);
      await tester.tap(find.text('Delete'));
      await tester.pumpAndSettle();
      expect((await core.exportPresets()).any((p) => p.id == mine.id), isFalse);
      expect(find.text('MP4 – source (default)'), findsOneWidget);
    });
  });

  group('render queue', () {
    Future<(FakeCore, CaptureItem, FakeBridge)> queue(
      WidgetTester tester,
    ) async {
      final core = FakeCore();
      final item = core.addItem(title: 'Demo', kind: CaptureKind.video);
      final bridge = FakeBridge();
      await pumpWindow(
        tester,
        core,
        const RenderQueueView(),
        size: size,
        bridge: bridge,
      );
      return (core, item, bridge);
    }

    testWidgets('shows progress as it arrives; a done job can be revealed '
        'and removed', (tester) async {
      final (core, item, bridge) = await queue(tester);
      expect(find.textContaining('No exports yet'), findsOneWidget);
      final job = await core.exportEnqueue(ExportEnqueue(id: item.id));
      await tester.pumpAndSettle();
      expect(find.textContaining('Demo · MP4 – source'), findsOneWidget);
      expect(find.textContaining('Exporting 0 %'), findsOneWidget);
      core.advanceExports(const Duration(seconds: 1));
      await tester.pumpAndSettle();
      expect(find.textContaining('Exporting 50 % · about 1 s left'), findsOne);
      expect(find.byType(LinearProgressIndicator), findsOneWidget);
      core.advanceExports(const Duration(seconds: 1));
      await tester.pumpAndSettle();
      expect(find.textContaining('Saved · '), findsOneWidget);
      await pressCommand(tester, LogicalKeyboardKey.keyR);
      expect(bridge.revealedPaths, [job.path]);
      await press(tester, LogicalKeyboardKey.backspace);
      expect(core.jobs, isEmpty);
      expect(find.textContaining('No exports yet'), findsOneWidget);
    });

    testWidgets('⌘. cancels; ⇧⌘R retries; a failure says why', (tester) async {
      final (core, item, _) = await queue(tester);
      core.failNextExport = 'the disk is full';
      await core.exportEnqueue(ExportEnqueue(id: item.id));
      await tester.pumpAndSettle();
      expect(find.textContaining('Failed: the disk is full'), findsOneWidget);
      await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
      await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
      await tester.sendKeyEvent(LogicalKeyboardKey.keyR);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
      await tester.pumpAndSettle();
      expect(core.jobs, hasLength(2));
      expect(core.jobs.last.state, ExportJobState.running);
      await pressCommand(tester, LogicalKeyboardKey.period);
      expect(core.jobs.last.state, ExportJobState.cancelled);
      expect(find.textContaining('Cancelled'), findsWidgets);
      await tester.tap(find.text('Clear Finished'));
      await tester.pumpAndSettle();
      expect(core.jobs, isEmpty);
    });

    test('job descriptions', () {
      final job = ExportJob(
        id: 1,
        itemId: 'a',
        presetId: 'p',
        label: 'l',
        state: ExportJobState.running,
        progress: 0.426,
        etaS: 75,
        created: DateTime(2026),
      );
      expect(describeJob(job), 'Exporting 42 % · about 1 min left');
      expect(describeJob(job.copyWith(state: ExportJobState.done)), 'Saved');
      expect(formatEta(2.1), '3 s');
    });
  });
}
