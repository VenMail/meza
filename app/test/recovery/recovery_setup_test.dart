import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/recovery/recovery_setup.dart';

Widget _host(Widget child) => MaterialApp(home: child);

void main() {
  testWidgets('save is disabled until at least two trustees are added',
      (tester) async {
    await tester.pumpWidget(_host(const RecoverySetupScreen()));
    // The save button lives at the bottom of a ListView. Under the
    // default test viewport (800×600) it may not be built yet — scroll
    // it into view first so the widget is in the tree.
    await tester.ensureVisible(find.text('save recovery'));
    await tester.pump();
    final firstButton = tester.widget<ElevatedButton>(
        find.widgetWithText(ElevatedButton, 'save recovery'));
    expect(firstButton.onPressed, isNull);

    // Add two trustees, then re-scroll (content grew).
    await tester.tap(find.textContaining('add trusted contact'));
    await tester.pump();
    await tester.tap(find.textContaining('add trusted contact'));
    await tester.pump();
    await tester.ensureVisible(find.text('save recovery'));
    await tester.pump();

    final afterTwo = tester.widget<ElevatedButton>(
        find.widgetWithText(ElevatedButton, 'save recovery'));
    expect(afterTwo.onPressed, isNotNull);
  });

  testWidgets('never labels trustees with roles or ranks', (tester) async {
    await tester.pumpWidget(_host(const RecoverySetupScreen()));
    // Copy never uses "best friend", "primary", "backup", etc.
    expect(find.textContaining('best friend'), findsNothing);
    expect(find.textContaining('primary'), findsNothing);
    expect(find.textContaining('backup'), findsNothing);
  });

  testWidgets('sensitive topics are off by default', (tester) async {
    await tester.pumpWidget(_host(const RecoverySetupScreen()));
    final toggle = tester.widget<SwitchListTile>(find.byType(SwitchListTile));
    expect(toggle.value, false);
  });

  testWidgets('save pops with the collected channels', (tester) async {
    RecoverySetupResult? captured;
    await tester.pumpWidget(_host(Builder(builder: (ctx) {
      return Scaffold(
        body: Center(
          child: ElevatedButton(
            onPressed: () async {
              captured = await Navigator.of(ctx)
                  .push<RecoverySetupResult?>(MaterialPageRoute(
                builder: (_) => const RecoverySetupScreen(),
              ));
            },
            child: const Text('open'),
          ),
        ),
      );
    })));
    await tester.tap(find.text('open'));
    await tester.pumpAndSettle();
    // Add two trustees, scroll, hit save.
    await tester.tap(find.textContaining('add trusted contact'));
    await tester.pump();
    await tester.tap(find.textContaining('add trusted contact'));
    await tester.pump();
    await tester.ensureVisible(find.text('save recovery'));
    await tester.pump();
    await tester.tap(find.text('save recovery'));
    await tester.pumpAndSettle();
    expect(captured, isNotNull);
    expect(captured!.trusteeChannels.length, 2);
    expect(captured!.allowSensitiveQuizTopics, false);
  });
}
