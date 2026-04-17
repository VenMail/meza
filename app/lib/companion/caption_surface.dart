import 'package:flutter/material.dart';

import '../design/tokens.dart';

/// Who is speaking a given caption. Drives the once-per-sentence weight
/// shift defined in the typography brief.
///
/// See docs/11-ui-ux-brief.md §7.
enum CaptionSpeaker { meza, user }

/// A single line of caption.
@immutable
class CaptionLine {
  final String text;
  final CaptionSpeaker speaker;

  const CaptionLine({required this.text, required this.speaker});
}

/// Caption surface — a11y floor for the voice loop (§15) and the only
/// sanctioned place to exercise the speaker weight-shift from the typography
/// system. Meza's line renders one weight *softer*; user captions render one
/// weight *firmer*. Shift applies once per sentence, not per word.
///
/// Intentionally minimal: two lines max, no avatars, no timestamps. The
/// companion view owns this; Memory Wander has its own serif treatment.
class CaptionSurface extends StatelessWidget {
  /// Null or empty = render nothing (silence is a visible state, §3 #2).
  final List<CaptionLine>? lines;

  const CaptionSurface({super.key, this.lines});

  @override
  Widget build(BuildContext context) {
    final items = lines ?? const [];
    if (items.isEmpty) return const SizedBox.shrink();

    // Keep to the last two lines so the surface never competes with the orb.
    final shown = items.length <= 2 ? items : items.sublist(items.length - 2);

    return ConstrainedBox(
      constraints: const BoxConstraints(maxWidth: 520),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          for (final line in shown)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 4),
              child: Text(
                line.text,
                style: line.speaker == CaptionSpeaker.meza
                    ? MezaTypography.mezaSpeaking(color: MezaColors.inkPrimary)
                    : MezaTypography.userCaption(color: MezaColors.inkMuted),
                maxLines: 3,
                overflow: TextOverflow.ellipsis,
              ),
            ),
        ],
      ),
    );
  }
}
