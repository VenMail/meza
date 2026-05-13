// Classic mail view — email-client-style list of the user's inbox.
//
// Reads from the offline-first [MailStore] so the list renders instantly
// even when the device is offline. A date-range picker + label chips
// live in the header; tapping the "Summarise unread" pill calls the
// range-scoped briefings endpoint on the gateway and hands the result
// back via [onSummarise] so the parent surface can show a briefing
// overlay without losing the list underneath.
//
// Reply / compose delegates to the existing DraftComposer; this view is
// deliberately read-first to avoid duplicating send logic.

import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../api/providers.dart';
import '../design/palette.dart';
import '../design/typography.dart';
import '../mail/mail_store.dart';

typedef SummariseRangeCallback = Future<void> Function({
  required DateTime from,
  required DateTime to,
  required List<String> labels,
});

class ClassicMailView extends ConsumerStatefulWidget {
  const ClassicMailView({super.key, required this.onSummarise});

  final SummariseRangeCallback onSummarise;

  @override
  ConsumerState<ClassicMailView> createState() => _ClassicMailViewState();
}

class _ClassicMailViewState extends ConsumerState<ClassicMailView> {
  DateTimeRange _range = DateTimeRange(
    start: DateTime.now().subtract(const Duration(days: 7)),
    end: DateTime.now(),
  );
  final Set<String> _labels = {'inbox'};
  bool _summarising = false;

  @override
  Widget build(BuildContext context) {
    final storeAsync = ref.watch(mailStoreProvider);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _Header(
          range: _range,
          labels: _labels,
          summarising: _summarising,
          onPickRange: _pickRange,
          onToggleLabel: _toggleLabel,
          onSummarise: _summarise,
        ),
        const SizedBox(height: 8),
        Expanded(
          child: storeAsync.when(
            loading: () => const Center(
              child: CircularProgressIndicator(strokeWidth: 2),
            ),
            error: (e, _) => _EmptyState(message: 'Mail unavailable: $e'),
            data: (store) => _MailList(store: store, range: _range),
          ),
        ),
      ],
    );
  }

  Future<void> _pickRange() async {
    final picked = await showDateRangePicker(
      context: context,
      firstDate: DateTime.now().subtract(const Duration(days: 365)),
      lastDate: DateTime.now(),
      initialDateRange: _range,
    );
    if (picked != null) setState(() => _range = picked);
  }

  void _toggleLabel(String label) {
    setState(() {
      if (_labels.contains(label)) {
        _labels.remove(label);
      } else {
        _labels.add(label);
      }
    });
  }

  Future<void> _summarise() async {
    if (_summarising) return;
    setState(() => _summarising = true);
    try {
      await widget.onSummarise(
        from: _range.start,
        to: _range.end,
        labels: _labels.toList(),
      );
    } finally {
      if (mounted) setState(() => _summarising = false);
    }
  }
}

class _Header extends StatelessWidget {
  const _Header({
    required this.range,
    required this.labels,
    required this.summarising,
    required this.onPickRange,
    required this.onToggleLabel,
    required this.onSummarise,
  });

  final DateTimeRange range;
  final Set<String> labels;
  final bool summarising;
  final VoidCallback onPickRange;
  final void Function(String) onToggleLabel;
  final VoidCallback onSummarise;

  static const _labels = ['inbox', 'important', 'newsletters', 'promotions'];

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 12, 16, 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Expanded(
                child: GestureDetector(
                  onTap: onPickRange,
                  child: Text(
                    _formatRange(range),
                    style: MezaTypography.labelSmall.copyWith(
                      color: MezaColors.inkMuted,
                    ),
                  ),
                ),
              ),
              _SummariseButton(
                onTap: summarising ? null : onSummarise,
                loading: summarising,
              ),
            ],
          ),
          const SizedBox(height: 10),
          SizedBox(
            height: 32,
            child: ListView.separated(
              scrollDirection: Axis.horizontal,
              itemCount: _labels.length,
              separatorBuilder: (_, __) => const SizedBox(width: 6),
              itemBuilder: (context, i) {
                final l = _labels[i];
                final selected = labels.contains(l);
                return _LabelChip(
                  label: l,
                  selected: selected,
                  onTap: () => onToggleLabel(l),
                );
              },
            ),
          ),
        ],
      ),
    );
  }

  static String _formatRange(DateTimeRange r) {
    String f(DateTime d) => '${d.month}/${d.day}';
    return '${f(r.start)} – ${f(r.end)}';
  }
}

class _LabelChip extends StatelessWidget {
  const _LabelChip({
    required this.label,
    required this.selected,
    required this.onTap,
  });

  final String label;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return InkWell(
      borderRadius: BorderRadius.circular(999),
      onTap: onTap,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
        decoration: BoxDecoration(
          color: selected
              ? MezaColors.accentEmber.withValues(alpha: 0.18)
              : MezaColors.surfaceOverlay,
          borderRadius: BorderRadius.circular(999),
          border: Border.all(
            color: MezaColors.inkSubtle.withValues(alpha: 0.2),
            width: 0.5,
          ),
        ),
        child: Text(
          label,
          style: MezaTypography.labelSmall.copyWith(
            color: selected ? MezaColors.inkPrimary : MezaColors.inkMuted,
            fontWeight: selected ? FontWeight.w600 : FontWeight.w500,
          ),
        ),
      ),
    );
  }
}

class _SummariseButton extends StatelessWidget {
  const _SummariseButton({required this.onTap, required this.loading});

  final VoidCallback? onTap;
  final bool loading;

  @override
  Widget build(BuildContext context) {
    return InkWell(
      borderRadius: BorderRadius.circular(999),
      onTap: onTap,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
        decoration: BoxDecoration(
          color: MezaColors.accentEmber.withValues(alpha: 0.2),
          borderRadius: BorderRadius.circular(999),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            if (loading)
              const SizedBox(
                width: 12,
                height: 12,
                child: CircularProgressIndicator(strokeWidth: 1.5),
              )
            else
              const Icon(Icons.auto_awesome,
                  size: 14, color: MezaColors.accentEmber),
            const SizedBox(width: 6),
            Text(
              'Summarise unread',
              style: MezaTypography.labelSmall.copyWith(
                color: MezaColors.accentEmber,
                fontWeight: FontWeight.w600,
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _MailList extends ConsumerStatefulWidget {
  const _MailList({required this.store, required this.range});

  final MailStore store;
  final DateTimeRange range;

  @override
  ConsumerState<_MailList> createState() => _MailListState();
}

class _MailListState extends ConsumerState<_MailList> {
  late Future<List<MessageEnvelope>> _future;

  @override
  void initState() {
    super.initState();
    _future = _load();
  }

  void _refresh() {
    setState(() {
      _future = _load();
    });
  }

  @override
  Widget build(BuildContext context) {
    return FutureBuilder<List<MessageEnvelope>>(
      future: _future,
      builder: (context, snap) {
        if (snap.connectionState == ConnectionState.waiting) {
          return const Center(child: CircularProgressIndicator(strokeWidth: 2));
        }
        final rows = snap.data ?? const <MessageEnvelope>[];
        if (rows.isEmpty) {
          return const _EmptyState(
            message:
                'No messages in range.\nSync your account to pull inbox locally.',
          );
        }
        return RefreshIndicator(
          onRefresh: () async => _refresh(),
          child: ListView.separated(
            padding: const EdgeInsets.symmetric(vertical: 6),
            itemCount: rows.length,
            separatorBuilder: (_, __) => Divider(
              height: 1,
              thickness: 0.5,
              color: MezaColors.inkSubtle.withValues(alpha: 0.12),
            ),
            itemBuilder: (context, i) => _MailRow(
              msg: rows[i],
              onChanged: _refresh,
            ),
          ),
        );
      },
    );
  }

  Future<List<MessageEnvelope>> _load() async {
    final accounts = await widget.store.listAccounts();
    if (accounts.isEmpty) return const [];
    final fromMs = widget.range.start.millisecondsSinceEpoch;
    final toMs =
        widget.range.end.add(const Duration(days: 1)).millisecondsSinceEpoch;
    // Page through each account in chunks of 500 so a wide date window
    // can still surface every message — the classic view used to cap
    // at 200 + in-memory filter, which silently dropped the tail.
    const pageSize = 500;
    const maxTotalMessages = 1000; // Hard cap to prevent OOM for heavy users
    final all = <MessageEnvelope>[];
    for (final a in accounts) {
      var offset = 0;
      while (true) {
        final page = await widget.store.listInboxByAccountInRange(
          a.id,
          fromMs: fromMs,
          toMs: toMs,
          limit: pageSize,
          offset: offset,
        );
        all.addAll(page);
        // Hard stop: prevent unbounded memory growth for heavy users
        if (all.length >= maxTotalMessages) {
          all.length = maxTotalMessages; // Truncate to cap
          break;
        }
        if (page.length < pageSize) break;
        offset += pageSize;
        // Safety stop — a single date window with >5k mails is
        // essentially "you should be using the briefing", not a list.
        if (offset >= 5000) break;
      }
      if (all.length >= maxTotalMessages) break;
    }
    all.sort((a, b) => b.sentAtMs.compareTo(a.sentAtMs));
    return all;
  }
}

class _MailRow extends ConsumerWidget {
  const _MailRow({required this.msg, this.onChanged});

  final MessageEnvelope msg;
  final VoidCallback? onChanged;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    return Dismissible(
      key: ValueKey('mail_${msg.id}'),
      direction: DismissDirection.horizontal,
      background: Container(
        color: MezaColors.accentEmber.withValues(alpha: 0.15),
        alignment: Alignment.centerLeft,
        padding: const EdgeInsets.only(left: 20),
        child: Row(
          children: [
            Icon(
              msg.unread ? Icons.mark_email_read : Icons.mark_email_unread,
              color: MezaColors.accentEmber,
            ),
            const SizedBox(width: 8),
            Text(
              msg.unread ? 'Mark read' : 'Mark unread',
              style: MezaTypography.labelMedium.copyWith(
                color: MezaColors.accentEmber,
                fontWeight: FontWeight.w600,
              ),
            ),
          ],
        ),
      ),
      secondaryBackground: Container(
        color: MezaColors.accentEmber.withValues(alpha: 0.15),
        alignment: Alignment.centerRight,
        padding: const EdgeInsets.only(right: 20),
        child: Row(
          mainAxisAlignment: MainAxisAlignment.end,
          children: [
            Text(
              'Archive',
              style: MezaTypography.labelMedium.copyWith(
                color: MezaColors.accentEmber,
                fontWeight: FontWeight.w600,
              ),
            ),
            const SizedBox(width: 8),
            const Icon(Icons.archive_outlined, color: MezaColors.accentEmber),
          ],
        ),
      ),
      confirmDismiss: (direction) async {
        final storeAsync = ref.read(mailStoreProvider);
        final store = storeAsync.asData?.value;
        if (store == null) return false;

        final nowMs = DateTime.now().millisecondsSinceEpoch;
        final messenger = ScaffoldMessenger.of(context);

        try {
          if (direction == DismissDirection.startToEnd) {
            // Mark read/unread
            await store.markRead(
              messageId: msg.id,
              read: msg.unread,
              nowMs: nowMs,
            );
            messenger.showSnackBar(
              SnackBar(
                content: Text(
                    msg.unread ? 'Mark read queued' : 'Mark unread queued'),
                duration: const Duration(seconds: 2),
              ),
            );
          } else {
            // Archive
            await store.archive(
              messageId: msg.id,
              nowMs: nowMs,
            );
            messenger.showSnackBar(
              SnackBar(
                content: const Text('Archive queued'),
                duration: const Duration(seconds: 2),
                action: SnackBarAction(
                  label: 'Undo',
                  onPressed: () async {
                    await store.undoArchive(messageId: msg.id);
                    onChanged?.call();
                  },
                ),
              ),
            );
          }
          onChanged?.call();
          return true;
        } catch (e) {
          messenger.showSnackBar(
            SnackBar(
              content: Text('Failed: $e'),
              duration: const Duration(seconds: 2),
            ),
          );
          return false;
        }
      },
      child: Padding(
        padding: const EdgeInsets.fromLTRB(16, 12, 16, 12),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Container(
              width: 8,
              height: 8,
              margin: const EdgeInsets.only(top: 8, right: 10),
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                color: msg.unread ? MezaColors.accentEmber : Colors.transparent,
              ),
            ),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    msg.fromAddress,
                    style: MezaTypography.labelSmall.copyWith(
                      color: MezaColors.inkMuted,
                    ),
                  ),
                  const SizedBox(height: 2),
                  Text(
                    msg.subject.isEmpty ? '(no subject)' : msg.subject,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: MezaTypography.bodyLarge.copyWith(
                      color: MezaColors.inkPrimary,
                      fontWeight:
                          msg.unread ? FontWeight.w600 : FontWeight.w500,
                    ),
                  ),
                  if (msg.bodyPreview.isNotEmpty) ...[
                    const SizedBox(height: 2),
                    Text(
                      msg.bodyPreview,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: MezaTypography.bodyLarge.copyWith(
                        color: MezaColors.inkMuted,
                        height: 1.35,
                      ),
                    ),
                  ],
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _EmptyState extends StatelessWidget {
  const _EmptyState({required this.message});
  final String message;

  @override
  Widget build(BuildContext context) {
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(32),
        child: Text(
          message,
          textAlign: TextAlign.center,
          style: MezaTypography.bodyLarge.copyWith(color: MezaColors.inkMuted),
        ),
      ),
    );
  }
}
