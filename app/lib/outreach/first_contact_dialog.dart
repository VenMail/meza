import 'package:flutter/material.dart';

import '../design/tokens.dart';

/// First-contact handshake — shown before the very first outbound
/// message to any person. Required by docs/05-privacy-security.md.
///
/// The user must explicitly confirm. The dialog surfaces what the
/// recipient will see on *their* side (a disclosure about Meza) and
/// offers a redaction-request path per the privacy policy.
class FirstContactDialog extends StatelessWidget {
  const FirstContactDialog({
    super.key,
    required this.handle,
    required this.onConfirm,
  });

  final String handle;
  final VoidCallback onConfirm;

  /// Show the dialog and await the user's decision. Returns `true` when
  /// the user confirms, `false` on cancel / scrim dismiss.
  static Future<bool> show(BuildContext context, String handle) async {
    final confirmed = await showDialog<bool>(
      context: context,
      barrierDismissible: true,
      builder: (ctx) => FirstContactDialog(
        handle: handle,
        onConfirm: () => Navigator.of(ctx).pop(true),
      ),
    );
    return confirmed ?? false;
  }

  @override
  Widget build(BuildContext context) {
    return Dialog(
      backgroundColor: MezaColors.surfaceRaised,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              'first message to $handle',
              style: MezaTypography.titleMedium.copyWith(
                color: MezaColors.inkPrimary,
              ),
            ),
            const SizedBox(height: 12),
            Text(
              "when your message reaches $handle, Meza will tell them i'm "
              'part of how you keep in touch — and give them a way to ask '
              'you to forget any memories about them.',
              style: MezaTypography.bodyMedium.copyWith(
                color: MezaColors.inkMuted,
              ),
            ),
            const SizedBox(height: 12),
            Text(
              'you can change your mind any time.',
              style: MezaTypography.bodySmall.copyWith(
                color: MezaColors.inkSubtle,
              ),
            ),
            const SizedBox(height: 24),
            Row(
              mainAxisAlignment: MainAxisAlignment.end,
              children: [
                TextButton(
                  onPressed: () => Navigator.of(context).pop(false),
                  child: Text(
                    'not yet',
                    style: MezaTypography.labelLarge.copyWith(
                      color: MezaColors.inkMuted,
                    ),
                  ),
                ),
                const SizedBox(width: 12),
                ElevatedButton(
                  onPressed: onConfirm,
                  style: ElevatedButton.styleFrom(
                    backgroundColor: MezaColors.accentEmerald,
                    foregroundColor: MezaColors.surfaceVoid,
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(12),
                    ),
                    padding: const EdgeInsets.symmetric(
                        horizontal: 20, vertical: 12),
                  ),
                  child: const Text('go ahead'),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}
