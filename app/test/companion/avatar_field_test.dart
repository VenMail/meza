import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/companion/avatar_field.dart';
import 'package:mezaam/design/tokens.dart';

void main() {
  Widget host({
    required Widget child,
    bool reduceMotion = false,
    TimeOfDayPhase phase = TimeOfDayPhase.day,
  }) {
    return MaterialApp(
      home: MezaTheme(
        reduceMotionOverride: reduceMotion,
        phaseOverride: phase,
        child: Scaffold(body: Center(child: child)),
      ),
    );
  }

  testWidgets('renders without throwing in idle state', (tester) async {
    await tester.pumpWidget(host(
      child: const AvatarField(palette: VoicePalette.voiceA, size: 120),
    ));
    await tester.pump(const Duration(milliseconds: 16));
    expect(find.byType(AvatarField), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  testWidgets('mood transitions do not throw', (tester) async {
    Widget build(AvatarState state) => host(
          child: AvatarField(
            palette: VoicePalette.voiceB,
            state: state,
            size: 120,
          ),
        );

    await tester.pumpWidget(build(AvatarState.idle));
    await tester.pumpWidget(build(AvatarState.listening));
    await tester.pumpWidget(build(AvatarState.speaking));
    await tester.pumpWidget(build(AvatarState.remembering));
    await tester.pumpWidget(build(AvatarState.quiet));
    await tester.pump(const Duration(milliseconds: 200));
    expect(tester.takeException(), isNull);
  });

  testWidgets('long press fires callback', (tester) async {
    var fired = 0;
    await tester.pumpWidget(host(
      child: AvatarField(
        palette: VoicePalette.voiceA,
        size: 120,
        onLongPress: () => fired++,
      ),
    ));
    await tester.longPress(find.byType(AvatarField));
    expect(fired, 1);
  });

  testWidgets('reduce-motion path renders without motion breaks',
      (tester) async {
    await tester.pumpWidget(host(
      reduceMotion: true,
      child: const AvatarField(
        palette: VoicePalette.voiceA,
        state: AvatarState.listening,
        size: 120,
      ),
    ));
    // Pump a few frames — under reduce-motion the breath is pinned and
    // frames must still be stable (no controller churn).
    for (var i = 0; i < 5; i++) {
      await tester.pump(const Duration(milliseconds: 50));
    }
    expect(tester.takeException(), isNull);
  });
}
