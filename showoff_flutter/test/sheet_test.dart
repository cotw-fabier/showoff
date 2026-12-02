import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:showoff_flutter/features/export/render_queue_view.dart';
import 'package:showoff_flutter/ui/brand_mark.dart';
import 'package:showoff_flutter/ui/controls.dart';
import 'package:showoff_flutter/ui/empty_state.dart';
import 'package:showoff_flutter/ui/sheet.dart';

import 'support.dart';

/// A window with a button that opens a sheet and keeps what it returned.
class _Opener extends StatelessWidget {
  const _Opener(this.results);

  final List<String?> results;

  @override
  Widget build(BuildContext context) => Center(
    child: TextButton(
      onPressed: () async => results.add(
        await showSheet<String>(
          context,
          builder: (context) => ShowOffSheet(
            title: 'Rename',
            onReturn: () => Navigator.of(context).pop('ok'),
            keys: {
              const SingleActivator(LogicalKeyboardKey.digit2): () =>
                  Navigator.of(context).pop('two'),
            },
            actions: [
              const SheetCancel(),
              ActionButton(
                label: 'Rename',
                shortcut: 'Return',
                primary: true,
                onPressed: () => Navigator.of(context).pop('ok'),
              ),
            ],
            child: const Text('Pick a name.'),
          ),
        ),
      ),
      child: const Text('Open'),
    ),
  );
}

void main() {
  Future<List<String?>> open(WidgetTester tester) async {
    final results = <String?>[];
    await pumpWindow(tester, FakeCore(), _Opener(results));
    await tester.tap(find.text('Open'));
    await tester.pumpAndSettle();
    expect(find.byKey(ShowOffSheet.sheetKey), findsOneWidget);
    expect(find.text('Rename'), findsNWidgets(2));
    return results;
  }

  group('sheet', () {
    testWidgets('Return takes the default action', (tester) async {
      final results = await open(tester);
      await press(tester, LogicalKeyboardKey.enter);
      expect(results, ['ok']);
      expect(find.byKey(ShowOffSheet.sheetKey), findsNothing);
    });

    testWidgets('Esc cancels', (tester) async {
      final results = await open(tester);
      await press(tester, LogicalKeyboardKey.escape);
      expect(results, [null]);
      expect(find.byKey(ShowOffSheet.sheetKey), findsNothing);
    });

    testWidgets('its own keys and its Cancel button work', (tester) async {
      final results = await open(tester);
      await press(tester, LogicalKeyboardKey.digit2);
      expect(results, ['two']);
      await tester.tap(find.text('Open'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      expect(results, ['two', null]);
    });

    testWidgets('it is attached to the top of the window, not a dialog', (
      tester,
    ) async {
      await open(tester);
      expect(find.byType(Dialog), findsNothing);
      expect(find.byType(AlertDialog), findsNothing);
      expect(tester.getTopLeft(find.byKey(ShowOffSheet.sheetKey)).dy, 0);
    });
  });

  group('empty state', () {
    setUpAll(() async {
      TestWidgetsFlutterBinding.ensureInitialized();
      await BrandMark.load();
    });

    testWidgets('an empty render queue shows the mark, a heading, a line '
        'and the action with its keycap', (tester) async {
      await pumpWindow(
        tester,
        FakeCore(),
        const RenderQueueView(),
        size: const Size(700, 480),
      );
      final empty = find.byType(EmptyState);
      expect(empty, findsOneWidget);
      expect(
        find.descendant(of: empty, matching: find.byType(MarkView)),
        findsOneWidget,
      );
      expect(BrandMark.cached?.shapes, isNotEmpty);
      expect(find.text('No exports yet'), findsOneWidget);
      expect(
        find.descendant(of: empty, matching: find.byType(Keycap)),
        findsOneWidget,
      );
      expect(
        find.descendant(of: empty, matching: find.text('⌘E')),
        findsOneWidget,
      );
    });
  });

  test('the mark reader handles every path command', () {
    final d = MarkDrawing.parse(
      '<svg viewBox="0 0 10 10"><path fill="#F5C542" '
      'd="M1 1h2v2H1zm4 0l1 1L5 2c1 0 1 1 2 1s1 1 1 2q1 0 1 1t1 1'
      'a1 1 0 0 1 -1 1Z"/><circle fill="#fff" cx="5" cy="5" r="1"/>'
      '<path fill="none" d="M0 0L1 1"/></svg>',
    );
    expect(d.viewBox, const Rect.fromLTWH(0, 0, 10, 10));
    expect(d.shapes, hasLength(2));
    expect(d.shapes.first.color, const Color(0xFFF5C542));
    expect(d.shapes.first.path.getBounds().left, 1);
    expect(d.shapes.last.color, const Color(0xFFFFFFFF));
  });
}
