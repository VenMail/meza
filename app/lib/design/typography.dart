import 'package:flutter/material.dart';

/// Mezaam typography system — two families only.
///
/// - Hanken Grotesk (variable): ambient UI, controls, captions
/// - Fraunces (variable with SOFT + WONK axes): memory content, letters
///
/// See docs/11-ui-ux-brief.md §7.
@immutable
class MezaTypography {
  const MezaTypography._();

  // Font families
  static const String _sans = 'HankenGrotesk';
  static const String _serif = 'Fraunces';

  // Variable weight values
  static const int weightLight = 300;
  static const int weightRegular = 400;
  static const int weightMedium = 500;
  static const int weightSemibold = 600;
  static const int weightBold = 700;

  /// Once-per-sentence speaker shift: Meza speaks softer, user captions firmer
  static const int weightMezaSpeaking = 450; // Slightly lighter
  static const int weightUserCaption = 550; // Slightly firmer

  // Fraunces SOFT axis: 0 = sharp, 100 = soft. We use softer when remembering.
  static const double frauncesSharp = 0;
  static const double frauncesSoft = 50;
  static const double frauncesVerySoft = 100;

  // Fraunces WONK axis: 0 = no wonk, 1 = max wonk. Subtle use only.
  static const double frauncesNoWonk = 0;
  static const double frauncesWonk = 0.5;

  // Base text theme
  static TextTheme get textTheme => TextTheme(
        // Display — large serif for memory headings
        displayLarge: _serifStyle(
          size: 48,
          weight: weightRegular,
          soft: frauncesSoft,
          height: 1.1,
        ),
        displayMedium: _serifStyle(
          size: 36,
          weight: weightRegular,
          soft: frauncesSoft,
          height: 1.15,
        ),
        displaySmall: _serifStyle(
          size: 28,
          weight: weightRegular,
          soft: frauncesSoft,
          height: 1.2,
        ),

        // Headline — considered sentences
        headlineLarge: _serifStyle(
          size: 24,
          weight: weightRegular,
          soft: frauncesSoft,
          height: 1.3,
        ),
        headlineMedium: _serifStyle(
          size: 20,
          weight: weightRegular,
          soft: frauncesSoft,
          height: 1.35,
        ),
        headlineSmall: _serifStyle(
          size: 18,
          weight: weightRegular,
          soft: frauncesSharp,
          height: 1.4,
        ),

        // Title — ambient sans for UI chrome
        titleLarge: _sansStyle(
          size: 22,
          weight: weightMedium,
          height: 1.3,
        ),
        titleMedium: _sansStyle(
          size: 18,
          weight: weightMedium,
          height: 1.35,
        ),
        titleSmall: _sansStyle(
          size: 16,
          weight: weightMedium,
          height: 1.4,
        ),

        // Body — large, comfortable reading
        bodyLarge: _sansStyle(
          size: 18,
          weight: weightRegular,
          height: 1.5,
        ),
        bodyMedium: _sansStyle(
          size: 16,
          weight: weightRegular,
          height: 1.55,
        ),
        bodySmall: _sansStyle(
          size: 14,
          weight: weightRegular,
          height: 1.5,
        ),

        // Label — captions, timestamps
        labelLarge: _sansStyle(
          size: 14,
          weight: weightMedium,
          height: 1.4,
        ),
        labelMedium: _sansStyle(
          size: 12,
          weight: weightMedium,
          height: 1.35,
        ),
        labelSmall: _sansStyle(
          size: 11,
          weight: weightMedium,
          height: 1.3,
          letterSpacing: 0.5,
        ),
      );

  // --- Convenience getters that mirror the TextTheme slots ------------
  // Code in the wider app was written against `MezaTypography.bodyLarge`
  // / `.labelMedium` / etc. These getters resolve to the exact same
  // styles the theme uses, so callers don't need a BuildContext.

  static TextStyle get displayLarge => textTheme.displayLarge!;
  static TextStyle get displayMedium => textTheme.displayMedium!;
  static TextStyle get displaySmall => textTheme.displaySmall!;
  static TextStyle get headlineLarge => textTheme.headlineLarge!;
  static TextStyle get headlineMedium => textTheme.headlineMedium!;
  static TextStyle get headlineSmall => textTheme.headlineSmall!;
  static TextStyle get titleLarge => textTheme.titleLarge!;
  static TextStyle get titleMedium => textTheme.titleMedium!;
  static TextStyle get titleSmall => textTheme.titleSmall!;
  static TextStyle get bodyLarge => textTheme.bodyLarge!;
  static TextStyle get bodyMedium => textTheme.bodyMedium!;
  static TextStyle get bodySmall => textTheme.bodySmall!;
  static TextStyle get labelLarge => textTheme.labelLarge!;
  static TextStyle get labelMedium => textTheme.labelMedium!;
  static TextStyle get labelSmall => textTheme.labelSmall!;

  /// Memory content style — Fraunces with optional SOFT axis
  static TextStyle memoryContent({
    double size = 20,
    int weight = weightRegular,
    double soft = frauncesSoft,
    double wonk = frauncesNoWonk,
    Color? color,
  }) {
    return _serifStyle(
      size: size,
      weight: weight,
      soft: soft,
      wonk: wonk,
      height: 1.6,
      color: color,
    );
  }

  /// Meza speaking — slightly softer weight
  static TextStyle mezaSpeaking({
    double size = 18,
    Color? color,
  }) {
    return _sansStyle(
      size: size,
      weight: weightMezaSpeaking,
      height: 1.5,
      color: color,
    );
  }

  /// User caption — slightly firmer weight
  static TextStyle userCaption({
    double size = 18,
    Color? color,
  }) {
    return _sansStyle(
      size: size,
      weight: weightUserCaption,
      height: 1.5,
      color: color,
    );
  }

  // Private helpers
  static TextStyle _sansStyle({
    required double size,
    required int weight,
    double height = 1.5,
    double? letterSpacing,
    Color? color,
  }) {
    return TextStyle(
      fontFamily: _sans,
      fontSize: size,
      fontWeight: FontWeight.values[weight ~/ 100 - 1],
      height: height,
      letterSpacing: letterSpacing,
      color: color,
      fontVariations: [
        FontVariation('wght', weight.toDouble()),
      ],
    );
  }

  static TextStyle _serifStyle({
    required double size,
    required int weight,
    double soft = 0,
    double wonk = 0,
    double height = 1.5,
    Color? color,
  }) {
    return TextStyle(
      fontFamily: _serif,
      fontSize: size,
      fontWeight: FontWeight.values[weight ~/ 100 - 1],
      height: height,
      color: color,
      fontVariations: [
        FontVariation('wght', weight.toDouble()),
        FontVariation('SOFT', soft),
        FontVariation('WONK', wonk),
      ],
    );
  }
}
