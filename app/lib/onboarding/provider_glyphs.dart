// Hand-built provider glyphs — no font dependency, no bitmap asset.
// These render the Google "G", the Outlook envelope, and the generic
// @-sign entirely from Flutter primitives. It's the escape hatch we
// took when users reported the Material icon font failing to load
// (`Icons.g_mobiledata_rounded` was just empty squares on some
// devices). Since these are CustomPainters, they always render.

import 'dart:math' as math;

import 'package:flutter/material.dart';

/// The four Google brand colours (as of 2015 refresh, used by the
/// one-letter G-on-white mark everywhere).
class _GoogleBrand {
  static const blue = Color(0xFF4285F4);
  static const red = Color(0xFFEA4335);
  static const yellow = Color(0xFFFBBC05);
  static const green = Color(0xFF34A853);
}

class GoogleGlyph extends StatelessWidget {
  const GoogleGlyph({super.key, this.size = 22});
  final double size;

  @override
  Widget build(BuildContext context) {
    return SizedBox.square(
      dimension: size,
      child: CustomPaint(painter: _GooglePainter()),
    );
  }
}

class _GooglePainter extends CustomPainter {
  @override
  void paint(Canvas canvas, Size size) {
    final s = size.shortestSide;
    final center = Offset(size.width / 2, size.height / 2);
    final radius = s * 0.48;
    final stroke = s * 0.18;

    // White background disk — ensures the G reads on dark UI.
    final bg = Paint()..color = Colors.white;
    canvas.drawCircle(center, s * 0.5, bg);

    // Draw the ring in four coloured arcs. Each quadrant gets its
    // brand colour. The inner cutaway (the bar of the G) replaces the
    // right side with a white rectangle afterwards.
    final rect = Rect.fromCircle(center: center, radius: radius - stroke / 2);
    final paint = Paint()
      ..style = PaintingStyle.stroke
      ..strokeWidth = stroke
      ..strokeCap = StrokeCap.butt;

    // Blue: top-right quadrant (12→3 o'clock) plus part of the bar.
    canvas.drawArc(
      rect,
      -math.pi / 2,
      math.pi / 2 + 0.15,
      false,
      paint..color = _GoogleBrand.blue,
    );
    // Green: 3→6 o'clock.
    canvas.drawArc(
      rect,
      0.15 - 0.05,
      math.pi / 2,
      false,
      paint..color = _GoogleBrand.green,
    );
    // Yellow: 6→9 o'clock.
    canvas.drawArc(
      rect,
      math.pi / 2,
      math.pi / 2,
      false,
      paint..color = _GoogleBrand.yellow,
    );
    // Red: 9→12 o'clock.
    canvas.drawArc(
      rect,
      math.pi,
      math.pi / 2,
      false,
      paint..color = _GoogleBrand.red,
    );

    // The bar of the G — a horizontal blue rectangle extending from
    // roughly the centre to the right edge.
    final barY = center.dy - s * 0.05;
    final barH = s * 0.13;
    final barL = center.dx + s * 0.02;
    final barR = center.dx + radius * 0.95;
    final bar = Paint()..color = _GoogleBrand.blue;
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        Rect.fromLTRB(barL, barY, barR, barY + barH),
        Radius.circular(s * 0.04),
      ),
      bar,
    );

    // Notch: small white square at the bottom-right of the ring to
    // separate the blue bar from the ring stroke.
    final notch = Paint()..color = Colors.white;
    canvas.drawRect(
      Rect.fromLTWH(
        barR - s * 0.06,
        barY - s * 0.02,
        s * 0.06,
        barH + s * 0.04,
      ),
      notch,
    );
  }

  @override
  bool shouldRepaint(covariant _) => false;
}

/// Simple envelope (Outlook + IMAP use it).
class EnvelopeGlyph extends StatelessWidget {
  const EnvelopeGlyph({super.key, this.size = 22, this.color});
  final double size;
  final Color? color;

  @override
  Widget build(BuildContext context) {
    final c = color ?? Theme.of(context).colorScheme.onSurface;
    return SizedBox.square(
      dimension: size,
      child: CustomPaint(painter: _EnvelopePainter(c)),
    );
  }
}

class _EnvelopePainter extends CustomPainter {
  _EnvelopePainter(this.color);
  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final p = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = size.shortestSide * 0.09
      ..strokeJoin = StrokeJoin.round
      ..strokeCap = StrokeCap.round;

    final pad = size.width * 0.12;
    final rect = Rect.fromLTRB(
      pad,
      pad + size.height * 0.06,
      size.width - pad,
      size.height - pad,
    );
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        rect,
        Radius.circular(size.width * 0.08),
      ),
      p,
    );
    // Flap — two lines from top corners meeting at the centre.
    final flap = Path()
      ..moveTo(rect.left, rect.top + size.height * 0.04)
      ..lineTo(rect.center.dx, rect.center.dy)
      ..lineTo(rect.right, rect.top + size.height * 0.04);
    canvas.drawPath(flap, p);
  }

  @override
  bool shouldRepaint(covariant _) => false;
}

/// Venmail "V" glyph — an envelope silhouette with a V-shaped flap.
class VenmailGlyph extends StatelessWidget {
  const VenmailGlyph({super.key, this.size = 22});
  final double size;

  @override
  Widget build(BuildContext context) {
    return SizedBox.square(
      dimension: size,
      child: CustomPaint(painter: _VenmailPainter()),
    );
  }
}

class _VenmailPainter extends CustomPainter {
  @override
  void paint(Canvas canvas, Size size) {
    final p = Paint()
      ..color = const Color(0xFFEA580C)
      ..style = PaintingStyle.stroke
      ..strokeWidth = size.shortestSide * 0.09
      ..strokeJoin = StrokeJoin.round
      ..strokeCap = StrokeCap.round;

    final pad = size.width * 0.1;
    final rect = Rect.fromLTRB(
      pad,
      pad + size.height * 0.1,
      size.width - pad,
      size.height - pad,
    );
    canvas.drawRRect(
      RRect.fromRectAndRadius(rect, Radius.circular(size.width * 0.08)),
      p,
    );
    // V-shaped open flap from top corners → centre-bottom of top edge.
    final flapMid = Offset(rect.center.dx, rect.top + size.height * 0.3);
    final flap = Path()
      ..moveTo(rect.left, rect.top)
      ..lineTo(flapMid.dx, flapMid.dy)
      ..lineTo(rect.right, rect.top);
    canvas.drawPath(flap, p);
  }

  @override
  bool shouldRepaint(covariant _) => false;
}

class AtSignGlyph extends StatelessWidget {
  const AtSignGlyph({super.key, this.size = 22, this.color});
  final double size;
  final Color? color;

  @override
  Widget build(BuildContext context) {
    final c = color ?? Theme.of(context).colorScheme.onSurface;
    return SizedBox.square(
      dimension: size,
      child: CustomPaint(painter: _AtPainter(c)),
    );
  }
}

class _AtPainter extends CustomPainter {
  _AtPainter(this.color);
  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final p = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = size.shortestSide * 0.08
      ..strokeCap = StrokeCap.round;
    final centre = Offset(size.width / 2, size.height / 2);
    final outer = size.shortestSide * 0.44;
    final inner = size.shortestSide * 0.16;
    // Outer near-circle, open on the bottom-right.
    final outerRect = Rect.fromCircle(center: centre, radius: outer);
    canvas.drawArc(outerRect, -0.3, math.pi * 1.75, false, p);
    // Inner 'a' shape — small circle
    canvas.drawCircle(centre, inner, p);
    // The tail that connects the outer arc into the a's bowl
    canvas.drawArc(
      Rect.fromCircle(center: centre, radius: inner * 1.4),
      -math.pi / 3,
      math.pi,
      false,
      p,
    );
  }

  @override
  bool shouldRepaint(covariant _) => false;
}
