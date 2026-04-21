import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

/// Mezaam haptic signature — a recognizable touch language.
///
/// Users should recognize Meza by feel alone.
/// Voice A: warmer, rounder taps. Voice B: crisper, lighter taps.
///
/// See docs/11-ui-ux-brief.md §13.
@immutable
class MezaHaptics {
  const MezaHaptics._();

  /// Single, warm, short tap — Meza starts listening
  static Future<void> attentionTap() async {
    await HapticFeedback.mediumImpact();
  }

  /// Very subtle tick synced to first syllable (optional, opt-in)
  static Future<void> speakUnderline() async {
    await HapticFeedback.lightImpact();
  }

  /// Double pulse, warmer on second — memory rises on screen
  static Future<void> memorySurface() async {
    await HapticFeedback.mediumImpact();
    await Future.delayed(const Duration(milliseconds: 100));
    await HapticFeedback.heavyImpact();
  }

  /// Gentle wave (3-tap decay) — outbound message sent
  static Future<void> outreachConfirm() async {
    await HapticFeedback.lightImpact();
    await Future.delayed(const Duration(milliseconds: 80));
    await HapticFeedback.lightImpact();
    await Future.delayed(const Duration(milliseconds: 120));
    await HapticFeedback.lightImpact();
  }

  /// Longer sweep, decreasing amplitude — forget command completes
  static Future<void> forgetSweep() async {
    await HapticFeedback.mediumImpact();
    await Future.delayed(const Duration(milliseconds: 150));
    await HapticFeedback.lightImpact();
    await Future.delayed(const Duration(milliseconds: 200));
    await HapticFeedback.lightImpact();
  }

  /// One long, soft pulse — any recoverable error (never sharp)
  static Future<void> errorGentle() async {
    await HapticFeedback.mediumImpact();
  }

  /// Voice-specific variants — slight accent difference
  static Future<void> attentionTapVoiceA() async {
    // Warmer, rounder — medium
    await HapticFeedback.mediumImpact();
  }

  static Future<void> attentionTapVoiceB() async {
    // Crisper, lighter — light
    await HapticFeedback.lightImpact();
  }
}
