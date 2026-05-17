import 'package:flutter/material.dart';

import '../design/tokens.dart';

/// A single memory entry on the timeline. Plaintext only exists here
/// because the client has already decrypted it locally — the server
/// never saw this string. See `docs/05-privacy-security.md`.
class TimelineMemory {
  const TimelineMemory({
    required this.id,
    required this.bodyPlaintext,
    required this.capturedAtUnix,
    this.personHandle,
    this.labels = const <String>[],
  });

  final String id;
  final String bodyPlaintext;
  final int capturedAtUnix;
  final String? personHandle;
  final List<String> labels;
}

/// Memory timeline — Fraunces serif, SOFT axis for warmth. Reads top-down
/// newest-first. Per `docs/11-ui-ux-brief.md` §7 + §8, memory content
/// uses the serif with a soft weight axis; UI chrome stays sans.
class MemoryTimeline extends StatelessWidget {
  const MemoryTimeline({
    super.key,
    required this.memories,
    this.onTap,
    this.scrollController,
  });

  final List<TimelineMemory> memories;
  final void Function(TimelineMemory)? onTap;
  final ScrollController? scrollController;

  @override
  Widget build(BuildContext context) {
    if (memories.isEmpty) {
      return Center(
        child: Text(
          "we haven't saved any moments yet.",
          textAlign: TextAlign.center,
          style: MezaTypography.bodyMedium.copyWith(
            color: MezaColors.inkMuted,
          ),
        ),
      );
    }
    final sorted = [...memories]
      ..sort((a, b) => b.capturedAtUnix.compareTo(a.capturedAtUnix));
    return ListView.separated(
      controller: scrollController,
      padding: const EdgeInsets.symmetric(horizontal: 24, vertical: 16),
      itemCount: sorted.length,
      separatorBuilder: (_, __) => const SizedBox(height: 24),
      itemBuilder: (context, i) => _TimelineEntry(
        memory: sorted[i],
        onTap: onTap == null ? null : () => onTap!(sorted[i]),
      ),
    );
  }
}

class _TimelineEntry extends StatelessWidget {
  const _TimelineEntry({required this.memory, this.onTap});

  final TimelineMemory memory;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    // Soft axis scales by recency: fresher memories lean sharp, older
    // memories lean soft. Psychology: old things take on a rounder feel.
    final ageDays = _ageDays(memory.capturedAtUnix);
    final soft = _softForAge(ageDays);

    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(12),
      child: Padding(
        padding: const EdgeInsets.all(4),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (memory.personHandle != null || memory.labels.isNotEmpty)
              Padding(
                padding: const EdgeInsets.only(bottom: 8),
                child: Wrap(
                  spacing: 8,
                  children: [
                    if (memory.personHandle != null)
                      _Chip(
                          label: memory.personHandle!,
                          color: MezaColors.accentEmber),
                    for (final l in memory.labels)
                      _Chip(label: l, color: MezaColors.inkMuted),
                  ],
                ),
              ),
            Text(
              memory.bodyPlaintext,
              style: MezaTypography.memoryContent(
                size: 20,
                soft: soft,
                color: MezaColors.inkPrimary,
              ),
            ),
            const SizedBox(height: 6),
            Text(
              _relative(ageDays),
              style: MezaTypography.labelSmall.copyWith(
                color: MezaColors.inkSubtle,
              ),
            ),
          ],
        ),
      ),
    );
  }

  static double _softForAge(double days) {
    // Day-one: sharp (0). Year-plus: near full soft (100).
    final t = (days / 365.0).clamp(0.0, 1.0);
    return t * 100.0;
  }

  static double _ageDays(int capturedAtUnix) {
    final nowSecs = DateTime.now().toUtc().millisecondsSinceEpoch ~/ 1000;
    return (nowSecs - capturedAtUnix) / 86400.0;
  }

  /// Phrase the age without citing a day count — "a while back",
  /// "earlier this month", etc. Never "N days ago" per the psychology
  /// brief.
  static String _relative(double days) {
    if (days < 1) return 'today';
    if (days < 2) return 'yesterday';
    if (days < 7) return 'earlier this week';
    if (days < 30) return 'earlier this month';
    if (days < 90) return 'a while back';
    if (days < 365) return 'some time ago';
    return 'a long time ago';
  }
}

class _Chip extends StatelessWidget {
  const _Chip({required this.label, required this.color});

  final String label;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
      decoration: BoxDecoration(
        color: color.withValues(alpha: 0.12),
        borderRadius: BorderRadius.circular(8),
      ),
      child: Text(
        label,
        style: MezaTypography.labelSmall.copyWith(color: color),
      ),
    );
  }
}
