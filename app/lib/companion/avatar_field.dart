import 'dart:math';
import 'package:flutter/material.dart';
import '../design/tokens.dart';

/// Meza's presence — the avatar field.
///
/// A single continuous orb with organic physics. Not a character, not a face.
/// A field that breathes, listens, speaks, remembers.
///
/// See docs/11-ui-ux-brief.md §5.
class AvatarField extends StatefulWidget {
  final VoicePalette palette;
  final AvatarState state;
  final double size;
  final VoidCallback? onLongPress;

  const AvatarField({
    super.key,
    required this.palette,
    this.state = AvatarState.idle,
    this.size = 200,
    this.onLongPress,
  });

  @override
  State<AvatarField> createState() => _AvatarFieldState();
}

enum AvatarState {
  idle,      // ~12 bpm breathing
  listening, // ~18 bpm, more alert
  speaking,  // Phoneme animation active
  remembering, // ~8 bpm, slower, deeper
  quiet,     // Minimal presence
}

class _AvatarFieldState extends State<AvatarField>
    with TickerProviderStateMixin {
  late AnimationController _breathController;
  late AnimationController _speakController;

  @override
  void initState() {
    super.initState();
    _breathController = BreathingController(
      vsync: this,
      rate: _breathingRate,
    );
    _breathController.forward();

    _speakController = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 200),
    );
  }

  @override
  void didUpdateWidget(AvatarField oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.state != widget.state) {
      _updateBreathingRate();
    }
  }

  void _updateBreathingRate() {
    if (_breathController is BreathingController) {
      (_breathController as BreathingController).setRate(_breathingRate);
    }
  }

  BreathingRate get _breathingRate {
    switch (widget.state) {
      case AvatarState.idle:
      case AvatarState.quiet:
        return BreathingRate.idle;
      case AvatarState.listening:
      case AvatarState.speaking:
        return BreathingRate.listening;
      case AvatarState.remembering:
        return BreathingRate.remembering;
    }
  }

  @override
  void dispose() {
    _breathController.dispose();
    _speakController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      onLongPress: widget.onLongPress,
      child: AnimatedBuilder(
        animation: _breathController,
        builder: (context, child) {
          return CustomPaint(
            size: Size(widget.size, widget.size),
            painter: _OrbPainter(
              palette: widget.palette,
              breathValue: _breathController.value,
              speakValue: widget.state == AvatarState.speaking
                  ? _speakController.value
                  : 0,
            ),
          );
        },
      ),
    );
  }
}

/// Custom painter for the organic orb.
///
/// Uses layered gradients with radial distortions.
/// Shader optimization tracked for later GPU tier detection.
class _OrbPainter extends CustomPainter {
  final VoicePalette palette;
  final double breathValue;
  final double speakValue;

  _OrbPainter({
    required this.palette,
    required this.breathValue,
    required this.speakValue,
  });

  @override
  void paint(Canvas canvas, Size size) {
    final center = Offset(size.width / 2, size.height / 2);
    final baseRadius = size.width / 2 * 0.85;

    // Breathing modulation: 0.92 to 1.08 scale
    final breathScale = 0.92 + (breathValue * 0.16);
    final radius = baseRadius * breathScale;

    // Speaking adds slight wobble
    final wobbleRadius = radius * (1 + speakValue * 0.03);

    // Layer 1: Deep outer glow
    final outerPaint = Paint()
      ..shader = RadialGradient(
        colors: [
          palette.orbGradient.first.withOpacity(0.3),
          palette.orbGradient.first.withOpacity(0),
        ],
        stops: const [0.0, 1.0],
      ).createShader(Rect.fromCircle(center: center, radius: wobbleRadius * 1.5));

    canvas.drawCircle(center, wobbleRadius * 1.5, outerPaint);

    // Layer 2: Mid gradient body
    final midPaint = Paint()
      ..shader = RadialGradient(
        colors: [
          palette.orbGradient[1],
          palette.orbGradient.first,
        ],
        stops: const [0.3, 1.0],
      ).createShader(Rect.fromCircle(center: center, radius: wobbleRadius));

    canvas.drawCircle(center, wobbleRadius, midPaint);

    // Layer 3: Inner highlight (breathing offset)
    final highlightOffset = Offset(
      center.dx - wobbleRadius * 0.3 * (1 - breathValue * 0.5),
      center.dy - wobbleRadius * 0.3 * breathValue,
    );

    final highlightPaint = Paint()
      ..shader = RadialGradient(
        colors: [
          palette.orbGradient.last.withOpacity(0.6),
          palette.orbGradient.last.withOpacity(0),
        ],
        stops: const [0.0, 0.5],
      ).createShader(Rect.fromCircle(center: highlightOffset, radius: wobbleRadius * 0.5));

    canvas.drawCircle(highlightOffset, wobbleRadius * 0.5, highlightPaint);

    // Layer 4: Subtle noise/texture (placeholder for shader noise)
    final noisePaint = Paint()
      ..color = palette.primary.withOpacity(0.05)
      ..maskFilter = const MaskFilter.blur(BlurStyle.normal, 2);

    canvas.drawCircle(center, wobbleRadius * 0.9, noisePaint);
  }

  @override
  bool shouldRepaint(covariant _OrbPainter oldDelegate) {
    return oldDelegate.breathValue != breathValue ||
        oldDelegate.speakValue != speakValue ||
        oldDelegate.palette != palette;
  }
}

/// GPU tier detection for shader fallback.
///
/// Returns true if the device can run the full shader orb,
/// false to use the CustomPainter fallback.
bool canUseShaderOrb() {
  // TODO: Implement GPU tier detection
  // - Check Platform for iOS/Android version
  // - Check device info for GPU capabilities
  // - Cache result for session
  return false; // Conservative default: use painter
}
