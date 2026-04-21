import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/api/dto.dart';
import 'package:mezaam/outreach/nudge_banner.dart';

NudgeCandidate _nudge(String copy) => NudgeCandidate(
      personId: 'p-1',
      closeness: const ClosenessScore(
        value: 0.7,
        recency: 0.6,
        depth: 0.7,
        reciprocity: 1.0,
        consistency: 0.5,
      ),
      cadence: const Cadence(
        medianGapDays: 10,
        lastGapDays: 21,
        samples: 8,
      ),
      gapClass: 'past_healthy',
      copy: copy,
    );

Widget _host(Widget child) => MaterialApp(
      home: Scaffold(body: Center(child: SizedBox(width: 320, child: child))),
    );

void main() {
  group('NudgeBanner', () {
    testWidgets('thinking_of copy renders with handle', (tester) async {
      await tester.pumpWidget(_host(NudgeBanner(
        nudge: _nudge('thinking_of'),
        handle: 'Kemi',
        onDraft: () {},
        onDismiss: () {},
      )));
      expect(find.text('thinking of Kemi?'), findsOneWidget);
    });

    testWidgets('want_to_tell copy renders with handle', (tester) async {
      await tester.pumpWidget(_host(NudgeBanner(
        nudge: _nudge('want_to_tell'),
        handle: 'Ade',
        onDraft: () {},
        onDismiss: () {},
      )));
      expect(find.text('want to tell Ade something?'), findsOneWidget);
    });

    testWidgets('never cites day counts or streaks', (tester) async {
      for (final copy in ['thinking_of', 'want_to_tell', 'on_my_mind_too']) {
        await tester.pumpWidget(_host(NudgeBanner(
          nudge: _nudge(copy),
          handle: 'Kemi',
          onDraft: () {},
          onDismiss: () {},
        )));
        expect(find.textContaining('days'), findsNothing);
        expect(find.textContaining('streak'), findsNothing);
        expect(find.textContaining("haven't"), findsNothing);
        expect(find.textContaining("it's been"), findsNothing);
      }
    });

    testWidgets('tapping body fires onDraft', (tester) async {
      var drafts = 0;
      await tester.pumpWidget(_host(NudgeBanner(
        nudge: _nudge('thinking_of'),
        handle: 'Kemi',
        onDraft: () => drafts++,
        onDismiss: () {},
      )));
      await tester.tap(find.text('thinking of Kemi?'));
      await tester.pump();
      expect(drafts, 1);
    });

    testWidgets('tapping close fires onDismiss', (tester) async {
      var dismissed = 0;
      await tester.pumpWidget(_host(NudgeBanner(
        nudge: _nudge('thinking_of'),
        handle: 'Kemi',
        onDraft: () {},
        onDismiss: () => dismissed++,
      )));
      await tester.tap(find.byIcon(Icons.close));
      await tester.pump();
      expect(dismissed, 1);
    });
  });
}
