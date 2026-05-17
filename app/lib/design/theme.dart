import 'package:flutter/material.dart';
import 'palette.dart';

/// Time-of-day phase. Drives the ambient tilt of the palette.
///
/// See docs/11-ui-ux-brief.md §11 (time-of-day tilt) and §3 principle 3
/// ("Meza adapts; the user doesn't").
enum TimeOfDayPhase {
  /// Before 10:00 — brighten ~5%, breathe slightly faster.
  morning,

  /// 10:00–sunset — neutral.
  day,

  /// Sunset–23:00 — warm ~8% toward coral.
  evening,

  /// 23:00–06:00 — dim ~15%, slow motion.
  night;

  static TimeOfDayPhase fromDate(DateTime now) {
    final hour = now.hour;
    if (hour < 6) return TimeOfDayPhase.night;
    if (hour < 10) return TimeOfDayPhase.morning;
    if (hour < 18) return TimeOfDayPhase.day;
    if (hour < 23) return TimeOfDayPhase.evening;
    return TimeOfDayPhase.night;
  }

  /// Brightness scalar applied to inks and accents. 1.0 = unchanged.
  double get brightnessScale {
    switch (this) {
      case TimeOfDayPhase.morning:
        return 1.05;
      case TimeOfDayPhase.day:
        return 1.0;
      case TimeOfDayPhase.evening:
        return 1.0;
      case TimeOfDayPhase.night:
        return 0.85;
    }
  }

  /// How much to pull the palette toward coral in evening.
  /// 0 = neutral. Used as a lerp factor on ink/accent colors.
  double get warmthTilt {
    switch (this) {
      case TimeOfDayPhase.evening:
        return 0.08;
      default:
        return 0.0;
    }
  }

  /// Motion-rate multiplier. <1 slows everything down.
  double get motionScale {
    switch (this) {
      case TimeOfDayPhase.morning:
        return 1.05;
      case TimeOfDayPhase.night:
        return 0.85;
      default:
        return 1.0;
    }
  }
}

/// Ambient environment surfaced to every widget — time-of-day + reduce-motion.
///
/// Read via `MezaTheme.of(context)`. Never cache the value across frames; it
/// rebuilds when the user's accessibility settings change.
@immutable
class MezaEnvironment {
  /// Current time-of-day phase driving the palette tilt.
  final TimeOfDayPhase phase;

  /// Platform-reported "Reduce Motion" preference (iOS Settings, Android
  /// "Remove animations"). When true, motion becomes opacity + color-temp
  /// with amplitude near zero. Principle #11 — reduce-motion is sacred.
  final bool reduceMotion;

  const MezaEnvironment({
    required this.phase,
    required this.reduceMotion,
  });

  static const MezaEnvironment defaults = MezaEnvironment(
    phase: TimeOfDayPhase.day,
    reduceMotion: false,
  );

  /// Tilt a color toward the evening coral warmth and apply brightness scaling.
  Color tilt(Color base) {
    final warm = Color.lerp(
      base,
      const Color(0xFFFF7B6B), // voiceA dawn coral, same value as palette
      phase.warmthTilt,
    )!;
    final s = phase.brightnessScale;
    return Color.fromARGB(
      warm.alpha,
      (warm.red * s).clamp(0, 255).round(),
      (warm.green * s).clamp(0, 255).round(),
      (warm.blue * s).clamp(0, 255).round(),
    );
  }

  /// Scale a duration by the current motion-scale. Respects reduce-motion
  /// by collapsing durations to ~zero-effect (1ms) so callers can still
  /// rely on the widget contract without painting kinesis.
  Duration scaleDuration(Duration base) {
    if (reduceMotion) return const Duration(milliseconds: 1);
    return Duration(
      microseconds: (base.inMicroseconds / phase.motionScale).round(),
    );
  }

  MezaEnvironment copyWith({
    TimeOfDayPhase? phase,
    bool? reduceMotion,
  }) {
    return MezaEnvironment(
      phase: phase ?? this.phase,
      reduceMotion: reduceMotion ?? this.reduceMotion,
    );
  }
}

/// `MezaTheme` — the single ambient surface every Meza widget reads from.
///
/// Wrap the app at the root; it listens to `MediaQuery.disableAnimationsOf`
/// for the reduce-motion signal, and refreshes its `TimeOfDayPhase` on
/// every build so the palette tilt tracks the clock.
class MezaTheme extends StatefulWidget {
  final Widget child;

  /// Optional override — tests pin the phase so goldens are deterministic.
  final TimeOfDayPhase? phaseOverride;

  /// Optional override for reduce-motion; defaults to the platform signal.
  final bool? reduceMotionOverride;

  const MezaTheme({
    super.key,
    required this.child,
    this.phaseOverride,
    this.reduceMotionOverride,
  });

  /// Read the current environment. Falls back to [MezaEnvironment.defaults]
  /// when no ancestor exists (useful for isolated widget tests).
  static MezaEnvironment of(BuildContext context) {
    final inherited =
        context.dependOnInheritedWidgetOfExactType<_MezaThemeScope>();
    return inherited?.env ?? MezaEnvironment.defaults;
  }

  @override
  State<MezaTheme> createState() => _MezaThemeState();
}

class _MezaThemeState extends State<MezaTheme> with WidgetsBindingObserver {
  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  @override
  void didChangeAccessibilityFeatures() {
    // System accessibility flag flipped — rebuild with the new reduce-motion.
    setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    final reduceMotion = widget.reduceMotionOverride ??
        MediaQuery.maybeDisableAnimationsOf(context) ??
        false;
    final phase =
        widget.phaseOverride ?? TimeOfDayPhase.fromDate(DateTime.now());
    final env = MezaEnvironment(phase: phase, reduceMotion: reduceMotion);
    return _MezaThemeScope(env: env, child: widget.child);
  }
}

class _MezaThemeScope extends InheritedWidget {
  final MezaEnvironment env;

  const _MezaThemeScope({
    required this.env,
    required super.child,
  });

  @override
  bool updateShouldNotify(_MezaThemeScope old) => old.env != env;
}

/// Convenience: tilt a [VoicePalette]'s gradient for the current phase.
List<Color> tiltedOrbGradient(VoicePalette palette, MezaEnvironment env) {
  return palette.orbGradient.map(env.tilt).toList(growable: false);
}
