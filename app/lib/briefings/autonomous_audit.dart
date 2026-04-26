// AutonomousAuditChip + AutonomousAuditView — surfaces what Mezaam did
// without the user clicking. Two pieces:
//
//   * Chip: "Mezaam · 3 actions today". Compact, hairline. Tap reveals
//     the audit list. Hidden when zero actions in the surface window.
//   * List view: every executed action with kind, target mail (when
//     known), executed-at timestamp, and a one-tap Undo when the
//     `undoable_until` window is still open.
//
// All data is fetched once and held in memory; the host wires the
// `onLoad` / `onUndo` callbacks to the gateway. The widget never
// blocks the briefing surface — empty state collapses to height 0.

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../design/palette.dart';
import '../design/typography.dart';

@immutable
class AutonomousActionEntry {
  final String id;
  /// One of `label_intent`, `archive_cold_bulk`, `auto_unsubscribe_dismissed`.
  final String kind;
  final String? mailId;
  final DateTime executedAt;
  final DateTime undoableUntil;
  final String summary;     // human-readable, prepared by the host

  const AutonomousActionEntry({
    required this.id,
    required this.kind,
    this.mailId,
    required this.executedAt,
    required this.undoableUntil,
    required this.summary,
  });

  bool get canUndo => DateTime.now().isBefore(undoableUntil);
}

class AutonomousAuditChip extends StatelessWidget {
  const AutonomousAuditChip({
    super.key,
    required this.count,
    required this.onTap,
  });

  final int count;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    if (count <= 0) return const SizedBox.shrink();
    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onTap: () {
        HapticFeedback.selectionClick();
        onTap();
      },
      child: Container(
        margin: const EdgeInsets.symmetric(horizontal: 20, vertical: 8),
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
        decoration: BoxDecoration(
          color: MezaColors.surfaceRaised,
          borderRadius: BorderRadius.circular(999),
          border: Border.all(
            color: MezaColors.inkSubtle.withOpacity(0.18),
            width: 0.5,
          ),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Container(
              width: 6,
              height: 6,
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                color: MezaColors.accentEmerald.withOpacity(0.85),
              ),
            ),
            const SizedBox(width: 10),
            Text(
              count == 1
                  ? 'Mezaam took 1 action'
                  : 'Mezaam took $count actions',
              style: MezaTypography.labelMedium.copyWith(
                color: MezaColors.inkPrimary,
                fontWeight: FontWeight.w600,
              ),
            ),
            const SizedBox(width: 8),
            Icon(Icons.chevron_right, size: 16, color: MezaColors.inkMuted),
          ],
        ),
      ),
    );
  }
}

class AutonomousAuditView extends StatelessWidget {
  const AutonomousAuditView({
    super.key,
    required this.entries,
    required this.onUndo,
  });

  final List<AutonomousActionEntry> entries;
  final Future<void> Function(AutonomousActionEntry) onUndo;

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: MezaColors.surfaceVoid,
      appBar: AppBar(
        backgroundColor: MezaColors.surfaceVoid,
        elevation: 0,
        iconTheme: IconThemeData(color: MezaColors.inkPrimary),
        title: Text(
          'autonomous actions',
          style: MezaTypography.titleSmall.copyWith(
            color: MezaColors.inkPrimary,
            fontWeight: FontWeight.w600,
            letterSpacing: 0.2,
          ),
        ),
      ),
      body: entries.isEmpty
          ? _empty()
          : ListView.separated(
              padding: const EdgeInsets.fromLTRB(20, 12, 20, 24),
              itemCount: entries.length,
              separatorBuilder: (_, __) => Container(
                height: 0.5,
                color: MezaColors.inkSubtle.withOpacity(0.14),
                margin: const EdgeInsets.symmetric(vertical: 14),
              ),
              itemBuilder: (context, i) => _AuditRow(
                entry: entries[i],
                onUndo: onUndo,
              ),
            ),
    );
  }

  Widget _empty() => Center(
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 32),
          child: Text(
            'Mezaam has not taken any autonomous actions yet. Toggle them on '
            'in settings if you want it to label, archive, or unsubscribe '
            "without asking each time.",
            textAlign: TextAlign.center,
            style: MezaTypography.bodyMedium.copyWith(
              color: MezaColors.inkMuted,
              height: 1.5,
            ),
          ),
        ),
      );
}

class _AuditRow extends StatefulWidget {
  const _AuditRow({required this.entry, required this.onUndo});
  final AutonomousActionEntry entry;
  final Future<void> Function(AutonomousActionEntry) onUndo;

  @override
  State<_AuditRow> createState() => _AuditRowState();
}

class _AuditRowState extends State<_AuditRow> {
  bool _undoing = false;
  bool _undone = false;

  Future<void> _undo() async {
    HapticFeedback.mediumImpact();
    setState(() => _undoing = true);
    try {
      await widget.onUndo(widget.entry);
      if (mounted) setState(() => _undone = true);
    } finally {
      if (mounted) setState(() => _undoing = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final e = widget.entry;
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Container(
          width: 6,
          height: 6,
          margin: const EdgeInsets.only(top: 6),
          decoration: BoxDecoration(
            shape: BoxShape.circle,
            color: _kindColor(e.kind),
          ),
        ),
        const SizedBox(width: 12),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                e.summary,
                style: MezaTypography.bodyMedium.copyWith(
                  color: MezaColors.inkPrimary,
                  height: 1.45,
                ),
              ),
              const SizedBox(height: 4),
              Text(
                _relative(e.executedAt),
                style: MezaTypography.labelSmall.copyWith(
                  color: MezaColors.inkSubtle,
                  letterSpacing: 0.3,
                ),
              ),
            ],
          ),
        ),
        if (!_undone && e.canUndo)
          Padding(
            padding: const EdgeInsets.only(left: 12),
            child: TextButton(
              onPressed: _undoing ? null : _undo,
              style: TextButton.styleFrom(
                padding: const EdgeInsets.symmetric(horizontal: 10),
                minimumSize: const Size(0, 32),
              ),
              child: _undoing
                  ? const SizedBox(
                      width: 14,
                      height: 14,
                      child: CircularProgressIndicator(strokeWidth: 1.6),
                    )
                  : Text(
                      'Undo',
                      style: MezaTypography.labelMedium.copyWith(
                        color: MezaColors.accentEmber,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
            ),
          ),
        if (_undone)
          Padding(
            padding: const EdgeInsets.only(left: 12, top: 2),
            child: Text(
              'Undone',
              style: MezaTypography.labelSmall.copyWith(
                color: MezaColors.inkMuted,
                fontWeight: FontWeight.w500,
              ),
            ),
          ),
      ],
    );
  }

  Color _kindColor(String kind) {
    switch (kind) {
      case 'label_intent':              return MezaColors.accentStone;
      case 'archive_cold_bulk':         return MezaColors.accentEmerald.withOpacity(0.85);
      case 'auto_unsubscribe_dismissed':return MezaColors.accentEmber.withOpacity(0.85);
      default:                          return MezaColors.inkSubtle.withOpacity(0.55);
    }
  }

  String _relative(DateTime t) {
    final d = DateTime.now().difference(t);
    if (d.inMinutes < 1)  return 'just now';
    if (d.inMinutes < 60) return '${d.inMinutes} m ago';
    if (d.inHours < 24)   return '${d.inHours} h ago';
    return '${d.inDays} d ago';
  }
}
