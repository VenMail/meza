import 'package:flutter/material.dart';

import '../design/tokens.dart';

/// The "I was just thinking about you" surface for a resurfacing pick.
///
/// Design posture from `docs/11-ui-ux-brief.md`:
///   * Fraunces serif, SOFT axis high — it's a memory moment.
///   * No day count, no "N days ago" — only a warm "some time back".
///   * One dismiss + one "tell me more" path. No dopamine-grab buttons.
///
/// The server decides *whether* to surface; this widget decides *how*.
class ResurfaceCard extends StatelessWidget {
  const ResurfaceCard({
    super.key,
    required this.memoryPlaintext,
    required this.onDismiss,
    required this.onLinger,
    this.handle,
  });

  /// Decrypted memory text. Never crosses the wire in plaintext —
  /// client has the key.
  final String memoryPlaintext;

  /// Display handle if the memory is person-scoped. Client-local.
  final String? handle;

  /// User tapped "not right now". Parent dismisses.
  final VoidCallback onDismiss;

  /// User wants to sit with the memory — open a reflection turn.
  final VoidCallback onLinger;

  @override
  Widget build(BuildContext context) {
    final leadIn = handle == null
        ? 'i was just thinking about this.'
        : 'i was just thinking about $handle.';

    return Container(
      margin: const EdgeInsets.all(24),
      padding: const EdgeInsets.all(24),
      decoration: BoxDecoration(
        color: MezaColors.surfaceRaised,
        borderRadius: BorderRadius.circular(20),
        border: Border.all(
          color: MezaColors.accentEmber.withValues(alpha: 0.3),
          width: 1,
        ),
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            leadIn,
            style: MezaTypography.bodyMedium.copyWith(
              color: MezaColors.accentEmber,
              fontStyle: FontStyle.italic,
            ),
          ),
          const SizedBox(height: 16),
          Text(
            memoryPlaintext,
            style: MezaTypography.memoryContent(
              size: 22,
              soft: MezaTypography.frauncesVerySoft,
              color: MezaColors.inkPrimary,
            ),
          ),
          const SizedBox(height: 24),
          Row(
            children: [
              TextButton(
                onPressed: onDismiss,
                child: Text(
                  'not right now',
                  style: MezaTypography.labelLarge.copyWith(
                    color: MezaColors.inkMuted,
                  ),
                ),
              ),
              const Spacer(),
              TextButton(
                onPressed: onLinger,
                child: Text(
                  'stay with it',
                  style: MezaTypography.labelLarge.copyWith(
                    color: MezaColors.accentEmerald,
                  ),
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }
}
