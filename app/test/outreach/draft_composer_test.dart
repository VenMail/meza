import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/api/dto.dart';
import 'package:mezaam/outreach/draft_composer.dart';

Draft _draft({bool firstContact = false, String body = 'hey Kemi'}) {
  return Draft(
    id: 'd-1',
    userId: 'u-1',
    personId: 'p-1',
    consentGrant: 'g-1',
    status: DraftStatus.pendingReview,
    body: body,
    firstContact: firstContact,
    createdAtUnix: 1,
  );
}

Widget _host(Widget child) => MaterialApp(home: Scaffold(body: child));

void main() {
  testWidgets('renders body and fires approve with edited text',
      (tester) async {
    String? approved;
    await tester.pumpWidget(_host(DraftComposer(
      draft: _draft(body: 'hi'),
      handle: 'Kemi',
      onApprove: (t) => approved = t,
      onDiscard: () {},
    )));
    expect(find.text('for Kemi'), findsOneWidget);
    // Edit the body.
    await tester.enterText(find.byType(TextField), 'hey Kemi, been thinking');
    await tester.pump();
    await tester.tap(find.text('send'));
    await tester.pump();
    expect(approved, 'hey Kemi, been thinking');
  });

  testWidgets('first-contact badge shows when flagged', (tester) async {
    await tester.pumpWidget(_host(DraftComposer(
      draft: _draft(firstContact: true),
      handle: 'Kemi',
      onApprove: (_) {},
      onDiscard: () {},
    )));
    expect(find.textContaining('first message to Kemi'), findsOneWidget);
  });

  testWidgets('first-contact badge hidden when not flagged', (tester) async {
    await tester.pumpWidget(_host(DraftComposer(
      draft: _draft(firstContact: false),
      handle: 'Kemi',
      onApprove: (_) {},
      onDiscard: () {},
    )));
    expect(find.textContaining('first message to Kemi'), findsNothing);
  });

  testWidgets('send is disabled when body is empty', (tester) async {
    var approveCount = 0;
    await tester.pumpWidget(_host(DraftComposer(
      draft: _draft(body: 'hey'),
      handle: 'Kemi',
      onApprove: (_) => approveCount++,
      onDiscard: () {},
    )));
    await tester.enterText(find.byType(TextField), '   ');
    await tester.pump();
    final send = tester.widget<ElevatedButton>(find.byType(ElevatedButton));
    expect(send.onPressed, isNull);
    expect(approveCount, 0);
  });

  testWidgets('discard fires onDiscard via close icon', (tester) async {
    var discarded = 0;
    await tester.pumpWidget(_host(DraftComposer(
      draft: _draft(),
      handle: 'Kemi',
      onApprove: (_) {},
      onDiscard: () => discarded++,
    )));
    await tester.tap(find.byIcon(Icons.close));
    await tester.pump();
    expect(discarded, 1);
  });
}
