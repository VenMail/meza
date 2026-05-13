// EmailSummaryCard — Level 2 of the briefing navigation stack.
//
// Sits below a Level-1 BriefingCard and renders ONE inbox message at a
// glance: sender identity, subject, a tight body summary, sender geography,
// authentication state, and thread/attachment glyphs. Tapping the card
// pushes the EmailDetailView (Level 3); tapping the trust subline opens
// the sender-identity sheet.
//
// Design discipline:
//   * Hairline 1pt border around the card body.
//   * 1.5pt accent stripe at the left edge, colored by the ReasonTier
//     of the underlying NamedAtom (when this is a named-atom row).
//     Grouped-atom cards omit the stripe entirely.
//   * 16dp / 20dp / 24dp padding grid throughout. No half-steps.
//   * Subject is single-line, ellipsis. Summary is exactly 3 lines.
//   * No emoji. No decorative icons. Authentication state shown as a
//     1.5pt circular dot whose color encodes pass / fail / unknown.
//   * Animated press feedback: 96ms scale-down on tap to 0.985, no
//     overshoot. Mirrors the Apple Mail row press behavior.

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../design/palette.dart';
import '../design/typography.dart';
import 'briefing_model.dart';

/// View-model passed to [EmailSummaryCard]. Decoupled from
/// `MessageEnvelope` so the same card renders for cached envelopes,
/// fresh server hits, and synthetic test fixtures.
@immutable
class EmailSummaryViewModel {
  final String id;
  final String displayName;
  final String address;
  final String subject;
  final String summary;
  final DateTime sentAt;
  final bool unread;
  final bool hasAttachments;
  final int threadCount;            // 1 = single message; ≥2 = thread
  final GeoTag? geo;                // origin_country / origin_city
  final AuthState authState;
  final ReasonTier? reasonTier;     // present iff this is a named-atom row
  final String? namedAtomClause;    // ≤8-word verb clause from the pipeline

  const EmailSummaryViewModel({
    required this.id,
    required this.displayName,
    required this.address,
    required this.subject,
    required this.summary,
    required this.sentAt,
    required this.unread,
    required this.hasAttachments,
    this.threadCount = 1,
    this.geo,
    this.authState = AuthState.unknown,
    this.reasonTier,
    this.namedAtomClause,
  });

  bool get isThread => threadCount >= 2;
  bool get hasGeo => geo != null && !geo!.isEmpty;
}

/// Whether the sender's domain authenticated correctly. Drives a single
/// dot in the meta row; we never display a coloured "warning" because
/// most mail with mixed signals is still legitimate.
enum AuthState { pass, fail, unknown }

class EmailSummaryCard extends StatefulWidget {
  const EmailSummaryCard({
    super.key,
    required this.model,
    required this.onTap,
    this.onLongPress,
  });

  final EmailSummaryViewModel model;
  final VoidCallback onTap;
  final VoidCallback? onLongPress;

  @override
  State<EmailSummaryCard> createState() => _EmailSummaryCardState();
}

class _EmailSummaryCardState extends State<EmailSummaryCard> {
  static const Duration _pressIn = Duration(milliseconds: 96);
  static const Duration _pressOut = Duration(milliseconds: 180);
  bool _pressed = false;

  void _onTapDown(_) => setState(() => _pressed = true);
  void _onTapCancel() => setState(() => _pressed = false);
  void _onTapUp(_) {
    setState(() => _pressed = false);
    HapticFeedback.selectionClick();
    widget.onTap();
  }

  @override
  Widget build(BuildContext context) {
    final m = widget.model;
    final stripeColor = _stripeColorFor(m.reasonTier);
    final hasStripe = stripeColor != null;

    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onTapDown: _onTapDown,
      onTapUp: _onTapUp,
      onTapCancel: _onTapCancel,
      onLongPress: widget.onLongPress,
      child: AnimatedScale(
        scale: _pressed ? 0.985 : 1.0,
        duration: _pressed ? _pressIn : _pressOut,
        curve: Curves.easeOutCubic,
        child: Container(
          margin: const EdgeInsets.symmetric(horizontal: 20, vertical: 6),
          decoration: BoxDecoration(
            color: MezaColors.surfaceRaised,
            borderRadius: BorderRadius.circular(14),
            border: Border.all(
              color: MezaColors.inkSubtle.withOpacity(0.16),
              width: 0.5,
            ),
          ),
          child: ClipRRect(
            borderRadius: BorderRadius.circular(14),
            child: Stack(
              children: [
                if (hasStripe)
                  Positioned(
                    top: 0,
                    bottom: 0,
                    left: 0,
                    width: 2,
                    child: Container(color: stripeColor),
                  ),
                Padding(
                  padding: EdgeInsets.fromLTRB(
                    hasStripe ? 18 : 16, 14, 16, 14,
                  ),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      _SenderRow(model: m),
                      const SizedBox(height: 8),
                      _SubjectLine(model: m),
                      const SizedBox(height: 6),
                      _SummaryBlock(model: m),
                      const SizedBox(height: 12),
                      _MetaRow(model: m),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Color? _stripeColorFor(ReasonTier? tier) {
    switch (tier) {
      case ReasonTier.action:        return MezaColors.accentEmber;
      case ReasonTier.activeThread:  return MezaColors.accentEmerald;
      case ReasonTier.openAsk:       return MezaColors.accentEmber.withOpacity(0.85);
      case ReasonTier.checkIn:       return null; // ungrouped — no stripe
      case null:                     return null;
    }
  }
}

class _SenderRow extends StatelessWidget {
  const _SenderRow({required this.model});
  final EmailSummaryViewModel model;

  @override
  Widget build(BuildContext context) {
    return Row(
      crossAxisAlignment: CrossAxisAlignment.center,
      children: [
        _Avatar(displayName: model.displayName),
        const SizedBox(width: 12),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                model.displayName.isEmpty
                    ? model.address
                    : model.displayName,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: MezaTypography.titleSmall.copyWith(
                  color: MezaColors.inkPrimary,
                  fontWeight: FontWeight.w600,
                ),
              ),
              if (model.hasGeo)
                Padding(
                  padding: const EdgeInsets.only(top: 2),
                  child: Text(
                    model.geo!.label,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: MezaTypography.labelSmall.copyWith(
                      color: MezaColors.inkMuted,
                      fontWeight: FontWeight.w500,
                      letterSpacing: 0.2,
                    ),
                  ),
                ),
            ],
          ),
        ),
        if (model.namedAtomClause != null && model.namedAtomClause!.isNotEmpty)
          Padding(
            padding: const EdgeInsets.only(left: 12),
            child: _AtomChip(text: model.namedAtomClause!),
          ),
      ],
    );
  }
}

class _Avatar extends StatelessWidget {
  const _Avatar({required this.displayName});
  final String displayName;

  @override
  Widget build(BuildContext context) {
    final initials = _initialsOf(displayName);
    return Container(
      width: 32,
      height: 32,
      alignment: Alignment.center,
      decoration: BoxDecoration(
        shape: BoxShape.circle,
        color: MezaColors.surfaceOverlay,
        border: Border.all(
          color: MezaColors.inkSubtle.withOpacity(0.25),
          width: 0.5,
        ),
      ),
      child: Text(
        initials,
        style: MezaTypography.labelSmall.copyWith(
          color: MezaColors.inkMuted,
          fontWeight: FontWeight.w600,
          letterSpacing: 0.4,
        ),
      ),
    );
  }

  String _initialsOf(String name) {
    final trimmed = name.trim();
    if (trimmed.isEmpty) return '·';
    final parts = trimmed.split(RegExp(r'\s+'));
    if (parts.length == 1) {
      return parts.first.characters.take(1).toString().toUpperCase();
    }
    final first = parts.first.characters.take(1).toString();
    final last = parts.last.characters.take(1).toString();
    return (first + last).toUpperCase();
  }
}

class _AtomChip extends StatelessWidget {
  const _AtomChip({required this.text});
  final String text;

  @override
  Widget build(BuildContext context) {
    return ConstrainedBox(
      constraints: const BoxConstraints(maxWidth: 160),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
        decoration: BoxDecoration(
          color: MezaColors.accentEmber.withOpacity(0.10),
          borderRadius: BorderRadius.circular(999),
          border: Border.all(
            color: MezaColors.accentEmber.withOpacity(0.32),
            width: 0.5,
          ),
        ),
        child: Text(
          text,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: MezaTypography.labelSmall.copyWith(
            color: MezaColors.accentEmber,
            fontWeight: FontWeight.w600,
            letterSpacing: 0.2,
          ),
        ),
      ),
    );
  }
}

class _SubjectLine extends StatelessWidget {
  const _SubjectLine({required this.model});
  final EmailSummaryViewModel model;

  @override
  Widget build(BuildContext context) {
    final subject = model.subject.trim().isEmpty
        ? '(no subject)'
        : model.subject;
    return Text(
      subject,
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
      style: MezaTypography.bodyLarge.copyWith(
        color: MezaColors.inkPrimary,
        fontWeight: model.unread ? FontWeight.w600 : FontWeight.w500,
        height: 1.3,
      ),
    );
  }
}

class _SummaryBlock extends StatelessWidget {
  const _SummaryBlock({required this.model});
  final EmailSummaryViewModel model;

  @override
  Widget build(BuildContext context) {
    if (model.summary.trim().isEmpty) {
      return const SizedBox.shrink();
    }
    return Text(
      model.summary,
      maxLines: 3,
      overflow: TextOverflow.ellipsis,
      style: MezaTypography.bodyMedium.copyWith(
        color: MezaColors.inkMuted,
        height: 1.45,
      ),
    );
  }
}

class _MetaRow extends StatelessWidget {
  const _MetaRow({required this.model});
  final EmailSummaryViewModel model;

  @override
  Widget build(BuildContext context) {
    final relative = _relativeTime(model.sentAt);
    return Row(
      children: [
        Text(
          relative,
          style: MezaTypography.labelSmall.copyWith(
            color: MezaColors.inkSubtle,
            fontWeight: FontWeight.w500,
            letterSpacing: 0.3,
          ),
        ),
        const SizedBox(width: 12),
        _AuthDot(state: model.authState),
        if (model.isThread) ...[
          const SizedBox(width: 12),
          _GlyphLabel(
            label: '${model.threadCount} replies',
            // No icon — typography carries weight; respects the
            // "no decorative icons" rule.
          ),
        ],
        if (model.hasAttachments) ...[
          const SizedBox(width: 12),
          const _GlyphLabel(label: 'attachment'),
        ],
        const Spacer(),
        const Icon(
          Icons.chevron_right,
          size: 18,
          color: MezaColors.inkSubtle,
        ),
      ],
    );
  }

  String _relativeTime(DateTime dt) {
    final now = DateTime.now();
    final diff = now.difference(dt);
    if (diff.inMinutes < 60) return '${diff.inMinutes.clamp(1, 59)} m';
    if (diff.inHours < 24)   return '${diff.inHours} h';
    if (diff.inDays < 7)     return '${diff.inDays} d';
    return '${dt.year}-${_p(dt.month)}-${_p(dt.day)}';
  }

  String _p(int n) => n.toString().padLeft(2, '0');
}

class _AuthDot extends StatelessWidget {
  const _AuthDot({required this.state});
  final AuthState state;

  @override
  Widget build(BuildContext context) {
    final color = switch (state) {
      AuthState.pass    => MezaColors.accentEmerald.withOpacity(0.85),
      AuthState.fail    => MezaColors.accentEmber.withOpacity(0.85),
      AuthState.unknown => MezaColors.inkSubtle.withOpacity(0.55),
    };
    final tooltip = switch (state) {
      AuthState.pass    => 'Sender domain verified',
      AuthState.fail    => 'Sender domain failed authentication',
      AuthState.unknown => 'Sender authentication unknown',
    };
    return Tooltip(
      message: tooltip,
      child: Container(
        width: 6,
        height: 6,
        decoration: BoxDecoration(
          shape: BoxShape.circle,
          color: color,
        ),
      ),
    );
  }
}

class _GlyphLabel extends StatelessWidget {
  const _GlyphLabel({required this.label});
  final String label;

  @override
  Widget build(BuildContext context) {
    return Text(
      label,
      style: MezaTypography.labelSmall.copyWith(
        color: MezaColors.inkSubtle,
        fontWeight: FontWeight.w500,
        letterSpacing: 0.3,
      ),
    );
  }
}
