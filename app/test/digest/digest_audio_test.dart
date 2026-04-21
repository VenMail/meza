// Digest audio player — speak order + cancellation.

import 'package:flutter_test/flutter_test.dart';

import 'package:mezaam/companion/meza_character.dart';
import 'package:mezaam/digest/digest_audio.dart';
import 'package:mezaam/digest/digest_model.dart';

void main() {
  Digest fixture() => const Digest(
        generatedAtUnix: 0,
        spokenIntro: 'Good morning, Chi. Three things.',
        cards: [
          DigestCard(
            id: '1',
            kind: CardKind.lovedOnes,
            headline: 'Mom · hi',
            body: 'A quick hello and a photo from the garden.',
            spokenLine: 'Mom said hi — she sent a garden photo.',
            intent: DismissIntent(),
            mood: MezaMood.warm,
          ),
          DigestCard(
            id: '2',
            kind: CardKind.reply,
            headline: 'Ben · ride Saturday?',
            body: 'Asking about Saturday ride plans.',
            spokenLine: 'Ben is asking about Saturday plans.',
            intent: DismissIntent(),
            mood: MezaMood.curious,
          ),
        ],
      );

  test('plays intro then each card in order', () async {
    final spk = RecordingSpeaker();
    final p = DigestAudioPlayer(spk);
    await p.play(
      fixture(),
      interCardPause: const Duration(milliseconds: 10),
      introPause: const Duration(milliseconds: 10),
    );
    expect(spk.utterances, [
      'Good morning, Chi. Three things.',
      'Mom said hi — she sent a garden photo.',
      'Ben is asking about Saturday plans.',
    ]);
  });

  test('stop cancels mid-playback', () async {
    final spk = RecordingSpeaker();
    final p = DigestAudioPlayer(spk);
    final f = p.play(
      fixture(),
      interCardPause: const Duration(milliseconds: 500),
      introPause: const Duration(milliseconds: 500),
    );
    await Future<void>.delayed(const Duration(milliseconds: 50));
    await p.stop();
    await f;
    // After the intro the 500 ms pause fires — stop() should kick in
    // and prevent any card-line from playing.
    expect(spk.utterances, ['Good morning, Chi. Three things.']);
  });
}
