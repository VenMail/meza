// RecommendedActionCard — sits beneath an EmailSummaryCard in Level 2
// when the recommendation engine has high-or-medium confidence in a
// suggested action.
//
// Each card is a contract:
//   1. State the verb in plain language ("Reply to George",
//      "Decline politely", "Decide on Susan's bridge").
//   2. Show the pre-drafted body inline, editable in place — no modal.
//   3. Three CTAs: Send (primary), Edit & send (secondary), Skip
//      (tertiary). Long-press Send commits silently with a 2-second
//      undo countdown to recover from misfires.
//   4. A "Why?" disclosure reveals the relationship / memory hook the
//      engine used. Auditability is non-negotiable.
//
// The card never sends mail itself. It calls the supplied callbacks
// and lets the host wire them to the outbound queue.

import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../design/palette.dart';
import '../design/typography.dart';

/// What kind of action the engine wants the user to take. The widget
/// uses this only to colour the verb line; behavior is opaque.
enum RecommendedActionKind {
  reply,
  replyAll,
  decline,
  acceptMeeting,
  proposeTime,
  archive,
  snooze,
  unsubscribe,
  forwardTo,
  markDone,
}

/// Confidence band — drives whether the body is rendered eagerly.
enum RecommendationConfidence { high, medium, low }

@immutable
class RecommendedAction {
  final RecommendedActionKind kind;
  final String verbLabel; // "Reply to George", "Snooze until Monday"
  final String? bodyDraft; // ≤3 sentences when [kind] needs prose
  final String rationale; // shown under "Why?"
  final RecommendationConfidence confidence;

  const RecommendedAction({
    required this.kind,
    required this.verbLabel,
    required this.rationale,
    this.bodyDraft,
    this.confidence = RecommendationConfidence.medium,
  });
}

class RecommendedActionCard extends StatefulWidget {
  const RecommendedActionCard({
    super.key,
    required this.action,
    required this.onSend,
    required this.onEdit,
    required this.onSkip,
    this.undoWindow = const Duration(seconds: 2),
  });

  final RecommendedAction action;

  /// Called when the user taps Send (after the optional undo window).
  /// `body` is the final text the user reviewed; it may differ from
  /// `action.bodyDraft` if they tapped Edit & send first.
  final Future<void> Function(String body) onSend;

  /// Called when the user taps Edit & send. The host opens its own
  /// composer; this widget collapses afterwards.
  final VoidCallback onEdit;

  /// Called when the user taps Skip. Lets the engine learn from misses.
  final VoidCallback onSkip;

  final Duration undoWindow;

  @override
  State<RecommendedActionCard> createState() => _RecommendedActionCardState();
}

class _RecommendedActionCardState extends State<RecommendedActionCard>
    with SingleTickerProviderStateMixin {
  bool _whyOpen = false;
  bool _committed = false;
  bool _sending = false;
  Timer? _undoTimer;

  late final TextEditingController _draftController =
      TextEditingController(text: widget.action.bodyDraft ?? '');

  @override
  void dispose() {
    _undoTimer?.cancel();
    _draftController.dispose();
    super.dispose();
  }

  Future<void> _commitSend({required bool silent}) async {
    if (_sending) return;
    HapticFeedback.mediumImpact();
    setState(() {
      _committed = true;
    });
    if (silent) {
      _undoTimer = Timer(widget.undoWindow, () async {
        if (!mounted) return;
        setState(() => _sending = true);
        try {
          await widget.onSend(_draftController.text);
        } finally {
          if (mounted) setState(() => _sending = false);
        }
      });
    } else {
      setState(() => _sending = true);
      try {
        await widget.onSend(_draftController.text);
      } finally {
        if (mounted) setState(() => _sending = false);
      }
    }
  }

  void _undo() {
    HapticFeedback.selectionClick();
    _undoTimer?.cancel();
    _undoTimer = null;
    setState(() {
      _committed = false;
    });
  }

  @override
  Widget build(BuildContext context) {
    final a = widget.action;
    return Container(
      margin: const EdgeInsets.fromLTRB(20, 4, 20, 12),
      padding: const EdgeInsets.fromLTRB(16, 14, 16, 14),
      decoration: BoxDecoration(
        color: MezaColors.surfaceOverlay.withOpacity(0.65),
        borderRadius: BorderRadius.circular(14),
        border: Border.all(
          color: MezaColors.accentEmber.withOpacity(0.28),
          width: 0.6,
        ),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          _verbRow(a),
          if (a.bodyDraft != null && a.bodyDraft!.isNotEmpty) ...[
            const SizedBox(height: 10),
            _draftField(),
          ],
          const SizedBox(height: 12),
          if (_committed) _undoCountdown() else _ctaRow(),
          const SizedBox(height: 8),
          _whyDisclosure(a),
        ],
      ),
    );
  }

  Widget _verbRow(RecommendedAction a) {
    final color = _verbColor(a.kind);
    return Row(
      children: [
        Container(
          width: 6,
          height: 6,
          decoration: BoxDecoration(
            shape: BoxShape.circle,
            color: color,
          ),
        ),
        const SizedBox(width: 10),
        Expanded(
          child: Text(
            a.verbLabel,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: MezaTypography.titleSmall.copyWith(
              color: MezaColors.inkPrimary,
              fontWeight: FontWeight.w600,
            ),
          ),
        ),
        if (a.confidence == RecommendationConfidence.high)
          const _ConfidencePip(label: 'high'),
      ],
    );
  }

  Widget _draftField() {
    return TextField(
      controller: _draftController,
      maxLines: 4,
      minLines: 2,
      enabled: !_committed && !_sending,
      style: MezaTypography.bodyMedium.copyWith(
        color: MezaColors.inkPrimary,
        height: 1.4,
      ),
      cursorColor: MezaColors.accentEmber,
      decoration: InputDecoration(
        contentPadding:
            const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
        filled: true,
        fillColor: MezaColors.surfaceVoid.withOpacity(0.7),
        border: OutlineInputBorder(
          borderRadius: BorderRadius.circular(10),
          borderSide: BorderSide(
            color: MezaColors.inkSubtle.withOpacity(0.18),
            width: 0.5,
          ),
        ),
        enabledBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(10),
          borderSide: BorderSide(
            color: MezaColors.inkSubtle.withOpacity(0.18),
            width: 0.5,
          ),
        ),
        focusedBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(10),
          borderSide: BorderSide(
            color: MezaColors.accentEmber.withOpacity(0.55),
            width: 0.8,
          ),
        ),
      ),
    );
  }

  Widget _ctaRow() {
    return Row(
      children: [
        _PrimaryButton(
          label: 'Send',
          onPressed: () => _commitSend(silent: true),
          loading: _sending,
        ),
        const SizedBox(width: 10),
        _SecondaryButton(
          label: 'Edit & send',
          onPressed: () {
            HapticFeedback.selectionClick();
            widget.onEdit();
          },
        ),
        const Spacer(),
        _TertiaryButton(
          label: 'Skip',
          onPressed: () {
            HapticFeedback.selectionClick();
            widget.onSkip();
          },
        ),
      ],
    );
  }

  Widget _undoCountdown() {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
      decoration: BoxDecoration(
        color: MezaColors.surfaceVoid.withOpacity(0.7),
        borderRadius: BorderRadius.circular(10),
      ),
      child: Row(
        children: [
          Container(
            width: 12,
            height: 12,
            decoration: BoxDecoration(
              shape: BoxShape.circle,
              color: MezaColors.accentEmerald.withOpacity(0.85),
            ),
          ),
          const SizedBox(width: 12),
          Expanded(
            child: Text(
              _sending
                  ? 'Sending…'
                  : 'Sending in ${widget.undoWindow.inSeconds} s',
              style: MezaTypography.labelMedium.copyWith(
                color: MezaColors.inkPrimary,
              ),
            ),
          ),
          if (!_sending)
            TextButton(
              onPressed: _undo,
              style: TextButton.styleFrom(
                padding: const EdgeInsets.symmetric(horizontal: 10),
                minimumSize: const Size(0, 32),
                foregroundColor: MezaColors.accentEmber,
              ),
              child: Text(
                'Undo',
                style: MezaTypography.labelMedium.copyWith(
                  color: MezaColors.accentEmber,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ),
        ],
      ),
    );
  }

  Widget _whyDisclosure(RecommendedAction a) {
    return Material(
      color: Colors.transparent,
      child: InkWell(
        onTap: () => setState(() => _whyOpen = !_whyOpen),
        borderRadius: BorderRadius.circular(6),
        child: Padding(
          padding: const EdgeInsets.symmetric(vertical: 6),
          child: Row(
            children: [
              Text(
                _whyOpen ? 'Why? ↑' : 'Why? ↓',
                style: MezaTypography.labelSmall.copyWith(
                  color: MezaColors.inkMuted,
                  fontWeight: FontWeight.w500,
                  letterSpacing: 0.4,
                ),
              ),
              const SizedBox(width: 8),
              if (_whyOpen)
                Expanded(
                  child: Text(
                    a.rationale,
                    style: MezaTypography.labelSmall.copyWith(
                      color: MezaColors.inkMuted,
                      height: 1.45,
                    ),
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }

  Color _verbColor(RecommendedActionKind kind) {
    switch (kind) {
      case RecommendedActionKind.reply:
      case RecommendedActionKind.replyAll:
      case RecommendedActionKind.acceptMeeting:
      case RecommendedActionKind.proposeTime:
        return MezaColors.accentEmber;
      case RecommendedActionKind.decline:
      case RecommendedActionKind.archive:
      case RecommendedActionKind.snooze:
      case RecommendedActionKind.unsubscribe:
      case RecommendedActionKind.forwardTo:
      case RecommendedActionKind.markDone:
        return MezaColors.accentStone;
    }
  }
}

class _PrimaryButton extends StatelessWidget {
  const _PrimaryButton({
    required this.label,
    required this.onPressed,
    this.loading = false,
  });
  final String label;
  final VoidCallback onPressed;
  final bool loading;

  @override
  Widget build(BuildContext context) {
    return ElevatedButton(
      onPressed: loading ? null : onPressed,
      style: ElevatedButton.styleFrom(
        backgroundColor: MezaColors.accentEmber,
        foregroundColor: MezaColors.surfaceVoid,
        elevation: 0,
        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 10),
        minimumSize: const Size(0, 36),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(10)),
        textStyle: MezaTypography.labelMedium.copyWith(
          fontWeight: FontWeight.w600,
        ),
      ),
      child: loading
          ? const SizedBox(
              width: 14,
              height: 14,
              child: CircularProgressIndicator(strokeWidth: 1.6),
            )
          : Text(label),
    );
  }
}

class _SecondaryButton extends StatelessWidget {
  const _SecondaryButton({required this.label, required this.onPressed});
  final String label;
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) {
    return OutlinedButton(
      onPressed: onPressed,
      style: OutlinedButton.styleFrom(
        foregroundColor: MezaColors.inkPrimary,
        side: BorderSide(
          color: MezaColors.inkSubtle.withOpacity(0.45),
          width: 0.5,
        ),
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
        minimumSize: const Size(0, 36),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(10)),
        textStyle: MezaTypography.labelMedium.copyWith(
          fontWeight: FontWeight.w500,
        ),
      ),
      child: Text(label),
    );
  }
}

class _TertiaryButton extends StatelessWidget {
  const _TertiaryButton({required this.label, required this.onPressed});
  final String label;
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) {
    return TextButton(
      onPressed: onPressed,
      style: TextButton.styleFrom(
        foregroundColor: MezaColors.inkMuted,
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
        minimumSize: const Size(0, 32),
      ),
      child: Text(
        label,
        style: MezaTypography.labelMedium.copyWith(
          color: MezaColors.inkMuted,
          fontWeight: FontWeight.w500,
        ),
      ),
    );
  }
}

class _ConfidencePip extends StatelessWidget {
  const _ConfidencePip({required this.label});
  final String label;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
      decoration: BoxDecoration(
        color: MezaColors.accentEmerald.withOpacity(0.16),
        borderRadius: BorderRadius.circular(4),
      ),
      child: Text(
        label,
        style: MezaTypography.labelSmall.copyWith(
          color: MezaColors.accentEmerald,
          fontWeight: FontWeight.w600,
          letterSpacing: 0.4,
        ),
      ),
    );
  }
}
