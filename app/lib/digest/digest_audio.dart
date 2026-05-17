// Audio-first digest playback.
//
// When the user is walking, cooking, driving, or otherwise can't look
// at the phone, the digest plays back as a continuous TTS briefing.
// This module assembles the spoken track from `Digest.spokenIntro`
// plus each card's `spokenLine`, with small pauses between items.
//
// TTS engine:
//
//   * For dev/test, we support a pluggable `SpeakerBackend` so unit
//     tests can assert speak-order without any audio playback.
//   * The real backend streams audio from `just_audio` (already a
//     pubspec dep) over an on-device TTS or cloud synthesizer. The
//     cloud path is implemented behind a lazy gateway endpoint that
//     doesn't exist yet — when it lands, only the backend class
//     changes, not this module.
//
// Pauses are deliberate — the companion brief in docs/03-voice-ux.md
// insists on "deep attention, minimal words". 900 ms between cards is
// enough for the listener to breathe.

import 'dart:async';

import '../companion/meza_character.dart';
import '../companion/meza_speech.dart';
import 'digest_model.dart';

/// Pluggable speaker — swap to a real TTS backend in production.
abstract class SpeakerBackend {
  Future<void> speak(String text);
  Future<void> stop();
}

/// Fake backend that just records the lines spoken. Used by tests and
/// by any "silent mode" where the user wants to see the digest read
/// but not hear it.
class RecordingSpeaker implements SpeakerBackend {
  final List<String> utterances = [];

  @override
  Future<void> speak(String text) async {
    utterances.add(text);
  }

  @override
  Future<void> stop() async {}
}

class DigestAudioPlayer {
  DigestAudioPlayer(this._speaker, {MezaCharacterController? controller})
      : _speech = controller == null ? null : SpeechDriver(controller);

  final SpeakerBackend _speaker;

  /// Optional viseme driver — when present, every spoken line also
  /// drives Meza's mouth in sync. When null, the player is a pure
  /// audio player (used by unit tests and the "silent" digest mode).
  final SpeechDriver? _speech;
  bool _cancelled = false;

  /// Play the entire digest. Returns once playback ends naturally or
  /// [stop] has been called.
  Future<void> play(
    Digest digest, {
    Duration interCardPause = const Duration(milliseconds: 900),
    Duration introPause = const Duration(milliseconds: 650),
  }) async {
    _cancelled = false;
    await _speakAndSync(digest.spokenIntro);
    await _pause(introPause);
    for (var i = 0; i < digest.cards.length; i++) {
      if (_cancelled) return;
      final card = digest.cards[i];
      await _speakAndSync(card.spokenLine, faceTuckAtEnd: true);
      if (i < digest.cards.length - 1) {
        await _pause(interCardPause);
      }
    }
  }

  Future<void> _speakAndSync(String line, {bool faceTuckAtEnd = false}) async {
    if (_speech == null) {
      await _speaker.speak(line);
      return;
    }
    // Run audio + visemes in parallel. The speech driver's mock
    // timing (60 ms/char) matches typical TTS at ~1x speed; real TTS
    // engines with viseme tracks should replace speakText here.
    await Future.wait([
      _speaker.speak(line),
      _speech.speakText(line, faceTuckAtEnd: faceTuckAtEnd),
    ]);
  }

  Future<void> stop() async {
    _cancelled = true;
    _speech?.cancel();
    await _speaker.stop();
  }

  Future<void> _pause(Duration d) async {
    final end = DateTime.now().add(d);
    while (DateTime.now().isBefore(end)) {
      if (_cancelled) return;
      await Future<void>.delayed(const Duration(milliseconds: 40));
    }
  }
}
