// SyncBanner — slim status strip pinned to the top of the briefing
// surfaces. Communicates exactly three states with no ambiguity:
//
//   * Online + fresh (≤ 5 min since last sync)  → hidden.
//   * Online but stale (> 5 min)                → muted "Last synced 12 m ago".
//   * Offline                                   → ember-tinted "Offline · cached".
//
// Apple-grade discipline:
//   * 28pt height, hairline 1pt rule below.
//   * No icons. Color + word do all the work.
//   * Animated cross-fade between states (240 ms easeOutCubic).
//   * Tap → invokes optional `onRefresh` for explicit retry.

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../design/palette.dart';
import '../design/typography.dart';

@immutable
class SyncStatus {
  final bool online;
  final DateTime? lastSyncedAt;
  final String? lastError;

  const SyncStatus({
    required this.online,
    this.lastSyncedAt,
    this.lastError,
  });

  bool get hasFreshSync {
    final t = lastSyncedAt;
    if (t == null) return false;
    return DateTime.now().difference(t).inMinutes < 5;
  }
}

class SyncBanner extends StatelessWidget {
  const SyncBanner({
    super.key,
    required this.status,
    this.onRefresh,
  });

  final SyncStatus status;
  final VoidCallback? onRefresh;

  @override
  Widget build(BuildContext context) {
    final visible = !status.online || !status.hasFreshSync;
    return AnimatedSize(
      duration: const Duration(milliseconds: 240),
      curve: Curves.easeOutCubic,
      alignment: Alignment.topCenter,
      child: visible
          ? _buildVisible(context)
          : const SizedBox(width: double.infinity, height: 0),
    );
  }

  Widget _buildVisible(BuildContext context) {
    final offline = !status.online;
    final accent = offline
        ? MezaColors.accentEmber.withOpacity(0.85)
        : MezaColors.inkSubtle.withOpacity(0.65);
    final label = offline
        ? 'Offline · reading cached mail'
        : 'Last synced ${_relative(status.lastSyncedAt)}';

    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onTap: onRefresh == null
          ? null
          : () {
              HapticFeedback.selectionClick();
              onRefresh!();
            },
      child: Container(
        height: 28,
        width: double.infinity,
        padding: const EdgeInsets.symmetric(horizontal: 20),
        decoration: BoxDecoration(
          color: MezaColors.surfaceVoid,
          border: Border(
            bottom: BorderSide(
              color: MezaColors.inkSubtle.withOpacity(0.18),
              width: 0.5,
            ),
          ),
        ),
        child: Row(
          children: [
            Container(
              width: 6,
              height: 6,
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                color: accent,
              ),
            ),
            const SizedBox(width: 10),
            Expanded(
              child: Text(
                label,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: MezaTypography.labelSmall.copyWith(
                  color: offline ? MezaColors.inkPrimary : MezaColors.inkMuted,
                  fontWeight: FontWeight.w500,
                  letterSpacing: 0.3,
                ),
              ),
            ),
            if (onRefresh != null)
              Text(
                offline ? 'Retry' : 'Refresh',
                style: MezaTypography.labelSmall.copyWith(
                  color: MezaColors.accentEmber,
                  fontWeight: FontWeight.w600,
                  letterSpacing: 0.4,
                ),
              ),
          ],
        ),
      ),
    );
  }

  String _relative(DateTime? t) {
    if (t == null) return 'never';
    final d = DateTime.now().difference(t);
    if (d.inMinutes < 1) return 'just now';
    if (d.inMinutes < 60) return '${d.inMinutes} m ago';
    if (d.inHours < 24) return '${d.inHours} h ago';
    return '${d.inDays} d ago';
  }
}
