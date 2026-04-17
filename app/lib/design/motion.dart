import 'package:flutter/material.dart';

/// Mezaam motion system — five tokens only.
///
/// calm / arrive / hush / sweep / pulse
///
/// Nothing bounces. Nothing overshoots.
/// See docs/11-ui-ux-brief.md §12.
@immutable
class MezaMotion {
  const MezaMotion._();

  // Spring configurations
  static const SpringDescription calm = SpringDescription(
    mass: 1,
    stiffness: 180,
    damping: 22,
  );

  static const SpringDescription arrive = SpringDescription(
    mass: 1,
    stiffness: 260,
    damping: 28,
  );

  // Duration-based curves (for fades, opacity shifts)
  static const Duration hushDuration = Duration(milliseconds: 600);
  static const Curve hushCurve = Curves.easeOutCubic;

  static const Duration sweepDuration = Duration(milliseconds: 400);
  static const Curve sweepCurve = Curves.easeInOutQuart;

  static const Duration pulseDuration = Duration(milliseconds: 120);
  static const Curve pulseCurve = Curves.easeOutQuad;

  // Convenience methods for common transitions

  /// Default breathing — gentle spring
  static Animation<double> breathe(AnimationController controller) {
    return CurvedAnimation(
      parent: controller,
      curve: Curves.easeInOutSine,
    );
  }

  /// Memory arriving — snappier spring
  static Animation<double> arriving(AnimationController controller) {
    return SpringSimulation(
      arrive,
      controller.value,
      1.0,
      VelocityEstimate(
        pixelsPerSecond: Offset.zero,
        time: Duration.zero,
      ),
    ).asAnimation(controller);
  }

  /// Gentle fade — hush curve
  static Widget hushFade({
    required Widget child,
    required Animation<double> animation,
  }) {
    return FadeTransition(
      opacity: CurvedAnimation(
        parent: animation,
        curve: hushCurve,
      ),
      child: child,
    );
  }

  /// Forget sweep — screen desaturation
  static Widget sweepDesaturate({
    required Widget child,
    required Animation<double> animation,
  }) {
    return AnimatedBuilder(
      animation: animation,
      builder: (context, child) {
        final value = CurvedAnimation(
          parent: animation,
          curve: sweepCurve,
        ).value;
        return ColorFiltered(
          colorFilter: ColorFilter.matrix([
            0.2126 + 0.7874 * (1 - value), 0.7152 - 0.7152 * (1 - value), 0.0722 - 0.0722 * (1 - value), 0, 0,
            0.2126 - 0.2126 * (1 - value), 0.7152 + 0.2848 * (1 - value), 0.0722 - 0.0722 * (1 - value), 0, 0,
            0.2126 - 0.2126 * (1 - value), 0.7152 - 0.7152 * (1 - value), 0.0722 + 0.9278 * (1 - value), 0, 0,
            0, 0, 0, 1, 0,
          ]),
          child: child!,
        );
      },
      child: child,
    );
  }
}

/// Breathing controller — manages the avatar's 12/18/8 bpm rhythms.
class BreathingController extends AnimationController {
  BreathingController({
    required super.vsync,
    BreathingRate rate = BreathingRate.idle,
  }) : super(
          duration: rate.duration,
          value: 0.5, // Start at mid-breath
        );

  void setRate(BreathingRate rate) {
    duration = rate.duration;
    forward();
  }

  @override
  void forward({double? from}) {
    // Continuous breathing — loop between 0 and 1 with sine curve
    addStatusListener((status) {
      if (status == AnimationStatus.completed) {
        reverse();
      } else if (status == AnimationStatus.dismissed) {
        forward();
      }
    });
    super.forward(from: from);
  }
}

enum BreathingRate {
  idle,      // ~12 bpm
  listening, // ~18 bpm
  remembering; // ~8 bpm

  Duration get duration {
    switch (this) {
      case BreathingRate.idle:
        return const Duration(milliseconds: 5000); // 5s = 12 bpm
      case BreathingRate.listening:
        return const Duration(milliseconds: 3333); // 3.33s = 18 bpm
      case BreathingRate.remembering:
        return const Duration(milliseconds: 7500); // 7.5s = 8 bpm
    }
  }
}
