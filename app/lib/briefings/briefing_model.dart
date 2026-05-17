// Client-side models mirroring the Rust `mezaam_briefings` crate.
//
// Wire format is stable JSON produced by `/v1/briefings/flashcards` and
// `/v1/personality/build`. Categories are serialised as snake_case
// strings on the wire.

import 'package:flutter/foundation.dart';

import '../companion/meza_character.dart';
import '../digest/digest_model.dart' show moodFromId;

enum BriefingCategory {
  personal,
  career,
  newsInterests;

  static BriefingCategory fromJson(Object? value) => switch (_asString(value)) {
        'personal' => BriefingCategory.personal,
        'career' => BriefingCategory.career,
        'news_interests' => BriefingCategory.newsInterests,
        // Backwards compatibility with old category names
        'news' => BriefingCategory.newsInterests,
        'relationships' => BriefingCategory.personal,
        _ => BriefingCategory.personal,
      };

  String get wireName => switch (this) {
        BriefingCategory.personal => 'personal',
        BriefingCategory.career => 'career',
        BriefingCategory.newsInterests => 'news_interests',
      };

  String get label => switch (this) {
        BriefingCategory.personal => 'Personal',
        BriefingCategory.career => 'Career',
        BriefingCategory.newsInterests => 'News & Interests',
      };
}

/// Why a [NamedAtom] was promoted out of the grouped tail. Drives the
/// subtle accent treatment in `EmailSummaryCard` (no decoration spam,
/// just a 1pt indicator stripe colored by tier).
enum ReasonTier {
  action,
  activeThread,
  openAsk,
  checkIn;

  static ReasonTier fromJson(Object? value) => switch (_asString(value)) {
        'action' => ReasonTier.action,
        'active_thread' => ReasonTier.activeThread,
        'open_ask' => ReasonTier.openAsk,
        'check_in' => ReasonTier.checkIn,
        _ => ReasonTier.action,
      };
}

/// Action kinds for recommended actions on a briefing card.
enum RecommendedActionKind {
  reply,
  replyAll,
  decline,
  acceptMeeting,
  proposeTime,
  archive,
  snooze,
  unsubscribe,
  forwardTo,
  markDone;

  static RecommendedActionKind fromJson(Object? value) =>
      switch (_asString(value)) {
        'reply' => RecommendedActionKind.reply,
        'reply_all' => RecommendedActionKind.replyAll,
        'decline' => RecommendedActionKind.decline,
        'accept_meeting' => RecommendedActionKind.acceptMeeting,
        'propose_time' => RecommendedActionKind.proposeTime,
        'archive' => RecommendedActionKind.archive,
        'snooze' => RecommendedActionKind.snooze,
        'unsubscribe' => RecommendedActionKind.unsubscribe,
        'forward_to' => RecommendedActionKind.forwardTo,
        'mark_done' => RecommendedActionKind.markDone,
        _ => RecommendedActionKind.reply,
      };
}

/// Confidence level for a recommended action.
enum RecommendedConfidence {
  high,
  medium,
  low;

  static RecommendedConfidence fromJson(Object? value) =>
      switch (_asString(value)) {
        'high' => RecommendedConfidence.high,
        'medium' => RecommendedConfidence.medium,
        'low' => RecommendedConfidence.low,
        _ => RecommendedConfidence.medium,
      };
}

/// A recommended action attached to a briefing card.
/// Mirrors the Rust `RecommendedAction` type.
@immutable
class RecommendedAction {
  final RecommendedActionKind kind;
  final String verbLabel;
  final String? bodyDraft;
  final String rationale;
  final RecommendedConfidence confidence;
  final ActionPlan? actionPlan;

  const RecommendedAction({
    required this.kind,
    required this.verbLabel,
    this.bodyDraft,
    required this.rationale,
    required this.confidence,
    this.actionPlan,
  });

  factory RecommendedAction.fromJson(Map<String, dynamic> j) =>
      RecommendedAction(
        kind: RecommendedActionKind.fromJson(j['kind']),
        verbLabel: _asString(j['verb_label']),
        bodyDraft: _asNullableString(j['body_draft']),
        rationale: _asString(j['rationale']),
        confidence: RecommendedConfidence.fromJson(j['confidence']),
        actionPlan: j['action_plan'] is Map
            ? ActionPlan.fromJson(
                (j['action_plan'] as Map).cast<String, dynamic>(),
              )
            : null,
      );

  bool get hasBodyDraft => bodyDraft != null && bodyDraft!.isNotEmpty;
}

@immutable
class ActionPlan {
  final String id;
  final String type;
  final String risk;
  final RecommendedConfidence confidence;
  final bool requiresApproval;
  final List<String> recipients;
  final String? draft;
  final List<ProviderOpPlan> providerOps;
  final List<String> citations;
  final String reasoningSummary;
  final UndoPlan? undoPlan;
  final int? expiresAtUnix;
  final String feedbackState;

  const ActionPlan({
    required this.id,
    required this.type,
    required this.risk,
    required this.confidence,
    required this.requiresApproval,
    required this.recipients,
    this.draft,
    required this.providerOps,
    required this.citations,
    required this.reasoningSummary,
    this.undoPlan,
    this.expiresAtUnix,
    required this.feedbackState,
  });

  factory ActionPlan.fromJson(Map<String, dynamic> j) => ActionPlan(
        id: _asString(j['id']),
        type: _asString(j['type']),
        risk: _asString(j['risk'], fallback: 'medium'),
        confidence: RecommendedConfidence.fromJson(j['confidence']),
        requiresApproval: (j['requires_approval'] as bool?) ?? true,
        recipients: _asStringList(j['recipients']),
        draft: _asNullableString(j['draft']),
        providerOps: _asMapList(j['provider_ops'])
            .map(ProviderOpPlan.fromJson)
            .toList(growable: false),
        citations: _asStringList(j['citations']),
        reasoningSummary: _asString(j['reasoning_summary']),
        undoPlan: j['undo_plan'] is Map
            ? UndoPlan.fromJson((j['undo_plan'] as Map).cast<String, dynamic>())
            : null,
        expiresAtUnix: _asNullableInt(j['expires_at_unix']),
        feedbackState: _asString(j['feedback_state'], fallback: 'unreviewed'),
      );
}

@immutable
class ProviderOpPlan {
  final String provider;
  final String op;
  final Map<String, dynamic> payload;

  const ProviderOpPlan({
    required this.provider,
    required this.op,
    required this.payload,
  });

  factory ProviderOpPlan.fromJson(Map<String, dynamic> j) => ProviderOpPlan(
        provider: _asString(j['provider']),
        op: _asString(j['op']),
        payload: _asStringMap(j['payload']),
      );
}

@immutable
class UndoPlan {
  final bool available;
  final String description;

  const UndoPlan({
    required this.available,
    required this.description,
  });

  factory UndoPlan.fromJson(Map<String, dynamic> j) => UndoPlan(
        available: (j['available'] as bool?) ?? false,
        description: _asString(j['description']),
      );
}

/// Sender geography tag from the Received-chain GeoIP decode.
@immutable
class GeoTag {
  final String? country; // ISO-3166-1 alpha-2
  final String? city;

  const GeoTag({this.country, this.city});

  factory GeoTag.fromJson(Map<String, dynamic> j) => GeoTag(
        country: _asNullableString(j['country']),
        city: _asNullableString(j['city']),
      );

  /// Best human-readable label, e.g. "Lagos" or "Lagos · NG" or "NG".
  String get label {
    final c = city;
    final co = country;
    if (c != null && c.isNotEmpty && co != null && co.isNotEmpty) {
      return '$c · $co';
    }
    return c ?? co ?? '';
  }

  bool get isEmpty => (country?.isEmpty ?? true) && (city?.isEmpty ?? true);
}

/// One named-contact one-clause atom in a briefing card.
@immutable
class NamedAtom {
  final String contact; // voice tag from relationships.md ("Marcel")
  final String atom; // ≤8-word verb-led clause
  final String mailId;
  final ReasonTier reasonTier;

  const NamedAtom({
    required this.contact,
    required this.atom,
    required this.mailId,
    this.reasonTier = ReasonTier.action,
  });

  factory NamedAtom.fromJson(Map<String, dynamic> j) => NamedAtom(
        contact: _asString(j['contact']),
        atom: _asString(j['atom']),
        mailId: _asString(j['mail_id']),
        reasonTier: ReasonTier.fromJson(j['reason_tier']),
      );
}

/// A rolled-up cluster — "checking in (3): Daniel, Aileen, Patrick" or
/// "new founders, Lagos (5)".
@immutable
class GroupedAtom {
  final String label;
  final int count;
  final List<String>? names;
  final GeoTag? geo;
  final List<String> mailIds;

  const GroupedAtom({
    required this.label,
    required this.count,
    this.names,
    this.geo,
    required this.mailIds,
  });

  factory GroupedAtom.fromJson(Map<String, dynamic> j) => GroupedAtom(
        label: _asString(j['label']),
        count: _asInt(j['count']),
        names: j.containsKey('names') ? _asStringList(j['names']) : null,
        geo: j['geo'] is Map
            ? GeoTag.fromJson((j['geo'] as Map).cast<String, dynamic>())
            : null,
        mailIds: _asStringList(j['mail_ids']),
      );
}

/// One day-bucket of a card's content. A card always has ≥1 bucket.
@immutable
class DayBucket {
  final String dayLabel; // "Today" | "Yesterday" | "Mon Apr 21"
  final int dayStartUnix;
  final int dayEndUnix;
  final int mailCountTotal; // true count before truncation
  final int mailCountShown; // ≤ user-configured cap (default 20)
  final String summary150; // ≤150 char screen line
  final List<NamedAtom> namedAtoms;
  final List<GroupedAtom> groupedAtoms;
  final List<String> sourceMailIds;
  final List<String> topSenders;

  const DayBucket({
    required this.dayLabel,
    required this.dayStartUnix,
    required this.dayEndUnix,
    required this.mailCountTotal,
    required this.mailCountShown,
    required this.summary150,
    required this.namedAtoms,
    required this.groupedAtoms,
    required this.sourceMailIds,
    required this.topSenders,
  });

  factory DayBucket.fromJson(Map<String, dynamic> j) => DayBucket(
        dayLabel: _asString(j['day_label']),
        dayStartUnix: _asInt(j['day_start_unix']),
        dayEndUnix: _asInt(j['day_end_unix']),
        mailCountTotal: _asInt(j['mail_count_total']),
        mailCountShown: _asInt(j['mail_count_shown']),
        summary150: _asString(j['summary_150']),
        namedAtoms:
            _asMapList(j['named_atoms']).map(NamedAtom.fromJson).toList(),
        groupedAtoms:
            _asMapList(j['grouped_atoms']).map(GroupedAtom.fromJson).toList(),
        sourceMailIds: _asStringList(j['source_mail_ids']),
        topSenders: _asStringList(j['top_senders']),
      );

  bool get truncated => mailCountTotal > mailCountShown;

  /// Header chip text — "20 of 47 today" / "Today" / etc.
  String get countLabel {
    if (truncated) return '$mailCountShown of $mailCountTotal';
    return '$mailCountTotal';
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
  final List<DayBucket> dayBuckets;
  final RecommendedAction? recommendedAction;

  const BriefingCard({
    required this.id,
    required this.category,
    required this.headline,
    required this.spokenLine,
    required this.body,
    required this.citedEmailIds,
    required this.diveInPrompts,
    required this.mood,
    this.dayBuckets = const [],
    this.recommendedAction,
  });

  factory BriefingCard.fromJson(Map<String, dynamic> j) {
    final category = BriefingCategory.fromJson(j['category']);
    return BriefingCard(
      id: _asString(j['id'], fallback: 'briefing-${category.wireName}'),
      category: category,
      headline: _asString(j['headline']),
      spokenLine: _asString(j['spoken_line']),
      body: _asString(j['body']),
      citedEmailIds: _asStringList(j['cited_email_ids']),
      diveInPrompts: _asStringList(j['dive_in_prompts']),
      mood: moodFromId(_asInt(j['mood'])),
      dayBuckets: _asMapList(j['day_buckets']).map(DayBucket.fromJson).toList(),
      recommendedAction: j['recommended_action'] is Map
          ? RecommendedAction.fromJson(
              (j['recommended_action'] as Map).cast<String, dynamic>())
          : null,
    );
  }

  /// The primary on-screen line for the card. Prefers the freshest
  /// bucket's `summary_150`; falls back to the legacy `body` when the
  /// pipeline did not emit buckets (e.g. degraded backend).
  String get screenLine {
    if (dayBuckets.isNotEmpty && dayBuckets.first.summary150.isNotEmpty) {
      return dayBuckets.first.summary150;
    }
    return body;
  }

  /// The sentence/paragraph the user hears through TTS. This is the most
  /// faithful card summary, so visual briefing surfaces should lead with it.
  String get primarySummary {
    final spoken = spokenLine.trim();
    if (spoken.isNotEmpty) return spoken;
    final screen = screenLine.trim();
    if (screen.isNotEmpty) return screen;
    return body.trim();
  }

  DayBucket? get newestBucket => dayBuckets.isEmpty ? null : dayBuckets.first;

  /// All local mail ids that can ground or open this card. Newer briefing
  /// payloads can carry ids in day buckets and action-plan citations even
  /// when the legacy top-level `cited_email_ids` field is empty.
  List<String> get evidenceEmailIds {
    final out = <String>[];
    void add(String? raw) {
      final id = raw?.trim();
      if (id == null || id.isEmpty || out.contains(id)) return;
      out.add(id);
    }

    for (final id in citedEmailIds) {
      add(id);
    }
    for (final id
        in recommendedAction?.actionPlan?.citations ?? const <String>[]) {
      add(id);
    }
    for (final bucket in dayBuckets) {
      for (final atom in bucket.namedAtoms) {
        add(atom.mailId);
      }
      for (final group in bucket.groupedAtoms) {
        for (final id in group.mailIds) {
          add(id);
        }
      }
      for (final id in bucket.sourceMailIds) {
        add(id);
      }
    }
    return List.unmodifiable(out);
  }
}

@immutable
class BriefingSet {
  final int generatedAtUnix;

  /// Unix seconds of the previous briefing the user saw, when known.
  /// Drives the "since 09:42" / "since yesterday" header.
  final int? previousBriefingUnix;
  final String spokenIntro;
  final List<BriefingCard> cards;

  const BriefingSet({
    required this.generatedAtUnix,
    required this.spokenIntro,
    required this.cards,
    this.previousBriefingUnix,
  });

  factory BriefingSet.fromJson(Map<String, dynamic> j) => BriefingSet(
        generatedAtUnix: _asInt(j['generated_at_unix']),
        previousBriefingUnix: _asNullableInt(j['previous_briefing_unix']),
        spokenIntro: _asString(j['spoken_intro']),
        cards: _asMapList(j['cards']).map(BriefingCard.fromJson).toList(),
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
        markdown: _asString(j['markdown']),
        version: _asInt(j['version'], fallback: 1),
        generatedAtUnix: _asInt(j['generated_at_unix']),
        emailsAnalyzed: _asInt(j['emails_analyzed']),
      );
}

String _asString(Object? value, {String fallback = ''}) {
  if (value == null) return fallback;
  if (value is String) return value;
  return value.toString();
}

String? _asNullableString(Object? value) => value is String ? value : null;

int _asInt(Object? value, {int fallback = 0}) {
  if (value is int) return value;
  if (value is num) return value.toInt();
  if (value is String) return int.tryParse(value) ?? fallback;
  return fallback;
}

int? _asNullableInt(Object? value) {
  if (value == null) return null;
  return _asInt(value);
}

List<String> _asStringList(Object? value) {
  final raw = value is List ? value : const <Object?>[];
  return raw.whereType<String>().toList(growable: false);
}

Map<String, dynamic> _asStringMap(Object? value) {
  if (value is Map<Object?, Object?>) return value.cast<String, dynamic>();
  return const <String, dynamic>{};
}

List<Map<String, dynamic>> _asMapList(Object? value) {
  final raw = value is List ? value : const <Object?>[];
  return raw
      .whereType<Map<Object?, Object?>>()
      .map((m) => m.cast<String, dynamic>())
      .toList(growable: false);
}
