import 'package:flutter/material.dart';
import '../design/tokens.dart';

/// The Privacy Light — user-centric presence indicator.
///
/// Shows meaning, not metrics. Apple-style: surface what users feel.
///
/// Green  = "Just between us."
/// Amber  = "I asked for a hand with that."
/// Stone  = "Resting."
///
/// See docs/11-ui-ux-brief.md §10.
class PrivacyLight extends StatelessWidget {
  final PrivacyLightState state;
  final VoidCallback? onTap;

  const PrivacyLight({
    super.key,
    required this.state,
    this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      onTap: onTap,
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          // The dot
          AnimatedContainer(
            duration: const Duration(milliseconds: 300),
            width: 8,
            height: 8,
            decoration: BoxDecoration(
              color: state.color,
              shape: BoxShape.circle,
              boxShadow: [
                BoxShadow(
                  color: state.color.withOpacity(0.4),
                  blurRadius: 4,
                  spreadRadius: 1,
                ),
              ],
            ),
          ),
          const SizedBox(width: 8),
          // The phrase
          Text(
            state.phrase,
            style: MezaTypography.labelMedium.copyWith(
              color: MezaColors.inkMuted,
            ),
          ),
        ],
      ),
    );
  }
}

/// Privacy detail sheet — reveals one sentence in Meza's voice.
class PrivacyDetail extends StatelessWidget {
  final PrivacyLightState state;

  const PrivacyDetail({
    super.key,
    required this.state,
  });

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.all(24),
      decoration: BoxDecoration(
        color: MezaColors.surfaceRaised,
        borderRadius: const BorderRadius.vertical(top: Radius.circular(16)),
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Container(
                width: 8,
                height: 8,
                decoration: BoxDecoration(
                  color: state.color,
                  shape: BoxShape.circle,
                ),
              ),
              const SizedBox(width: 12),
              Text(
                state.phrase,
                style: MezaTypography.titleMedium.copyWith(
                  color: MezaColors.inkPrimary,
                ),
              ),
            ],
          ),
          if (state.detail != null) ...[
            const SizedBox(height: 16),
            Text(
              state.detail!,
              style: MezaTypography.bodyMedium.copyWith(
                color: MezaColors.inkMuted,
              ),
            ),
          ],
          const SizedBox(height: 24),
          Align(
            alignment: Alignment.centerRight,
            child: TextButton(
              onPressed: () => Navigator.pop(context),
              child: Text(
                'Okay',
                style: MezaTypography.labelLarge.copyWith(
                  color: MezaColors.accentEmerald,
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}
