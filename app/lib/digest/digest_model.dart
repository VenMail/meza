// Client-side model mirroring `mezaam_digest::Digest`.
//
// The digest lands as JSON from `/v1/digest/compose`; this file owns
// the decode + any client-only computed properties (e.g. mood→icon
// maps). Intents are modelled as a sealed hierarchy so the UI can
// pattern-match on them and dispatch to the right screen.

import 'package:flutter/widgets.dart';

import '../companion/meza_character.dart';

MezaMood moodFromId(int id) {
  switch (id) {
    case 1:
      return MezaMood.curious;
    case 2:
      return MezaMood.thinking;
    case 3:
      return MezaMood.warm;
    case 4:
      return MezaMood.alert;
    case 5:
      return MezaMood.shy;
    case 6:
      return MezaMood.sleepy;
    case 0:
    default:
      return MezaMood.idle;
  }
}

enum CardKind {
  lovedOnes,
  reply,
  important,
  bill,
  newsletter,
  peopleGap,
  growthNudge;

  static CardKind fromJson(String s) {
    switch (s) {
      case 'loved_ones':
        return CardKind.lovedOnes;
      case 'reply':
        return CardKind.reply;
      case 'important':
        return CardKind.important;
      case 'bill':
        return CardKind.bill;
      case 'newsletter':
        return CardKind.newsletter;
      case 'people_gap':
        return CardKind.peopleGap;
      case 'growth_nudge':
        return CardKind.growthNudge;
      default:
        return CardKind.important;
    }
  }
}

sealed class CardIntent {
  const CardIntent();

  factory CardIntent.fromJson(Map<String, dynamic> j) {
    final kind = j['kind'] as String;
    switch (kind) {
      case 'open_thread':
        return OpenThreadIntent(threadId: j['thread_id'] as String);
      case 'draft_reply':
        return DraftReplyIntent(
          threadId: j['thread_id'] as String,
          suggested: j['suggested'] as String?,
        );
      case 'nudge_person':
        return NudgePersonIntent(
          personId: j['person_id'] as String,
          suggested: j['suggested'] as String?,
        );
      case 'open_growth_event':
        return OpenGrowthEventIntent(eventId: j['event_id'] as String);
      case 'dismiss':
      default:
        return const DismissIntent();
    }
  }
}

class OpenThreadIntent extends CardIntent {
  final String threadId;
  const OpenThreadIntent({required this.threadId});
}

class DraftReplyIntent extends CardIntent {
  final String threadId;
  final String? suggested;
  const DraftReplyIntent({required this.threadId, this.suggested});
}

class NudgePersonIntent extends CardIntent {
  final String personId;
  final String? suggested;
  const NudgePersonIntent({required this.personId, this.suggested});
}

class OpenGrowthEventIntent extends CardIntent {
  final String eventId;
  const OpenGrowthEventIntent({required this.eventId});
}

class DismissIntent extends CardIntent {
  const DismissIntent();
}

@immutable
class DigestCard {
  final String id;
  final CardKind kind;
  final String headline;
  final String body;
  final String spokenLine;
  final CardIntent intent;
  final MezaMood mood;

  const DigestCard({
    required this.id,
    required this.kind,
    required this.headline,
    required this.body,
    required this.spokenLine,
    required this.intent,
    required this.mood,
  });

  factory DigestCard.fromJson(Map<String, dynamic> j) => DigestCard(
        id: j['id'] as String,
        kind: CardKind.fromJson(j['kind'] as String),
        headline: j['headline'] as String,
        body: j['body'] as String,
        spokenLine: j['spoken_line'] as String,
        intent: CardIntent.fromJson(
          (j['intent'] as Map).cast<String, dynamic>(),
        ),
        mood: moodFromId(j['mood'] as int? ?? 0),
      );
}

@immutable
class Digest {
  final int generatedAtUnix;
  final String spokenIntro;
  final List<DigestCard> cards;

  const Digest({
    required this.generatedAtUnix,
    required this.spokenIntro,
    required this.cards,
  });

  factory Digest.fromJson(Map<String, dynamic> j) => Digest(
        generatedAtUnix: j['generated_at_unix'] as int,
        spokenIntro: j['spoken_intro'] as String,
        cards: (j['cards'] as List)
            .cast<Map<String, dynamic>>()
            .map(DigestCard.fromJson)
            .toList(),
      );

  bool get isEmpty => cards.isEmpty;
}
