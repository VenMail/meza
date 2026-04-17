import 'package:flutter/material.dart';

/// Mezaam color system — dark default, warm blacks, no pure white/black/red.
/// See docs/11-ui-ux-brief.md §11.
///
/// NO pure white (#FFFFFF). NO pure black (#000000). NO red.
@immutable
class MezaColors {
  const MezaColors._();

  // Surface tokens
  static const Color surfaceVoid = Color(0xFF0B0705);      // App background — warm coffee-tinted black
  static const Color surfaceRaised = Color(0xFF181110);   // Memory card backgrounds
  static const Color surfaceOverlay = Color(0xFF25201D); // Elevated surfaces

  // Ink tokens (text)
  static const Color inkPrimary = Color(0xFFF5EDE0);     // Body text — cream, not white
  static const Color inkMuted = Color(0xFF9A8F82);       // Captions, timestamps
  static const Color inkSubtle = Color(0xFF6B6359);      // Hints, disabled

  // Accent tokens
  static const Color accentEmber = Color(0xFFFF8A3D);     // Meza attention, amber privacy light
  static const Color accentEmerald = Color(0xFF6FB091);   // Consent affirmed, green privacy light
  static const Color accentStone = Color(0xFF5C5955);     // Offline, neutral privacy light

  // Voice A palette (warm-feminine) — dawn coral → amber ember → soft gold
  static const List<Color> voiceAGradient = [
    Color(0xFFFF7B6B),  // Dawn coral
    Color(0xFFFF8A3D),  // Amber ember
    Color(0xFFFFC94D),  // Soft gold
  ];

  // Voice B palette (warm-masculine) — moonlit indigo → muted silver → deep plum
  static const List<Color> voiceBGradient = [
    Color(0xFF6B5B95),  // Moonlit indigo
    Color(0xFFB8B3C7),  // Muted silver
    Color(0xFF8B6B8B),  // Deep plum
  ];

  // Light mode (secondary — not the default)
  static const Color lightSurface = Color(0xFFF5EDE0);    // Warm cream background
  static const Color lightInk = Color(0xFF1F1510);      // Deep warm ink
  static const Color lightInkMuted = Color(0xFF6B5E55);

  // Time-of-day tilt (±5% conservative default)
  // These modifiers are applied programmatically via Color.lerp
  static const double tiltMorning = 0.05;   // Brighten 5%
  static const double tiltEvening = 0.08;    // Warm toward coral 8%
  static const double tiltNight = -0.15;    // Dim 15%
}

/// Voice identity color provider — maps voice selection to palette.
@immutable
class VoicePalette {
  final List<Color> orbGradient;
  final Color primary;
  final Color secondary;
  final String identifier; // 'warmer' or 'cooler' — never gender labels

  const VoicePalette({
    required this.orbGradient,
    required this.primary,
    required this.secondary,
    required this.identifier,
  });

  /// Voice A — warmer voice, dawn coral → amber → gold
  static const VoicePalette voiceA = VoicePalette(
    orbGradient: MezaColors.voiceAGradient,
    primary: Color(0xFFFF8A3D),   // Amber ember
    secondary: Color(0xFFFFC94D), // Soft gold
    identifier: 'warmer',
  );

  /// Voice B — cooler voice, moonlit indigo → silver → plum
  static const VoicePalette voiceB = VoicePalette(
    orbGradient: MezaColors.voiceBGradient,
    primary: Color(0xFFB8B3C7),    // Muted silver
    secondary: Color(0xFF6B5B95),  // Moonlit indigo
    identifier: 'cooler',
  );
}

/// Privacy Light states with user-facing phrases (meaning, not metrics).
/// See docs/11-ui-ux-brief.md §10.
@immutable
class PrivacyLightState {
  final Color color;
  final String phrase;
  final String? detail; // One sentence on tap, Meza's voice

  const PrivacyLightState({
    required this.color,
    required this.phrase,
    this.detail,
  });

  /// Green — nothing sent off-device this session
  static const PrivacyLightState justBetweenUs = PrivacyLightState(
    color: MezaColors.accentEmerald,
    phrase: 'Just between us.',
    detail: "Everything we've talked about is staying on your device.",
  );

  /// Amber — one or more turns went to a cloud model
  static const PrivacyLightState askedForHand = PrivacyLightState(
    color: MezaColors.accentEmber,
    phrase: 'I asked for a hand with that.',
    detail: "I asked a language model to help me say that more warmly. Nothing about the people in your life was sent.",
  );

  /// Stone — offline or disabled
  static const PrivacyLightState resting = PrivacyLightState(
    color: MezaColors.accentStone,
    phrase: 'Resting.',
  );
}
