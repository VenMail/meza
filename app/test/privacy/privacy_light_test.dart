import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/design/tokens.dart';
import 'package:mezaam/privacy/privacy_light.dart';

void main() {
  Widget host(Widget child) => MaterialApp(
        home: MezaTheme(
          phaseOverride: TimeOfDayPhase.day,
          child: Scaffold(body: Center(child: child)),
        ),
      );

  testWidgets('shows the user-facing phrase, never metrics', (tester) async {
    await tester.pumpWidget(host(
      const PrivacyLight(state: PrivacyLightState.justBetweenUs),
    ));
    expect(find.text('Just between us.'), findsOneWidget);
    // Forbidden in the Privacy Light copy: byte counts or JSON.
    expect(find.textContaining('bytes'), findsNothing);
    expect(find.textContaining('KB'), findsNothing);
  });

  testWidgets('amber state phrases the cloud turn as a sentence',
      (tester) async {
    await tester.pumpWidget(host(
      const PrivacyLight(state: PrivacyLightState.askedForHand),
    ));
    expect(find.text('I asked for a hand with that.'), findsOneWidget);
  });

  testWidgets('tap fires the provided callback', (tester) async {
    var fired = 0;
    await tester.pumpWidget(host(
      PrivacyLight(
        state: PrivacyLightState.justBetweenUs,
        onTap: () => fired++,
      ),
    ));
    await tester.tap(find.byType(PrivacyLight));
    expect(fired, 1);
  });

  testWidgets('detail sheet surfaces one plain-language sentence',
      (tester) async {
    await tester.pumpWidget(host(
      const PrivacyDetail(state: PrivacyLightState.askedForHand),
    ));
    expect(
      find.textContaining('Nothing about the people in your life was sent.'),
      findsOneWidget,
    );
  });
}
