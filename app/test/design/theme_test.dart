import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/design/tokens.dart';

void main() {
  group('TimeOfDayPhase.fromDate', () {
    test('classifies morning / day / evening / night correctly', () {
      // Fixed calendar date; vary hour only.
      DateTime at(int hour) => DateTime(2026, 4, 17, hour, 0);
      expect(TimeOfDayPhase.fromDate(at(3)), TimeOfDayPhase.night);
      expect(TimeOfDayPhase.fromDate(at(8)), TimeOfDayPhase.morning);
      expect(TimeOfDayPhase.fromDate(at(14)), TimeOfDayPhase.day);
      expect(TimeOfDayPhase.fromDate(at(20)), TimeOfDayPhase.evening);
      expect(TimeOfDayPhase.fromDate(at(23)), TimeOfDayPhase.night);
    });

    test('phase scalars stay within sane bounds', () {
      for (final phase in TimeOfDayPhase.values) {
        expect(phase.brightnessScale, inInclusiveRange(0.5, 1.2));
        expect(phase.motionScale, inInclusiveRange(0.5, 1.2));
        expect(phase.warmthTilt, inInclusiveRange(0.0, 0.2));
      }
    });
  });

  group('MezaEnvironment.scaleDuration', () {
    test('reduce-motion collapses durations to ~zero', () {
      const env = MezaEnvironment(
        phase: TimeOfDayPhase.day,
        reduceMotion: true,
      );
      final scaled = env.scaleDuration(const Duration(milliseconds: 500));
      expect(scaled.inMilliseconds, lessThanOrEqualTo(2));
    });

    test('motion-scale applied when reduce-motion is off', () {
      const env = MezaEnvironment(
        phase: TimeOfDayPhase.night,
        reduceMotion: false,
      );
      final scaled = env.scaleDuration(const Duration(milliseconds: 1000));
      // Night slows motion ~15% → 1000ms / 0.85 ≈ 1176ms.
      expect(scaled.inMilliseconds, greaterThan(1050));
      expect(scaled.inMilliseconds, lessThan(1300));
    });
  });

  group('MezaTheme', () {
    testWidgets('defaults when no ancestor exists', (tester) async {
      late MezaEnvironment captured;
      await tester.pumpWidget(
        Builder(
          builder: (ctx) {
            captured = MezaTheme.of(ctx);
            return const SizedBox();
          },
        ),
      );
      expect(captured.reduceMotion, isFalse);
      expect(captured.phase, TimeOfDayPhase.day);
    });

    testWidgets('respects phase + reduce-motion overrides', (tester) async {
      late MezaEnvironment captured;
      await tester.pumpWidget(
        MezaTheme(
          phaseOverride: TimeOfDayPhase.night,
          reduceMotionOverride: true,
          child: Builder(
            builder: (ctx) {
              captured = MezaTheme.of(ctx);
              return const SizedBox();
            },
          ),
        ),
      );
      expect(captured.reduceMotion, isTrue);
      expect(captured.phase, TimeOfDayPhase.night);
    });
  });
}
