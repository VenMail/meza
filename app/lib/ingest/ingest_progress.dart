import 'package:flutter/material.dart';

import '../design/tokens.dart';

/// Status tag for an ingest batch. Mirrors `IngestStatus` in
/// `core/proto/src/consent.rs` — the client never invents new values.
enum IngestBatchStatus {
  pending,
  running,
  succeeded,
  failed,
  cancelled,
  revoked,
}

/// One-row view of an active or recent ingest batch. Passed in from
/// the caller after a `GET /v1/ingest/batches/*` round-trip (M3+).
class IngestBatchView {
  const IngestBatchView({
    required this.batchId,
    required this.channel,
    required this.status,
    this.totalItems,
    this.processedItems = 0,
    this.startedAtUnix,
  });

  /// Opaque id; surfaced for diagnostics only.
  final String batchId;

  /// `'gmail'`, `'wa_export'`, `'photo_library'`.
  final String channel;

  final IngestBatchStatus status;

  /// `null` when upstream count is unknown — the UI shows an
  /// indeterminate bar for those.
  final int? totalItems;
  final int processedItems;
  final int? startedAtUnix;

  /// [0.0, 1.0] or null for indeterminate.
  double? get progress {
    final t = totalItems;
    if (t == null || t <= 0) return null;
    return (processedItems / t).clamp(0.0, 1.0);
  }
}

/// Privacy-preserving progress screen for M3 ingest. We surface
/// coarse state only — no "450 of 872 emails read." per the privacy
/// brief. Progress is a bar OR a pulse (indeterminate) + a short
/// status phrase.
class IngestProgressScreen extends StatelessWidget {
  const IngestProgressScreen({super.key, required this.batches});

  final List<IngestBatchView> batches;

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: MezaColors.surfaceVoid,
      appBar: AppBar(
        backgroundColor: MezaColors.surfaceVoid,
        elevation: 0,
        title: Text(
          'bringing things in',
          style:
              MezaTypography.titleLarge.copyWith(color: MezaColors.inkPrimary),
        ),
        iconTheme: const IconThemeData(color: MezaColors.inkMuted),
      ),
      body: batches.isEmpty
          ? _EmptyState()
          : ListView.separated(
              padding: const EdgeInsets.all(24),
              itemCount: batches.length,
              separatorBuilder: (_, __) => const SizedBox(height: 16),
              itemBuilder: (_, i) => _BatchRow(batch: batches[i]),
            ),
    );
  }
}

class _EmptyState extends StatelessWidget {
  @override
  Widget build(BuildContext context) {
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(32),
        child: Text(
          'nothing being brought in right now.\n'
          "you can connect a source in settings when you're ready.",
          textAlign: TextAlign.center,
          style: MezaTypography.bodyMedium.copyWith(
            color: MezaColors.inkMuted,
          ),
        ),
      ),
    );
  }
}

class _BatchRow extends StatelessWidget {
  const _BatchRow({required this.batch});
  final IngestBatchView batch;

  @override
  Widget build(BuildContext context) {
    final (title, tone) = _titleFor(batch);
    return Container(
      padding: const EdgeInsets.all(20),
      decoration: BoxDecoration(
        color: MezaColors.surfaceRaised,
        borderRadius: BorderRadius.circular(16),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            _channelLabel(batch.channel),
            style: MezaTypography.labelMedium.copyWith(
              color: MezaColors.inkSubtle,
            ),
          ),
          const SizedBox(height: 4),
          Text(
            title,
            style: MezaTypography.bodyMedium.copyWith(
              color: MezaColors.inkPrimary,
            ),
          ),
          const SizedBox(height: 12),
          _ProgressBar(progress: batch.progress, tone: tone),
        ],
      ),
    );
  }

  static String _channelLabel(String c) {
    return switch (c) {
      'gmail' => 'mail',
      'wa_export' => 'chats',
      'photo_library' => 'photos',
      _ => c,
    };
  }

  static (String, Color) _titleFor(IngestBatchView b) {
    return switch (b.status) {
      IngestBatchStatus.pending => (
          'getting ready.',
          MezaColors.accentStone,
        ),
      IngestBatchStatus.running => (
          'reading through quietly.',
          MezaColors.accentEmber,
        ),
      IngestBatchStatus.succeeded => (
          'all done.',
          MezaColors.accentEmerald,
        ),
      IngestBatchStatus.failed => (
          "that stalled — we'll try again later.",
          MezaColors.inkMuted,
        ),
      IngestBatchStatus.cancelled => (
          'put aside.',
          MezaColors.inkMuted,
        ),
      IngestBatchStatus.revoked => (
          "stopped — we'll remove what we brought in.",
          MezaColors.inkMuted,
        ),
    };
  }
}

class _ProgressBar extends StatelessWidget {
  const _ProgressBar({required this.progress, required this.tone});
  final double? progress;
  final Color tone;

  @override
  Widget build(BuildContext context) {
    if (progress == null) {
      return LinearProgressIndicator(
        backgroundColor: MezaColors.surfaceOverlay,
        valueColor: AlwaysStoppedAnimation<Color>(tone),
        minHeight: 4,
      );
    }
    return ClipRRect(
      borderRadius: BorderRadius.circular(2),
      child: LinearProgressIndicator(
        value: progress,
        backgroundColor: MezaColors.surfaceOverlay,
        valueColor: AlwaysStoppedAnimation<Color>(tone),
        minHeight: 4,
      ),
    );
  }
}
