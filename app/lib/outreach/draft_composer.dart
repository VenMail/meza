import 'package:flutter/material.dart';

import '../api/dto.dart';
import '../design/tokens.dart';

/// Draft composer surface — the user's review step before a message
/// leaves the device.
///
/// Renders the server-drafted body in an editable field. The user MUST
/// approve explicitly (`Approve` button) before dispatch. Discard is a
/// one-tap escape. Privacy Light amber is shown during the composer
/// session per `docs/11-ui-ux-brief.md` — the parent surface flips the
/// Privacy Light, not this widget.
class DraftComposer extends StatefulWidget {
  const DraftComposer({
    super.key,
    required this.draft,
    required this.handle,
    required this.onApprove,
    required this.onDiscard,
  });

  final Draft draft;

  /// Display handle for `draft.personId`. Client-local.
  final String handle;

  /// Invoked with the (possibly edited) body text when the user confirms.
  /// Parent calls the gateway's `/v1/outreach/approve` then `/v1/outreach/dispatch`.
  final ValueChanged<String> onApprove;

  /// Invoked when the user discards. Parent calls `/v1/outreach/discard`.
  final VoidCallback onDiscard;

  @override
  State<DraftComposer> createState() => _DraftComposerState();
}

class _DraftComposerState extends State<DraftComposer> {
  late final TextEditingController _body;

  @override
  void initState() {
    super.initState();
    _body = TextEditingController(text: widget.draft.body)
      ..addListener(_onBodyChanged);
  }

  void _onBodyChanged() {
    if (mounted) setState(() {});
  }

  @override
  void dispose() {
    _body
      ..removeListener(_onBodyChanged)
      ..dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final firstContactBadge = widget.draft.firstContact
        ? _FirstContactBadge(handle: widget.handle)
        : null;

    return Container(
      padding: const EdgeInsets.all(24),
      decoration: const BoxDecoration(
        color: MezaColors.surfaceRaised,
        borderRadius: BorderRadius.vertical(top: Radius.circular(20)),
      ),
      child: SafeArea(
        top: false,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            // Header
            Row(
              children: [
                Text(
                  'for ${widget.handle}',
                  style: MezaTypography.titleMedium.copyWith(
                    color: MezaColors.inkPrimary,
                  ),
                ),
                const Spacer(),
                IconButton(
                  onPressed: widget.onDiscard,
                  visualDensity: VisualDensity.compact,
                  icon: const Icon(Icons.close, color: MezaColors.inkMuted),
                  tooltip: 'discard',
                ),
              ],
            ),
            if (firstContactBadge != null) ...[
              const SizedBox(height: 12),
              firstContactBadge,
            ],
            const SizedBox(height: 16),
            // Editable body — Fraunces, soft, because the message is a
            // memory-moment, not UI chrome.
            TextField(
              controller: _body,
              maxLines: 6,
              minLines: 3,
              style: MezaTypography.memoryContent(
                size: 18,
                soft: MezaTypography.frauncesSoft,
                color: MezaColors.inkPrimary,
              ),
              decoration: InputDecoration(
                filled: true,
                fillColor: MezaColors.surfaceOverlay,
                hintText: "what you'd like to say",
                hintStyle: MezaTypography.memoryContent(
                  size: 18,
                  soft: MezaTypography.frauncesSoft,
                  color: MezaColors.inkSubtle,
                ),
                contentPadding: const EdgeInsets.all(16),
                border: OutlineInputBorder(
                  borderSide: BorderSide.none,
                  borderRadius: BorderRadius.circular(12),
                ),
              ),
            ),
            const SizedBox(height: 20),
            // Actions
            Row(
              children: [
                TextButton(
                  onPressed: widget.onDiscard,
                  child: Text(
                    'not now',
                    style: MezaTypography.labelLarge.copyWith(
                      color: MezaColors.inkMuted,
                    ),
                  ),
                ),
                const Spacer(),
                ElevatedButton(
                  onPressed: _body.text.trim().isEmpty
                      ? null
                      : () => widget.onApprove(_body.text.trim()),
                  style: ElevatedButton.styleFrom(
                    backgroundColor: MezaColors.accentEmerald,
                    foregroundColor: MezaColors.surfaceVoid,
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(12),
                    ),
                    padding: const EdgeInsets.symmetric(
                        horizontal: 24, vertical: 14),
                  ),
                  child: const Text('send'),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _FirstContactBadge extends StatelessWidget {
  const _FirstContactBadge({required this.handle});

  final String handle;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
      decoration: BoxDecoration(
        color: MezaColors.accentEmber.withValues(alpha: 0.12),
        borderRadius: BorderRadius.circular(10),
      ),
      child: Row(
        children: [
          const Icon(Icons.info_outline,
              size: 16, color: MezaColors.accentEmber),
          const SizedBox(width: 8),
          Expanded(
            child: Text(
              'first message to $handle — we told them about Meza.',
              style: MezaTypography.labelMedium.copyWith(
                color: MezaColors.accentEmber,
              ),
            ),
          ),
        ],
      ),
    );
  }
}
