// Offline keyword / intent classifier.
//
// First-pass classification before any cloud call is made. Works on a
// recognised transcript string. The interface is stable: a production
// BERT or on-device LLM (tflite_flutter / onnxruntime_flutter) can replace
// the keyword implementation without changing call sites — just swap
// [LocalClassifier.classify] for a model-based call that returns the same
// [LocalClassifyResult] shape.
//
// Confidence guide:
//   ≥ 0.75  → confident; router executes directly.
//   0.50-0.74 → marginal; router may show a confirmation chip.
//   < 0.50  → unclear; pipeline escalates to Groq + full NLP.
//
// Context-aware resolution: the [contextHint] parameter carries the current
// screen state (e.g. 'digest_open', 'compose_open') so "yes/no" utterances
// can be correctly routed.

import '../intent/intent_model.dart';

/// Threshold above which a result is considered safe to execute without
/// asking the user to confirm.
const _confidentThreshold = 0.75;

class LocalClassifier {
  /// Classify [transcript] into a [MezaIntent].
  ///
  /// [contextHint] is a dot-separated path of the current app state
  /// (e.g. 'shell.idle', 'digest.open'). Used to resolve ambiguous short
  /// utterances like "yes" or "no".
  LocalClassifyResult classify(
    String transcript, {
    String contextHint = '',
  }) {
    final t = transcript.toLowerCase().trim();
    if (t.isEmpty) return LocalClassifyResult.unclear();

    // ── Affirmative / negative — context-dependent ─────────────────────────
    if (contextHint.isNotEmpty) {
      if (_any(t, [
        'yes',
        'yeah',
        'yep',
        'sure',
        'ok',
        'okay',
        'go ahead',
        'do it',
        'sounds good'
      ])) {
        // Caller should resolve based on what was last offered.
        // Return with moderate confidence; router handles context.
        return LocalClassifyResult(
          ConversationIntent(transcript),
          0.60,
          contextSignal: ContextSignal.affirmative,
        );
      }
      if (_any(t, ['no', 'nope', 'cancel', 'never mind', "don't", 'skip'])) {
        return LocalClassifyResult(
          ConversationIntent(transcript),
          0.60,
          contextSignal: ContextSignal.negative,
        );
      }
    }

    // ── Sleep / stop ───────────────────────────────────────────────────────
    if (_any(t, [
      'sleep',
      'goodnight',
      'good night',
      'stop listening',
      'pause',
      'go to sleep',
      "that's all",
      "that's enough",
      'bye',
      'goodbye',
      'quiet',
      'shh',
      'shhh',
    ])) {
      return LocalClassifyResult(SleepIntent(), 0.96);
    }

    // ── News / digest ──────────────────────────────────────────────────────
    if (_any(t, [
      'news',
      'digest',
      'headlines',
      'briefing',
      'morning brief',
      "what's happening",
      'what happened',
      "what's in the news",
      'any news',
      'tell me the news',
      'latest',
      'top stories',
    ])) {
      return LocalClassifyResult(NewsDigestIntent(), 0.92);
    }

    // ── Mail / email ───────────────────────────────────────────────────────
    if (_any(t, [
      'mail',
      'email',
      'inbox',
      'messages',
      'any mail',
      'check mail',
      'check email',
      'what did i miss',
      'catch me up',
      'any emails',
      'new emails',
      'new messages',
      "what's in my inbox",
    ])) {
      return LocalClassifyResult(MailBriefingIntent(), 0.91);
    }

    // ── Search ─────────────────────────────────────────────────────────────
    final searchMatch = _extractAfter(t, [
      'search for ',
      'find ',
      'look up ',
      'lookup ',
      'search ',
      'show me ',
    ]);
    if (searchMatch != null && searchMatch.length > 2) {
      return LocalClassifyResult(
        SearchIntent(query: searchMatch.trim()),
        0.87,
      );
    }

    // ── Compose / message ──────────────────────────────────────────────────
    final composeMatch = _extractAfter(t, [
      'message to ',
      'message ',
      'text to ',
      'text ',
      'email to ',
      'write to ',
      'write ',
      'reply to ',
      'reach out to ',
      'send to ',
      'contact ',
      'draft to ',
    ]);
    if (composeMatch != null) {
      final name = _firstMeaningfulWord(composeMatch);
      return LocalClassifyResult(
        ComposeIntent(personName: name),
        name != null ? 0.84 : 0.62,
      );
    }

    // ── Greeting / pleasantry → conversation ──────────────────────────────
    if (_any(t, ['hi', 'hey', 'hello', 'how are you', "what's up", 'sup'])) {
      return LocalClassifyResult(ConversationIntent(transcript), 0.78);
    }

    // Unrecognised — let cloud STT + full pipeline decide.
    return LocalClassifyResult.unclear();
  }

  // ── Helpers ────────────────────────────────────────────────────────────────

  static bool _any(String text, List<String> patterns) =>
      patterns.any((p) => text.contains(p));

  /// Returns the text after the FIRST matching prefix, or null if none match.
  static String? _extractAfter(String text, List<String> prefixes) {
    for (final p in prefixes) {
      final idx = text.indexOf(p);
      if (idx >= 0) {
        final after = text.substring(idx + p.length);
        return after; // may be empty string — caller decides if useful
      }
    }
    return null;
  }

  static const _fillers = {
    'please',
    'the',
    'a',
    'an',
    'my',
    'to',
    'about',
    'some',
    'for',
  };

  /// First substantive word in [fragment] (skips common fillers).
  static String? _firstMeaningfulWord(String fragment) {
    final words = fragment
        .trim()
        .split(RegExp(r'\s+'))
        .where((w) => w.isNotEmpty)
        .toList();
    for (final w in words) {
      if (!_fillers.contains(w)) return w;
    }
    return null;
  }
}

// ── Result ────────────────────────────────────────────────────────────────────

/// Optional signal for context-sensitive utterances ("yes", "no").
enum ContextSignal { none, affirmative, negative }

class LocalClassifyResult {
  final MezaIntent? intent;
  final double confidence;
  final ContextSignal contextSignal;

  const LocalClassifyResult(
    this.intent,
    this.confidence, {
    this.contextSignal = ContextSignal.none,
  });

  factory LocalClassifyResult.unclear() => const LocalClassifyResult(null, 0.0);

  bool get isConfident => confidence >= _confidentThreshold;
  bool get isMarginal => confidence >= 0.50 && confidence < _confidentThreshold;
  bool get isUnclear => confidence < 0.50;
  bool get isAffirmative => contextSignal == ContextSignal.affirmative;
  bool get isNegative => contextSignal == ContextSignal.negative;
}
