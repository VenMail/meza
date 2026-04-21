import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/design/tokens.dart';
import 'package:mezaam/onboarding/voice_picker.dart';

void main() {
  Widget host(Widget child) => MaterialApp(
        home: MezaTheme(child: child),
      );

  testWidgets('never labels the voices by gender', (tester) async {
    await tester.pumpWidget(host(
      VoicePicker(onSelected: (_) {}),
    ));
    // Banned in UI: gender labels. §6 of the brief pins "warmer" / "cooler".
    expect(find.textContaining('Female'), findsNothing);
    expect(find.textContaining('Male'), findsNothing);
    expect(find.text('Warmer'), findsOneWidget);
    expect(find.text('Cooler'), findsOneWidget);
  });

  testWidgets('tapping an orb emits the matching palette', (tester) async {
    VoicePalette? selected;
    await tester.pumpWidget(host(
      VoicePicker(onSelected: (p) => selected = p),
    ));
    // AvatarField breathes continuously so pumpAndSettle would time out.
    // Bounded pump long enough for the 150ms press animation to release.
    await tester.tap(find.text('Warmer'));
    await tester.pump(const Duration(milliseconds: 200));
    expect(selected?.identifier, 'warmer');
  });
}
