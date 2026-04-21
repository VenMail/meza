import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/outreach/first_contact_dialog.dart';

void main() {
  testWidgets('show returns true when user confirms', (tester) async {
    late Future<bool> future;
    await tester.pumpWidget(MaterialApp(
      home: Builder(builder: (ctx) {
        return Scaffold(
          body: Center(
            child: ElevatedButton(
              onPressed: () {
                future = FirstContactDialog.show(ctx, 'Kemi');
              },
              child: const Text('open'),
            ),
          ),
        );
      }),
    ));
    await tester.tap(find.text('open'));
    await tester.pumpAndSettle();
    expect(find.textContaining('first message to Kemi'), findsOneWidget);
    expect(find.text('go ahead'), findsOneWidget);
    expect(find.text('not yet'), findsOneWidget);

    await tester.tap(find.text('go ahead'));
    await tester.pumpAndSettle();
    expect(await future, true);
  });

  testWidgets('show returns false when user declines', (tester) async {
    late Future<bool> future;
    await tester.pumpWidget(MaterialApp(
      home: Builder(builder: (ctx) {
        return Scaffold(
          body: Center(
            child: ElevatedButton(
              onPressed: () {
                future = FirstContactDialog.show(ctx, 'Ade');
              },
              child: const Text('open'),
            ),
          ),
        );
      }),
    ));
    await tester.tap(find.text('open'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('not yet'));
    await tester.pumpAndSettle();
    expect(await future, false);
  });
}
