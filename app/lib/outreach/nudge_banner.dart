import 'package:flutter/material.dart';

import '../api/dto.dart';
import '../design/tokens.dart';

/// Top-of-surface nudge banner. Rendered when the emergent scheduler
/// has surfaced a [NudgeCandidate]. Never blocks: tappable to act,
/// dismissible by swipe-away, silent by default.
///
/// Copy is emotion-framed server-side (see `core/relationships/src/
/// scheduler.rs`). This widget only renders — it does not compose copy.
/// See `docs/04-psychology.md`.
///
/// The banner is **never** sticky: once dismissed it fades out and
/// stays gone for 24h per the suppression window in ADR 0013.
class NudgeBanner extends StatelessWidget {
  const NudgeBanner({
    super.key,
    required this.nudge,
    required this.handle,
    required this.onDraft,
    required this.onDismiss,
  });

  /// The server-picked nudge. `copy` is one of the `NudgeCopy` variants
  /// from `mezaam-relationships`; `{handle}` is rendered client-side.
  final NudgeCandidate nudge;

  /// The local display handle for `nudge.personId`. The server never
  /// knows this — the client resolves it from its on-device address book.
  final String handle;

  /// User tapped the "yes" affordance — start an outreach draft.
  final VoidCallback onDraft;

  /// User dismissed the banner. Fires a suppress call server-side.
  final VoidCallback onDismiss;

  @override
  Widget build(BuildContext context) {
    final rendered = _render(nudge.copy, handle);
    return Dismissible(
      key: ValueKey<String>('nudge-${nudge.personId}'),
      direction: DismissDirection.horizontal,
      onDismissed: (_) => onDismiss(),
      background: Container(color: Colors.transparent),
      child: Material(
        color: MezaColors.surfaceRaised,
        borderRadius: BorderRadius.circular(16),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onDraft,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 20, vertical: 16),
            child: Row(
              children: [
                // A small ember dot — never louder than the Privacy Light.
                Container(
                  width: 6,
                  height: 6,
                  decoration: const BoxDecoration(
                    color: MezaColors.accentEmber,
                    shape: BoxShape.circle,
                  ),
                ),
                const SizedBox(width: 12),
                Expanded(
                  child: Text(
                    rendered,
                    style: MezaTypography.bodyMedium.copyWith(
                      color: MezaColors.inkPrimary,
                    ),
                  ),
                ),
                IconButton(
                  onPressed: onDismiss,
                  visualDensity: VisualDensity.compact,
                  icon: const Icon(Icons.close,
                      size: 18, color: MezaColors.inkMuted),
                  splashRadius: 20,
                  tooltip: 'not now',
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  /// Resolve the server-side copy variant + handle into user-facing text.
  /// Never cite days or metrics — asserted in tests.
  static String _render(String copy, String handle) {
    return switch (copy) {
      'thinking_of' => 'thinking of $handle?',
      'want_to_tell' => 'want to tell $handle something?',
      'on_my_mind_too' => "$handle's been on my mind too.",
      _ => 'want to say hi to $handle?',
    };
  }
}
