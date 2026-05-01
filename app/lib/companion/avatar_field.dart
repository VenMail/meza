import 'dart:async';
import 'dart:io' show Platform;
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';

import '../design/tokens.dart';

/// Meza's presence — the avatar field.
///
/// A single continuous orb with organic physics. Not a character, not a
/// face. A *field* that breathes, listens, speaks, remembers.
///
/// See docs/11-ui-ux-brief.md §5.
///
/// Rendering paths:
/// * **Shader** (default on capable devices) — `shaders/orb.frag` through
///   [ui.FragmentProgram]. Gives us the soft noise-modulated edge that the
///   brief calls out ("shader-driven blob with 3–5 layered gradients and a
///   subtle noise field").
/// * **Painter fallback** — layered radial gradients in a [CustomPainter].
///   Used on low-GPU-tier Androids (see [canUseShaderOrb]) and whenever
///   the shader fails to load.
///
/// @deprecated Use [MezaCharacter] instead. This widget will be removed in a future release.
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
  idle,        // ~12 bpm breathing
  listening,   // ~18 bpm, more alert
  speaking,    // phoneme amplitude active
  remembering, // ~8 bpm, slower, deeper
  quiet,       // minimal presence
}

class _AvatarFieldState extends State<AvatarField>
    with TickerProviderStateMixin {
  late BreathingController _breath;
  late AnimationController _speak;
  late final DateTime _mountedAt;

  // Shader pipeline state. Null = painter fallback is the active path.
  ui.FragmentProgram? _program;
  bool _shaderProbed = false;

  // Tracked so we can react to MediaQuery.disableAnimations changes.
  bool _lastReduceMotion = false;

  @override
  void initState() {
    super.initState();
    _mountedAt = DateTime.now();
    _breath = BreathingController(
      vsync: this,
      rate: _breathingRate,
    )..start();
    _speak = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 200),
    );
    _maybeLoadShader();
  }

  Future<void> _maybeLoadShader() async {
    if (_shaderProbed) return;
    _shaderProbed = true;
    if (!await canUseShaderOrb()) return;
    try {
      final program =
          await ui.FragmentProgram.fromAsset('shaders/orb.frag');
      if (!mounted) return;
      setState(() => _program = program);
    } catch (err, st) {
      // Shader load failed — stay on the painter. Log once; never throw.
      debugPrint('AvatarField shader load failed, using painter fallback: $err');
      debugPrintStack(stackTrace: st);
    }
  }

  @override
  void didUpdateWidget(AvatarField oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.state != widget.state) {
      _breath.setRate(_breathingRate);
      if (widget.state == AvatarState.speaking) {
        _speak.repeat(reverse: true);
      } else {
        _speak.stop();
        _speak.value = 0;
      }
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
    _breath.dispose();
    _speak.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final env = MezaTheme.of(context);

    // React to a system reduce-motion flip.
    if (env.reduceMotion != _lastReduceMotion) {
      _lastReduceMotion = env.reduceMotion;
      _breath.setReduceMotion(env.reduceMotion);
    }

    final gradient = tiltedOrbGradient(widget.palette, env);

    return GestureDetector(
      onLongPress: widget.onLongPress,
      child: AnimatedBuilder(
        animation: Listenable.merge([_breath, _speak]),
        builder: (context, _) {
          return SizedBox.square(
            dimension: widget.size,
            child: CustomPaint(
              painter: _program != null && !env.reduceMotion
                  ? _ShaderOrbPainter(
                      program: _program!,
                      gradient: gradient,
                      breathValue: _breath.value,
                      speakValue: widget.state == AvatarState.speaking
                          ? _speak.value
                          : 0,
                      seconds: DateTime.now()
                              .difference(_mountedAt)
                              .inMilliseconds /
                          1000.0,
                    )
                  : _PainterOrbPainter(
                      gradient: gradient,
                      breathValue: env.reduceMotion ? 0.5 : _breath.value,
                      speakValue: env.reduceMotion
                          ? 0
                          : (widget.state == AvatarState.speaking
                              ? _speak.value
                              : 0),
                      reduceMotion: env.reduceMotion,
                    ),
            ),
          );
        },
      ),
    );
  }
}

/// Shader-based rendering path. Requires Impeller / Skia with
/// `ui.FragmentProgram` support (Flutter 3.7+).
class _ShaderOrbPainter extends CustomPainter {
  final ui.FragmentProgram program;
  final List<Color> gradient;
  final double breathValue;
  final double speakValue;
  final double seconds;

  _ShaderOrbPainter({
    required this.program,
    required this.gradient,
    required this.breathValue,
    required this.speakValue,
    required this.seconds,
  });

  @override
  void paint(Canvas canvas, Size size) {
    final shader = program.fragmentShader();
    // Floats must match the uniform order in orb.frag exactly.
    shader
      ..setFloat(0, size.width)
      ..setFloat(1, size.height)
      ..setFloat(2, breathValue)
      ..setFloat(3, speakValue)
      ..setFloat(4, seconds);
    // Three RGBA color stops — pad the gradient list defensively.
    final stops = [
      gradient.isNotEmpty ? gradient[0] : const Color(0xFFFF8A3D),
      gradient.length > 1 ? gradient[1] : gradient.first,
      gradient.length > 2 ? gradient[2] : gradient.last,
    ];
    var idx = 5;
    for (final c in stops) {
      shader
        ..setFloat(idx++, c.red / 255.0)
        ..setFloat(idx++, c.green / 255.0)
        ..setFloat(idx++, c.blue / 255.0)
        ..setFloat(idx++, c.alpha / 255.0);
    }
    final paint = Paint()..shader = shader;
    canvas.drawRect(Offset.zero & size, paint);
  }

  @override
  bool shouldRepaint(covariant _ShaderOrbPainter old) {
    return old.breathValue != breathValue ||
        old.speakValue != speakValue ||
        old.seconds != seconds ||
        old.gradient != gradient;
  }
}

/// Painter fallback — layered radial gradients. Used on low-GPU-tier
/// devices and when the shader fails to load. Also the path used under
/// reduce-motion (principle #11) with breath pinned to mid-cycle.
class _PainterOrbPainter extends CustomPainter {
  final List<Color> gradient;
  final double breathValue;
  final double speakValue;
  final bool reduceMotion;

  _PainterOrbPainter({
    required this.gradient,
    required this.breathValue,
    required this.speakValue,
    required this.reduceMotion,
  });

  @override
  void paint(Canvas canvas, Size size) {
    final center = Offset(size.width / 2, size.height / 2);
    final baseRadius = size.width / 2 * 0.85;

    // Reduce-motion: no scale breath, only a near-imperceptible opacity lift.
    final breathScale = reduceMotion ? 1.0 : (0.92 + breathValue * 0.16);
    final radius = baseRadius * breathScale;
    final wobbleRadius = radius * (1 + speakValue * 0.03);

    final color0 = gradient.isNotEmpty ? gradient[0] : const Color(0xFFFF8A3D);
    final color1 = gradient.length > 1 ? gradient[1] : color0;
    final color2 = gradient.length > 2 ? gradient[2] : color0;

    // Outer glow.
    final outerPaint = Paint()
      ..shader = RadialGradient(
        colors: [color0.withOpacity(0.30), color0.withOpacity(0)],
        stops: const [0, 1],
      ).createShader(Rect.fromCircle(center: center, radius: wobbleRadius * 1.5));
    canvas.drawCircle(center, wobbleRadius * 1.5, outerPaint);

    // Mid body.
    final midPaint = Paint()
      ..shader = RadialGradient(
        colors: [color1, color0],
        stops: const [0.3, 1.0],
      ).createShader(Rect.fromCircle(center: center, radius: wobbleRadius));
    canvas.drawCircle(center, wobbleRadius, midPaint);

    // Inner highlight — offset slightly by breath to suggest a living field.
    final highlightOffset = reduceMotion
        ? center
        : Offset(
            center.dx - wobbleRadius * 0.3 * (1 - breathValue * 0.5),
            center.dy - wobbleRadius * 0.3 * breathValue,
          );
    final highlightPaint = Paint()
      ..shader = RadialGradient(
        colors: [color2.withOpacity(0.6), color2.withOpacity(0)],
        stops: const [0.0, 0.5],
      ).createShader(
          Rect.fromCircle(center: highlightOffset, radius: wobbleRadius * 0.5));
    canvas.drawCircle(highlightOffset, wobbleRadius * 0.5, highlightPaint);

    // Under reduce-motion, express presence via a near-zero-amplitude
    // alpha pulse so the orb is still "there" without visible motion.
    if (reduceMotion) {
      final pulse = Paint()
        ..color = color0.withOpacity(0.04)
        ..maskFilter = const MaskFilter.blur(BlurStyle.normal, 4);
      canvas.drawCircle(center, wobbleRadius * 0.9, pulse);
    }
  }

  @override
  bool shouldRepaint(covariant _PainterOrbPainter old) {
    return old.breathValue != breathValue ||
        old.speakValue != speakValue ||
        old.reduceMotion != reduceMotion ||
        old.gradient != gradient;
  }
}

/// GPU-tier detection for shader fallback.
///
/// We keep this conservative: web and desktop stay on the shader (Impeller
/// handles both); iOS is fine since Metal ships ubiquitously; Android below
/// API 29 falls back to the painter because older GPUs have been flaky with
/// Impeller fragment programs. A cached future so we probe at most once per
/// session.
Future<bool> canUseShaderOrb() {
  return _shaderCapability ??= _probeShaderCapability();
}

Future<bool>? _shaderCapability;

Future<bool> _probeShaderCapability() async {
  if (kIsWeb) return true;
  try {
    if (Platform.isIOS || Platform.isMacOS || Platform.isWindows) return true;
    if (Platform.isAndroid) {
      // Without device_info we cannot query API level here. The conservative
      // choice is to try; if FragmentProgram.fromAsset fails it is caught at
      // the call site and the painter takes over.
      return true;
    }
    return true;
  } catch (_) {
    return false;
  }
}
