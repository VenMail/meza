// Viseme vocabulary for Meza's speech.
//
// A viseme is a mouth shape that groups phonemes that look alike on
// the face. We use an 8-entry set (Preston Blair minus a few redundant
// ones) because anything bigger than that doesn't read at mascot size
// and anything smaller reads as a single "blah blah" loop.
//
// The speech driver (see `meza_speech.dart`) feeds a stream of
// [VisemeEvent]s into [MezaCharacterController.setViseme], which in
// turn is read by both the CustomPainter fallback and the Rive
// artboard binding — one public API, two render paths.

import 'package:flutter/foundation.dart';

enum Viseme {
  /// Rest — mouth closed, neutral. Used at silence.
  rest,

  /// "ah", "aa" — wide open vowel.
  ahh,

  /// "ee", "ih" — small gap, mouth corners wide.
  eee,

  /// "oh", "uh" — rounded medium.
  ohh,

  /// "oo", "w" — small tight round.
  ooo,

  /// "f", "v" — lower lip tucked under teeth.
  fv,

  /// "l", "n", "t", "d" — tip of tongue visible.
  lnt,

  /// "m", "b", "p" — lips pressed closed.
  mbp,
}

/// One scheduled mouth shape. `durationMs` is how long to hold before
/// the next event arrives; the driver interpolates between shapes over
/// ~60 ms at the boundary so transitions don't pop.
@immutable
class VisemeEvent {
  const VisemeEvent(this.viseme, this.durationMs);

  final Viseme viseme;
  final int durationMs;
}

/// Minimal grapheme → viseme mapper used when the server doesn't send
/// a real viseme track. Consumes a lowercased ASCII string and yields
/// a best-effort stream of events. Not linguistically accurate — it's
/// a "mouth is doing something plausible while words come out" fake.
Iterable<VisemeEvent> fakeVisemesFromText(String text,
    {int msPerChar = 75}) sync* {
  // Chunk punctuation + whitespace as rests.
  for (final rune in text.toLowerCase().runes) {
    final ch = String.fromCharCode(rune);
    final v = _charToViseme(ch);
    final d = v == Viseme.rest ? (msPerChar / 2).round() : msPerChar;
    yield VisemeEvent(v, d);
  }
  // Trail-off rest so the mouth closes after the sentence.
  yield const VisemeEvent(Viseme.rest, 120);
}

Viseme _charToViseme(String c) {
  switch (c) {
    case 'a':
      return Viseme.ahh;
    case 'e':
    case 'i':
    case 'y':
      return Viseme.eee;
    case 'o':
      return Viseme.ohh;
    case 'u':
    case 'w':
      return Viseme.ooo;
    case 'f':
    case 'v':
      return Viseme.fv;
    case 'l':
    case 'n':
    case 't':
    case 'd':
    case 's':
    case 'z':
      return Viseme.lnt;
    case 'm':
    case 'b':
    case 'p':
      return Viseme.mbp;
    default:
      return Viseme.rest;
  }
}

/// Static mouth-shape data for the painter fallback. Each entry is the
/// outer mouth outline as fractional coordinates relative to the eye
/// line — (dx, dy) where dx is [-1..1] across the face and dy is
/// [0..1] down from the eye line. The painter scales these to the
/// mascot size.
///
/// Shapes are intentionally simple (4-6 points) so they read at 88 px.
class VisemeShape {
  const VisemeShape({
    required this.ring,
    required this.fillOpen,
    this.tongue = false,
    this.teeth = false,
  });

  /// Outer lip ring. Closed polygon. Coordinates are normalised.
  final List<(double, double)> ring;

  /// 0 = closed, 1 = fully open — drives the dark interior fill size.
  final double fillOpen;

  /// If true, the painter draws a small tongue highlight inside.
  final bool tongue;

  /// If true, the painter draws a teeth highlight at the top of the
  /// opening. Used for F/V-style visemes.
  final bool teeth;

  static const VisemeShape rest = VisemeShape(
    ring: [(-0.18, 0.28), (0.18, 0.28)],
    fillOpen: 0,
  );
  static const VisemeShape ahh = VisemeShape(
    ring: [(-0.20, 0.22), (-0.08, 0.44), (0.08, 0.44), (0.20, 0.22)],
    fillOpen: 0.9,
  );
  static const VisemeShape eee = VisemeShape(
    ring: [(-0.22, 0.30), (-0.10, 0.38), (0.10, 0.38), (0.22, 0.30)],
    fillOpen: 0.35,
    teeth: true,
  );
  static const VisemeShape ohh = VisemeShape(
    ring: [(-0.14, 0.26), (-0.10, 0.42), (0.10, 0.42), (0.14, 0.26)],
    fillOpen: 0.7,
  );
  static const VisemeShape ooo = VisemeShape(
    ring: [(-0.09, 0.30), (-0.07, 0.40), (0.07, 0.40), (0.09, 0.30)],
    fillOpen: 0.6,
  );
  static const VisemeShape fv = VisemeShape(
    ring: [(-0.16, 0.30), (0.16, 0.30)],
    fillOpen: 0.15,
    teeth: true,
  );
  static const VisemeShape lnt = VisemeShape(
    ring: [(-0.14, 0.28), (-0.08, 0.40), (0.08, 0.40), (0.14, 0.28)],
    fillOpen: 0.5,
    tongue: true,
  );
  static const VisemeShape mbp = VisemeShape(
    ring: [(-0.14, 0.28), (0.14, 0.28)],
    fillOpen: 0,
  );

  static VisemeShape of(Viseme v) {
    switch (v) {
      case Viseme.rest:
        return rest;
      case Viseme.ahh:
        return ahh;
      case Viseme.eee:
        return eee;
      case Viseme.ohh:
        return ohh;
      case Viseme.ooo:
        return ooo;
      case Viseme.fv:
        return fv;
      case Viseme.lnt:
        return lnt;
      case Viseme.mbp:
        return mbp;
    }
  }

  /// Linearly interpolate between two shapes. Used at viseme
  /// boundaries to avoid popping.
  static VisemeShape lerp(VisemeShape a, VisemeShape b, double t) {
    final ringLen =
        a.ring.length < b.ring.length ? a.ring.length : b.ring.length;
    final mixed = <(double, double)>[];
    for (var i = 0; i < ringLen; i++) {
      final ax = a.ring[i].$1, ay = a.ring[i].$2;
      final bx = b.ring[i].$1, by = b.ring[i].$2;
      mixed.add((_lerp(ax, bx, t), _lerp(ay, by, t)));
    }
    return VisemeShape(
      ring: mixed,
      fillOpen: _lerp(a.fillOpen, b.fillOpen, t),
      tongue: t < 0.5 ? a.tongue : b.tongue,
      teeth: t < 0.5 ? a.teeth : b.teeth,
    );
  }

  static double _lerp(double a, double b, double t) => a + (b - a) * t;
}
