// Speech driver — consumes a stream of VisemeEvents and pushes them
// into a MezaCharacterController in real time.
//
// Three sources feed this:
//
//   1. Offline fake — for dev/tests, derived from the text string via
//      [fakeVisemesFromText]. No audio; mouth moves plausibly while a
//      TTS plays.
//
//   2. Server-side viseme track — when the gateway ships a TTS stream
//      that includes (viseme_id, duration_ms) events, we consume that
//      stream directly. Azure, Deepgram, and Cartesia all expose this.
//
//   3. Amplitude-derived — low-quality fallback for TTS engines that
//      don't expose visemes (e.g. OS-local TTS on Android). A single
//      amplitude stream drives a shared-body "open mouth" shape.
//
// At the end of a speech segment, the driver optionally fires a
// "face-tuck" reaction: Meza turns her face away briefly, implying
// she's done speaking and waiting for the user. This is the user-
// requested "tuck their face in a random direction" behaviour.

import 'dart:async';
import 'dart:math' as math;

import 'meza_character.dart';
import 'meza_visemes.dart';

enum TuckDirection { left, right, down, none }

class SpeechDriver {
  SpeechDriver(this._controller);

  final MezaCharacterController _controller;
  Completer<void>? _done;
  bool _cancelled = false;

  /// Speak a scripted sequence of viseme events. Returns a future that
  /// completes when the last event finishes (or [cancel] is called).
  ///
  /// If [faceTuckAtEnd] is true, fires a dramatic face-tuck as the
  /// final beat. Usable mid-sentence for "…" pauses as well — call
  /// [speak] twice with `faceTuckAtEnd: true` in the middle.
  Future<void> speak(
    Iterable<VisemeEvent> events, {
    bool faceTuckAtEnd = false,
  }) async {
    _cancelled = false;
    _done = Completer<void>();

    _controller.setSpeaking(true);
    for (final ev in events) {
      if (_cancelled) break;
      _controller.setViseme(ev.viseme);
      await Future<void>.delayed(Duration(milliseconds: ev.durationMs));
    }
    _controller.setViseme(Viseme.rest);
    _controller.setSpeaking(false);

    if (faceTuckAtEnd && !_cancelled) {
      final dir = _pickTuck();
      _controller.faceTuck(dir);
      await Future<void>.delayed(const Duration(milliseconds: 520));
      _controller.faceTuck(TuckDirection.none);
    }

    _done?.complete();
    _done = null;
  }

  /// Convenience: speak plaintext with a fake viseme track derived
  /// from the grapheme stream. Timing matches a ~600 wpm reader —
  /// which is unrealistically fast, but calibrated to feel alive
  /// during a ~1-2 second sentence.
  Future<void> speakText(String text, {bool faceTuckAtEnd = false}) {
    return speak(
      fakeVisemesFromText(text, msPerChar: 60),
      faceTuckAtEnd: faceTuckAtEnd,
    );
  }

  void cancel() {
    _cancelled = true;
    _controller.setViseme(Viseme.rest);
    _controller.setSpeaking(false);
    _controller.faceTuck(TuckDirection.none);
    _done?.complete();
    _done = null;
  }

  /// Pick a dramatic face-tuck direction at random. We bias away from
  /// "none" (which means no tuck) and weight "down" lightly because
  /// hiding downward reads a bit sad.
  TuckDirection _pickTuck() {
    final r = math.Random().nextDouble();
    if (r < 0.45) return TuckDirection.left;
    if (r < 0.85) return TuckDirection.right;
    return TuckDirection.down;
  }
}
