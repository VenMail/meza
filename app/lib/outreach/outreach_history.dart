import 'package:flutter/material.dart';

import '../api/dto.dart';
import '../design/tokens.dart';

/// Read-only list of the user's outreach drafts + their final states.
///
/// Per the psychology brief (`docs/04-psychology.md`): no streak counter,
/// no "you sent N messages this month" anywhere. Just a quiet record.
///
/// The caller is responsible for resolving person-ids → display handles
/// and passing them in as `handleFor`. The server never knows handles.
class OutreachHistory extends StatelessWidget {
  const OutreachHistory({
    super.key,
    required this.drafts,
    required this.handleFor,
    this.onTapDraft,
  });

  final List<Draft> drafts;
  final String Function(String personId) handleFor;
  final void Function(Draft draft)? onTapDraft;

  @override
  Widget build(BuildContext context) {
    if (drafts.isEmpty) {
      return Center(
        child: Text(
          "nothing sent yet.\nthat's okay.",
          textAlign: TextAlign.center,
          style: MezaTypography.bodyMedium.copyWith(
            color: MezaColors.inkMuted,
          ),
        ),
      );
    }

    final sorted = [...drafts]
      ..sort((a, b) => b.createdAtUnix.compareTo(a.createdAtUnix));

    return ListView.separated(
      padding: const EdgeInsets.symmetric(vertical: 12),
      itemCount: sorted.length,
      separatorBuilder: (_, __) => const SizedBox(height: 8),
      itemBuilder: (context, i) => _HistoryTile(
        draft: sorted[i],
        handle: handleFor(sorted[i].personId),
        onTap: onTapDraft == null ? null : () => onTapDraft!(sorted[i]),
      ),
    );
  }
}

class _HistoryTile extends StatelessWidget {
  const _HistoryTile({
    required this.draft,
    required this.handle,
    this.onTap,
  });

  final Draft draft;
  final String handle;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final color = _statusColor(draft.status);
    final label = _statusLabel(draft.status);
    return Material(
      color: MezaColors.surfaceRaised,
      borderRadius: BorderRadius.circular(12),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.all(16),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Expanded(
                    child: Text(
                      'to $handle',
                      style: MezaTypography.titleSmall.copyWith(
                        color: MezaColors.inkPrimary,
                      ),
                    ),
                  ),
                  Container(
                    padding:
                        const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
                    decoration: BoxDecoration(
                      color: color.withValues(alpha: 0.15),
                      borderRadius: BorderRadius.circular(8),
                    ),
                    child: Text(
                      label,
                      style: MezaTypography.labelSmall.copyWith(color: color),
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 8),
              Text(
                draft.body,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                style: MezaTypography.bodySmall.copyWith(
                  color: MezaColors.inkMuted,
                ),
              ),
              if (draft.status == DraftStatus.failed &&
                  draft.error != null) ...[
                const SizedBox(height: 6),
                Text(
                  'it didn\'t go through — we can try again when you\'re ready.',
                  style: MezaTypography.labelSmall.copyWith(
                    color: MezaColors.inkSubtle,
                  ),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}

Color _statusColor(DraftStatus s) {
  return switch (s) {
    DraftStatus.pendingReview => MezaColors.accentEmber,
    DraftStatus.approved => MezaColors.accentEmber,
    DraftStatus.sent => MezaColors.accentEmerald,
    DraftStatus.discarded => MezaColors.inkMuted,
    DraftStatus.failed => MezaColors.inkMuted,
  };
}

String _statusLabel(DraftStatus s) {
  return switch (s) {
    DraftStatus.pendingReview => 'draft',
    DraftStatus.approved => 'ready',
    DraftStatus.sent => 'sent',
    DraftStatus.discarded => 'put aside',
    DraftStatus.failed => 'stalled',
  };
}
