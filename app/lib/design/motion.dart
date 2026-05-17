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

  /// Forget sweep — screen desaturation from color to grayscale.
  /// [animation] drives 0→1; at 1 the child is fully desaturated.
  static Widget sweepDesaturate({
    required Widget child,
    required Animation<double> animation,
  }) {
    return AnimatedBuilder(
      animation: animation,
      builder: (context, _) {
        // 0 = full color, 1 = grayscale
        final t =
            Curves.easeInOutQuart.transform(animation.value.clamp(0.0, 1.0));
        // Linear interpolation between identity matrix (t=0) and luminosity matrix (t=1).
        final r1 = 0.2126 * t;
        final g1 = 0.7152 * t;
        final b1 = 0.0722 * t;
        return ColorFiltered(
          colorFilter: ColorFilter.matrix([
            1 - t + r1,
            g1,
            b1,
            0,
            0,
            r1,
            1 - t + g1,
            b1,
            0,
            0,
            r1,
            g1,
            1 - t + b1,
            0,
            0,
            0,
            0,
            0,
            1,
            0,
          ]),
          child: child,
        );
      },
      child: child,
    );
  }
}

/// Breathing controller — manages the avatar's 12/18/8 bpm rhythms.
///
/// The animation loops forward→reverse→forward in a sine-eased curve. When
/// reduce-motion is enabled callers pass `reduceMotion: true` and the
/// controller collapses to a stable mid-breath value (no kinesis), leaving
/// presence to be expressed via opacity/hue by the painter. Principle #11.
class BreathingController extends AnimationController {
  bool _reduceMotion;

  BreathingController({
    required super.vsync,
    BreathingRate rate = BreathingRate.idle,
    bool reduceMotion = false,
  })  : _reduceMotion = reduceMotion,
        super(
          duration: rate.duration,
          value: 0.5, // Start at mid-breath
        ) {
    addStatusListener(_onStatus);
  }

  void _onStatus(AnimationStatus status) {
    if (_reduceMotion) return;
    if (status == AnimationStatus.completed) {
      reverse();
    } else if (status == AnimationStatus.dismissed) {
      forward();
    }
  }

  /// Start the loop. Safe to call repeatedly.
  void start() {
    if (_reduceMotion) {
      stop();
      value = 0.5;
      return;
    }
    if (!isAnimating) {
      forward();
    }
  }

  /// Change the breathing rate without restarting the whole controller.
  void setRate(BreathingRate rate) {
    duration = rate.duration;
    if (!_reduceMotion) forward();
  }

  /// Toggle reduce-motion at runtime (accessibility setting changed).
  void setReduceMotion(bool value) {
    if (_reduceMotion == value) return;
    _reduceMotion = value;
    if (value) {
      stop();
      this.value = 0.5;
    } else {
      start();
    }
  }

  bool get reduceMotion => _reduceMotion;

  @override
  void dispose() {
    removeStatusListener(_onStatus);
    super.dispose();
  }
}

enum BreathingRate {
  idle, // ~12 bpm
  listening, // ~18 bpm
  remembering; // ~8 bpm

  Duration get duration {
    switch (this) {
      case BreathingRate.idle:
        return const Duration(milliseconds: 5000); // 5s cycle
      case BreathingRate.listening:
        return const Duration(milliseconds: 3333);
      case BreathingRate.remembering:
        return const Duration(milliseconds: 7500);
    }
  }
}
