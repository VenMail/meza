// Client-side models mirroring the Rust `mezaam_briefings` crate.
//
// Wire format is stable JSON produced by `/v1/briefings/flashcards` and
// `/v1/personality/build`. Categories are serialised as snake_case
// strings on the wire.

import 'package:flutter/foundation.dart';

import '../companion/meza_character.dart';
import '../digest/digest_model.dart' show moodFromId;

enum BriefingCategory {
  news,
  relationships,
  career;

  static BriefingCategory fromJson(String s) {
    switch (s) {
      case 'news':
        return BriefingCategory.news;
      case 'relationships':
        return BriefingCategory.relationships;
      case 'career':
        return BriefingCategory.career;
      default:
        return BriefingCategory.news;
    }
  }

  String get label {
    switch (this) {
      case BriefingCategory.news:
        return 'News';
      case BriefingCategory.relationships:
        return 'Relationships';
      case BriefingCategory.career:
        return 'Career';
    }
  }
}

@immutable
class BriefingCard {
  final String id;
  final BriefingCategory category;
  final String headline;
  final String spokenLine;
  final String body;
  final List<String> citedEmailIds;
  final List<String> diveInPrompts;
  final MezaMood mood;

  const BriefingCard({
    required this.id,
    required this.category,
    required this.headline,
    required this.spokenLine,
    required this.body,
    required this.citedEmailIds,
    required this.diveInPrompts,
    required this.mood,
  });

  factory BriefingCard.fromJson(Map<String, dynamic> j) => BriefingCard(
        id: j['id'] as String,
        category: BriefingCategory.fromJson(j['category'] as String),
        headline: j['headline'] as String,
        spokenLine: j['spoken_line'] as String,
        body: j['body'] as String,
        citedEmailIds: ((j['cited_email_ids'] as List?) ?? const [])
            .cast<String>(),
        diveInPrompts: ((j['dive_in_prompts'] as List?) ?? const [])
            .cast<String>(),
        mood: moodFromId(j['mood'] as int? ?? 0),
      );
}

@immutable
class BriefingSet {
  final int generatedAtUnix;
  final String spokenIntro;
  final List<BriefingCard> cards;

  const BriefingSet({
    required this.generatedAtUnix,
    required this.spokenIntro,
    required this.cards,
  });

  factory BriefingSet.fromJson(Map<String, dynamic> j) => BriefingSet(
        generatedAtUnix: j['generated_at_unix'] as int? ?? 0,
        spokenIntro: (j['spoken_intro'] as String?) ?? '',
        cards: ((j['cards'] as List?) ?? const [])
            .cast<Map<String, dynamic>>()
            .map(BriefingCard.fromJson)
            .toList(),
      );

  bool get isEmpty => cards.isEmpty;
}

@immutable
class PersonalityDoc {
  final String markdown;
  final int version;
  final int generatedAtUnix;
  final int emailsAnalyzed;

  const PersonalityDoc({
    required this.markdown,
    required this.version,
    required this.generatedAtUnix,
    required this.emailsAnalyzed,
  });

  factory PersonalityDoc.fromJson(Map<String, dynamic> j) => PersonalityDoc(
        markdown: j['markdown'] as String? ?? '',
        version: j['version'] as int? ?? 1,
        generatedAtUnix: j['generated_at_unix'] as int? ?? 0,
        emailsAnalyzed: j['emails_analyzed'] as int? ?? 0,
      );
}
