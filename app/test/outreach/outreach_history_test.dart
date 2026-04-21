import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/api/dto.dart';
import 'package:mezaam/outreach/outreach_history.dart';

Draft _d(String id, DraftStatus s, {int at = 1, String? error}) {
  return Draft(
    id: id,
    userId: 'u-1',
    personId: 'p-$id',
    consentGrant: 'g-1',
    status: s,
    body: 'hey $id',
    firstContact: false,
    createdAtUnix: at,
    error: error,
  );
}

Widget _host(Widget child) => MaterialApp(home: Scaffold(body: child));

void main() {
  testWidgets('empty state renders gentle copy (no metrics)', (tester) async {
    await tester.pumpWidget(_host(OutreachHistory(
      drafts: const [],
      handleFor: (_) => 'Kemi',
    )));
    expect(find.textContaining('nothing sent yet'), findsOneWidget);
    expect(find.textContaining('days'), findsNothing);
    expect(find.textContaining('streak'), findsNothing);
  });

  testWidgets('sorts newest first', (tester) async {
    await tester.pumpWidget(_host(OutreachHistory(
      drafts: [
        _d('a', DraftStatus.sent, at: 100),
        _d('b', DraftStatus.sent, at: 200),
        _d('c', DraftStatus.sent, at: 150),
      ],
      handleFor: (id) => id.toUpperCase(),
    )));
    // The ListView lays out b, c, a top→down. Locate each and compare dy.
    final firstY = tester.getTopLeft(find.text('to P-B').first).dy;
    final midY = tester.getTopLeft(find.text('to P-C').first).dy;
    final lastY = tester.getTopLeft(find.text('to P-A').first).dy;
    expect(firstY < midY, true);
    expect(midY < lastY, true);
  });

  testWidgets('failed draft shows gentle recovery copy, not blame',
      (tester) async {
    await tester.pumpWidget(_host(OutreachHistory(
      drafts: [_d('x', DraftStatus.failed, error: 'transport')],
      handleFor: (_) => 'Kemi',
    )));
    expect(find.textContaining("didn't go through"), findsOneWidget);
    expect(find.textContaining('failed'), findsNothing);
  });

  testWidgets('status labels are warm, never metric-shaped', (tester) async {
    await tester.pumpWidget(_host(OutreachHistory(
      drafts: [
        _d('a', DraftStatus.sent),
        _d('b', DraftStatus.pendingReview),
        _d('c', DraftStatus.discarded),
      ],
      handleFor: (_) => 'Kemi',
    )));
    expect(find.text('sent'), findsOneWidget);
    expect(find.text('draft'), findsOneWidget);
    expect(find.text('put aside'), findsOneWidget);
  });
}
