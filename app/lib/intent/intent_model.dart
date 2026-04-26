// Mezaam intent hierarchy — the shared vocabulary between the STT pipeline,
// local classifier, and intent router.
//
// All intents are sealed so exhaustive switches are enforced by the Dart
// analyser. Each intent carries only the minimum fields needed for routing;
// anything that requires app-state lookup (e.g. resolving a personName to a
// personId) happens inside the IntentRouter, not here.
//
// Adding a new intent: extend this file + add a case to LocalClassifier +
// add a handler in IntentRouter. The pipeline is deliberately thin.

/// Top-level sealed base.
sealed class MezaIntent {
  const MezaIntent();
}

// ── Informational ─────────────────────────────────────────────────────────────

/// Fetch and narrate today's news digest. Cached for [NewsDigestIntent.ttl].
class NewsDigestIntent extends MezaIntent {
  /// How long a cached digest stays fresh (15 min).
  static const ttl = Duration(minutes: 15);
}

/// Pull the last unread emails and narrate a summary.
class MailBriefingIntent extends MezaIntent {
  /// Maximum number of messages to surface.
  final int maxMessages;
  MailBriefingIntent({this.maxMessages = 5});
}

// ── Action ────────────────────────────────────────────────────────────────────

/// Draft or send a message to [personName].
class ComposeIntent extends MezaIntent {
  /// Display name or keyword from speech (e.g. "mum", "Alice").
  /// Null when no name was recognised — the router will prompt for one.
  final String? personName;

  /// Optional pre-populated body (spoken: "tell him I'll be late").
  final String? suggestedBody;

  const ComposeIntent({this.personName, this.suggestedBody});
}

/// Search the user's mail / memories for [query].
class SearchIntent extends MezaIntent {
  final String query;
  const SearchIntent({required this.query});
}

/// Stop listening; mute / sleep the companion.
class SleepIntent extends MezaIntent {}

/// Run a skill from the skills framework (discover opportunities, send
/// WhatsApp DM, help apply for a job, ...). [skillId] is the stable
/// dotted id registered on the server; [input] is the JSON-compatible
/// payload matching that skill's manifest input schema.
class SkillInvocationIntent extends MezaIntent {
  final String skillId;
  final Map<String, dynamic> input;
  final String? spoken;
  const SkillInvocationIntent({
    required this.skillId,
    this.input = const {},
    this.spoken,
  });
}

// ── Conversation fall-through ─────────────────────────────────────────────────

/// Plain conversational turn — sent verbatim to /v1/turn.
class ConversationIntent extends MezaIntent {
  final String text;
  const ConversationIntent(this.text);
}

// ── Disambiguation ────────────────────────────────────────────────────────────

/// Multiple plausible intents — the router will present them as labelled
/// choices and wait for the user to pick one (voice or tap).
class AmbiguousIntent extends MezaIntent {
  final List<MezaIntent> candidates;
  final String transcript;
  const AmbiguousIntent({required this.candidates, required this.transcript});
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Human-readable label shown in the choice chip or narrated by Meza when
/// presenting an [AmbiguousIntent] to the user.
String intentLabel(MezaIntent intent) {
  return switch (intent) {
    NewsDigestIntent()     => 'news digest',
    MailBriefingIntent()   => 'check mail',
    ComposeIntent(:final personName) =>
        personName != null ? 'message $personName' : 'compose message',
    SearchIntent(:final query) => 'search for "$query"',
    SleepIntent()          => 'go to sleep',
    SkillInvocationIntent(:final skillId) => 'run $skillId',
    ConversationIntent()   => 'chat with Meza',
    AmbiguousIntent()      => '…',
  };
}
