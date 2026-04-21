import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/design/tokens.dart';
import 'package:mezaam/onboarding/first_moment.dart';

Widget _host(Widget child) =>
    MaterialApp(home: MezaTheme(child: child));

void main() {
  testWidgets('invite step shows the warm prompt and ready button',
      (tester) async {
    await tester.pumpWidget(_host(FirstMoment(
      voicePalette: VoicePalette.voiceA,
      onFirstMemoryCaptured: (_) {},
      onComplete: () {},
    )));
    expect(find.textContaining('someone who matters'), findsOneWidget);
    expect(find.text("i'm ready"), findsOneWidget);
  });

  testWidgets('ready → capture → submit reflects back and fires callbacks',
      (tester) async {
    String? captured;
    var completed = false;
    await tester.pumpWidget(_host(FirstMoment(
      voicePalette: VoicePalette.voiceA,
      onFirstMemoryCaptured: (t) => captured = t,
      onComplete: () => completed = true,
    )));
    await tester.tap(find.text("i'm ready"));
    await tester.pump();
    await tester.enterText(
        find.byType(TextField), 'my sister turns forty this year');
    await tester.tap(find.text("that's it"));
    await tester.pump();
    expect(captured, 'my sister turns forty this year');
    expect(find.textContaining("i've got it"), findsOneWidget);
    // Reflection lasts 4s, then onComplete fires.
    await tester.pump(const Duration(seconds: 5));
    expect(completed, true);
  });

  testWidgets('empty submit does not fire callbacks', (tester) async {
    String? captured;
    await tester.pumpWidget(_host(FirstMoment(
      voicePalette: VoicePalette.voiceA,
      onFirstMemoryCaptured: (t) => captured = t,
      onComplete: () {},
    )));
    await tester.tap(find.text("i'm ready"));
    await tester.pump();
    await tester.tap(find.text("that's it"));
    await tester.pump();
    expect(captured, isNull);
  });
}
