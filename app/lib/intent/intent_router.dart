// Intent router — bridges the STT pipeline output to actual UI / backend
// actions. All routing happens inside the AppShell context so that sheets,
// snackbars, and TTS can fire without passing a context down through the
// companion pipeline.
//
// Usage:
//
//   final router = IntentRouter(
//     context: context,          // for sheets
//     speak: _meza.speak,        // TTS callback
//     onCompose: _openCompose,   // delegate for compose sheet
//     onDigest: _openDigest,     // etc.
//   );
//   router.dispatch(intent);
//
// Every [dispatch] call is fire-and-forget. The router marshals async
// actions internally; callers don't need to await it.

import 'package:flutter/material.dart';

import '../design/tokens.dart';
import 'intent_model.dart';

/// Callback that speaks a line via MezaTts and updates character state.
typedef SpeakCallback = Future<void> Function(String text);

/// Callback type for opening a bottom-sheet-style feature.
typedef FeatureCallback = void Function();

/// Callback type for compose — receives the optionally extracted person name.
typedef ComposeCallback = void Function(String? personName);

/// Callback type for search — receives the extracted query.
typedef SearchCallback = void Function(String query);

/// Callback type for a skill invocation — receives the full intent so
/// the handler can decide consent + UI flow.
typedef SkillInvocationCallback = void Function(SkillInvocationIntent intent);

class IntentRouter {
  const IntentRouter({
    required this.context,
    this.speak,
    this.onNewsDigest,
    this.onMailBriefing,
    this.onCompose,
    this.onSearch,
    this.onSleep,
    this.onInvokeSkill,
  });

  final BuildContext context;

  /// TTS callback — Meza will speak this text and animate to excited mood.
  final SpeakCallback? speak;

  /// Opens the news/digest deck.
  final FeatureCallback? onNewsDigest;

  /// Opens the mail briefing sheet.
  final FeatureCallback? onMailBriefing;

  /// Opens the compose / draft-message sheet.
  final ComposeCallback? onCompose;

  /// Opens the search results sheet.
  final SearchCallback? onSearch;

  /// Puts Meza to sleep / returns to ambient.
  final FeatureCallback? onSleep;

  /// Voice-invoked skill. The shell typically calls
  /// `GatewayClient.invokeSkill` and narrates progress via [speak].
  final SkillInvocationCallback? onInvokeSkill;

  // ── Public API ────────────────────────────────────────────────────

  void dispatch(MezaIntent intent) {
    switch (intent) {
      case ConversationIntent(text: final text):
        _dispatchConversation(text);
      case NewsDigestIntent():
        _dispatchNewsDigest();
      case MailBriefingIntent():
        _dispatchMailBriefing();
      case ComposeIntent(personName: final name):
        _dispatchCompose(name);
      case SearchIntent(query: final query):
        _dispatchSearch(query);
      case SleepIntent():
        _dispatchSleep();
      case SkillInvocationIntent():
        _dispatchSkill(intent);
      case AmbiguousIntent(candidates: final candidates, transcript: final t):
        _dispatchAmbiguous(candidates, t);
    }
  }

  void _dispatchSkill(SkillInvocationIntent intent) {
    if (onInvokeSkill != null) {
      onInvokeSkill!(intent);
      if (intent.spoken != null) speak?.call(intent.spoken!);
    } else {
      _speakFallback(
          'I tried to run ${intent.skillId}, but nothing is wired up yet.');
    }
  }

  // ── Handlers ──────────────────────────────────────────────────────

  void _dispatchConversation(String text) {
    // The turn result arrives asynchronously. We hand it off to the speak
    // callback (which drives TTS + excited mood). The companion view's STT
    // pipeline state already returned to idle, so the character is idle
    // while TTS fires.
    speak?.call(text);
  }

  void _dispatchNewsDigest() {
    if (onNewsDigest != null) {
      onNewsDigest!();
    } else {
      _speakFallback('Opening your news digest…');
    }
  }

  void _dispatchMailBriefing() {
    if (onMailBriefing != null) {
      onMailBriefing!();
    } else {
      _speakFallback('Checking your mail…');
    }
  }

  void _dispatchCompose(String? personName) {
    if (onCompose != null) {
      onCompose!(personName);
    } else {
      final who = personName != null ? ' to $personName' : '';
      _speakFallback('Alright, let me help you write a message$who.');
    }
  }

  void _dispatchSearch(String query) {
    if (onSearch != null) {
      onSearch!(query);
    } else {
      _speakFallback('Searching for "$query"…');
    }
  }

  void _dispatchSleep() {
    onSleep?.call();
  }

  void _dispatchAmbiguous(List<MezaIntent> candidates, String transcript) {
    if (!context.mounted) return;
    _showChoiceSheet(candidates, transcript);
  }

  void _speakFallback(String text) {
    speak?.call(text);
  }

  // ── Ambiguous choice sheet ────────────────────────────────────────

  void _showChoiceSheet(List<MezaIntent> candidates, String transcript) {
    showModalBottomSheet<void>(
      context: context,
      backgroundColor: MezaColors.surfaceVoid,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(20)),
      ),
      builder: (_) => _AmbiguousSheet(
        transcript: transcript,
        candidates: candidates,
        onSelect: (c) {
          Navigator.of(context).pop();
          dispatch(c); // recurse with the chosen intent
        },
      ),
    );
  }
}

// ── Ambiguous-choice bottom sheet ─────────────────────────────────────────────

class _AmbiguousSheet extends StatelessWidget {
  const _AmbiguousSheet({
    required this.transcript,
    required this.candidates,
    required this.onSelect,
  });

  final String transcript;
  final List<MezaIntent> candidates;
  final ValueChanged<MezaIntent> onSelect;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(20, 12, 20, 32),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          // Drag handle
          Center(
            child: Container(
              width: 36,
              height: 4,
              margin: const EdgeInsets.only(bottom: 16),
              decoration: BoxDecoration(
                color: MezaColors.inkMuted,
                borderRadius: BorderRadius.circular(2),
              ),
            ),
          ),

          Text(
            'Did you mean…',
            style: MezaTypography.labelLarge.copyWith(
              color: MezaColors.inkMuted,
            ),
          ),

          const SizedBox(height: 4),

          Text(
            '"$transcript"',
            style: MezaTypography.bodyLarge.copyWith(
              color: MezaColors.inkPrimary,
            ),
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
          ),

          const SizedBox(height: 16),

          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: candidates
                .map(
                  (c) => _ChoiceChip(
                    label: intentLabel(c),
                    onTap: () => onSelect(c),
                  ),
                )
                .toList(),
          ),
        ],
      ),
    );
  }
}

class _ChoiceChip extends StatelessWidget {
  const _ChoiceChip({required this.label, required this.onTap});
  final String label;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      onTap: onTap,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 10),
        decoration: BoxDecoration(
          color: MezaColors.surfaceRaised,
          borderRadius: BorderRadius.circular(20),
          border: Border.all(color: MezaColors.inkSubtle.withOpacity(0.3)),
        ),
        child: Text(
          label,
          style: MezaTypography.labelLarge.copyWith(
            color: MezaColors.inkPrimary,
          ),
        ),
      ),
    );
  }
}
