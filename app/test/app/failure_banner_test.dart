import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/app/failure_banner.dart';

Widget _host(Widget child) => MaterialApp(home: Scaffold(body: child));

void main() {
  testWidgets('offline kind renders warm copy, no error codes',
      (tester) async {
    await tester.pumpWidget(_host(FailureBanner(
      kind: FailureBannerKind.offline,
      onDismiss: () {},
    )));
    expect(find.textContaining("can't reach"), findsOneWidget);
    expect(find.textContaining('error'), findsNothing);
    expect(find.textContaining('500'), findsNothing);
    expect(find.textContaining('http'), findsNothing);
  });

  testWidgets('rate-limited kind stays emotion-framed', (tester) async {
    await tester.pumpWidget(_host(FailureBanner(
      kind: FailureBannerKind.rateLimited,
      onDismiss: () {},
    )));
    expect(find.textContaining('breath'), findsOneWidget);
    expect(find.textContaining('429'), findsNothing);
  });

  testWidgets('onDismiss fires on close', (tester) async {
    var dismissed = 0;
    await tester.pumpWidget(_host(FailureBanner(
      kind: FailureBannerKind.serverHiccup,
      onDismiss: () => dismissed++,
    )));
    await tester.tap(find.byIcon(Icons.close));
    await tester.pump();
    expect(dismissed, 1);
  });

  testWidgets('every variant avoids banned psychology copy', (tester) async {
    const banned = ['days', 'streak', "you haven't", 'falling behind'];
    for (final k in FailureBannerKind.values) {
      await tester.pumpWidget(_host(FailureBanner(
        kind: k,
        onDismiss: () {},
      )));
      for (final b in banned) {
        expect(find.textContaining(b), findsNothing,
            reason: 'kind $k should not contain $b');
      }
    }
  });
}
