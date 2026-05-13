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

  static BriefingCategory fromJson(String s) => switch (s) {
        'personal' => BriefingCategory.personal,
        'career' => BriefingCategory.career,
        'news_interests' => BriefingCategory.newsInterests,
        // Backwards compatibility with old category names
        'news' => BriefingCategory.newsInterests,
        'relationships' => BriefingCategory.personal,
        _ => BriefingCategory.personal,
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

  static ReasonTier fromJson(String? s) => switch (s) {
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

  static RecommendedActionKind fromJson(String? s) => switch (s) {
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

  static RecommendedConfidence fromJson(String? s) => switch (s) {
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
        kind: RecommendedActionKind.fromJson(j['kind'] as String?),
        verbLabel: (j['verb_label'] as String?) ?? '',
        bodyDraft: j['body_draft'] as String?,
        rationale: (j['rationale'] as String?) ?? '',
        confidence: RecommendedConfidence.fromJson(j['confidence'] as String?),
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
        id: (j['id'] as String?) ?? '',
        type: (j['type'] as String?) ?? '',
        risk: (j['risk'] as String?) ?? 'medium',
        confidence: RecommendedConfidence.fromJson(j['confidence'] as String?),
        requiresApproval: (j['requires_approval'] as bool?) ?? true,
        recipients: ((j['recipients'] as List?) ?? const <Object?>[])
            .whereType<String>()
            .toList(growable: false),
        draft: j['draft'] as String?,
        providerOps: ((j['provider_ops'] as List?) ?? const <Object?>[])
            .whereType<Map<Object?, Object?>>()
            .map((m) => ProviderOpPlan.fromJson(m.cast<String, dynamic>()))
            .toList(growable: false),
        citations: ((j['citations'] as List?) ?? const <Object?>[])
            .whereType<String>()
            .toList(growable: false),
        reasoningSummary: (j['reasoning_summary'] as String?) ?? '',
        undoPlan: j['undo_plan'] is Map
            ? UndoPlan.fromJson((j['undo_plan'] as Map).cast<String, dynamic>())
            : null,
        expiresAtUnix: (j['expires_at_unix'] as num?)?.toInt(),
        feedbackState: (j['feedback_state'] as String?) ?? 'unreviewed',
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
        provider: (j['provider'] as String?) ?? '',
        op: (j['op'] as String?) ?? '',
        payload: j['payload'] is Map
            ? (j['payload'] as Map).cast<String, dynamic>()
            : const <String, dynamic>{},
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
        description: (j['description'] as String?) ?? '',
      );
}

/// Sender geography tag from the Received-chain GeoIP decode.
@immutable
class GeoTag {
  final String? country; // ISO-3166-1 alpha-2
  final String? city;

  const GeoTag({this.country, this.city});

  factory GeoTag.fromJson(Map<String, dynamic> j) => GeoTag(
        country: j['country'] as String?,
        city: j['city'] as String?,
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
        contact: (j['contact'] as String?) ?? '',
        atom: (j['atom'] as String?) ?? '',
        mailId: (j['mail_id'] as String?) ?? '',
        reasonTier: ReasonTier.fromJson(j['reason_tier'] as String?),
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
        label: (j['label'] as String?) ?? '',
        count: (j['count'] as int?) ?? 0,
        names: (j['names'] as List?)?.cast<String>(),
        geo: j['geo'] is Map<String, dynamic>
            ? GeoTag.fromJson(j['geo'] as Map<String, dynamic>)
            : null,
        mailIds: ((j['mail_ids'] as List?) ?? const []).cast<String>(),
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
        dayLabel: (j['day_label'] as String?) ?? '',
        dayStartUnix: (j['day_start_unix'] as int?) ?? 0,
        dayEndUnix: (j['day_end_unix'] as int?) ?? 0,
        mailCountTotal: (j['mail_count_total'] as int?) ?? 0,
        mailCountShown: (j['mail_count_shown'] as int?) ?? 0,
        summary150: (j['summary_150'] as String?) ?? '',
        namedAtoms: ((j['named_atoms'] as List?) ?? const [])
            .cast<Map<String, dynamic>>()
            .map(NamedAtom.fromJson)
            .toList(),
        groupedAtoms: ((j['grouped_atoms'] as List?) ?? const [])
            .cast<Map<String, dynamic>>()
            .map(GroupedAtom.fromJson)
            .toList(),
        sourceMailIds:
            ((j['source_mail_ids'] as List?) ?? const []).cast<String>(),
        topSenders: ((j['top_senders'] as List?) ?? const []).cast<String>(),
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

  factory BriefingCard.fromJson(Map<String, dynamic> j) => BriefingCard(
        id: j['id'] as String,
        category: BriefingCategory.fromJson(j['category'] as String),
        headline: j['headline'] as String,
        spokenLine: j['spoken_line'] as String,
        body: j['body'] as String,
        citedEmailIds:
            ((j['cited_email_ids'] as List?) ?? const []).cast<String>(),
        diveInPrompts:
            ((j['dive_in_prompts'] as List?) ?? const []).cast<String>(),
        mood: moodFromId(j['mood'] as int? ?? 0),
        dayBuckets: ((j['day_buckets'] as List?) ?? const [])
            .cast<Map<String, dynamic>>()
            .map(DayBucket.fromJson)
            .toList(),
        recommendedAction: j['recommended_action'] != null
            ? RecommendedAction.fromJson(
                j['recommended_action'] as Map<String, dynamic>)
            : null,
      );

  /// The primary on-screen line for the card. Prefers the freshest
  /// bucket's `summary_150`; falls back to the legacy `body` when the
  /// pipeline did not emit buckets (e.g. degraded backend).
  String get screenLine {
    if (dayBuckets.isNotEmpty && dayBuckets.first.summary150.isNotEmpty) {
      return dayBuckets.first.summary150;
    }
    return body;
  }

  DayBucket? get newestBucket => dayBuckets.isEmpty ? null : dayBuckets.first;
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
        generatedAtUnix: j['generated_at_unix'] as int? ?? 0,
        previousBriefingUnix: j['previous_briefing_unix'] as int?,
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
