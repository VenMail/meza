import 'package:flutter/material.dart';

import '../design/tokens.dart';

/// The failure states we render warm copy for. No raw stack traces or
/// error codes ever reach the user — we map every transport/backend
/// failure into one of these kinds.
enum FailureBannerKind {
  /// No network reachable.
  offline,

  /// The gateway is reachable but responded with an error.
  serverHiccup,

  /// The user's quiz / recovery attempt hit the rate limit.
  rateLimited,

  /// A speech-to-text turn returned low confidence.
  sttUncertain,

  /// TTS couldn't speak — we fell back to captions.
  ttsFallback,
}

/// Dismissible error surface. Copy is emotion-framed per
/// `docs/04-psychology.md` + `docs/11-ui-ux-brief.md`: no "an error
/// occurred (500)", no stack, no "please retry".
class FailureBanner extends StatelessWidget {
  const FailureBanner({super.key, required this.kind, required this.onDismiss});

  final FailureBannerKind kind;
  final VoidCallback onDismiss;

  @override
  Widget build(BuildContext context) {
    final (line, accent) = _copyFor(kind);
    return Material(
      color: MezaColors.surfaceRaised,
      borderRadius: BorderRadius.circular(16),
      clipBehavior: Clip.antiAlias,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
        child: Row(
          children: [
            Container(
              width: 8,
              height: 8,
              decoration: BoxDecoration(color: accent, shape: BoxShape.circle),
            ),
            const SizedBox(width: 12),
            Expanded(
              child: Text(
                line,
                style: MezaTypography.bodyMedium.copyWith(
                  color: MezaColors.inkPrimary,
                ),
              ),
            ),
            IconButton(
              onPressed: onDismiss,
              icon: const Icon(Icons.close,
                  size: 18, color: MezaColors.inkMuted),
              tooltip: 'dismiss',
              splashRadius: 20,
            ),
          ],
        ),
      ),
    );
  }

  static (String, Color) _copyFor(FailureBannerKind k) {
    switch (k) {
      case FailureBannerKind.offline:
        return (
          "i can't reach anything right now. we can pick this up when we're back online.",
          MezaColors.accentStone,
        );
      case FailureBannerKind.serverHiccup:
        return (
          'something went sideways on my end. give me a minute and try again.',
          MezaColors.accentEmber,
        );
      case FailureBannerKind.rateLimited:
        return (
          "let's take a breath. we can try again in a bit.",
          MezaColors.accentEmber,
        );
      case FailureBannerKind.sttUncertain:
        return (
          "i didn't quite catch that. say it again?",
          MezaColors.accentEmber,
        );
      case FailureBannerKind.ttsFallback:
        return (
          "my voice is resting. i'll stay on screen for now.",
          MezaColors.accentStone,
        );
    }
  }
}
