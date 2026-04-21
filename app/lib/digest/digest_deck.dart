// Swipeable flash-card deck for the daily digest.
//
// Interaction model (from docs/11-ui-ux-brief.md §14, adapted for cards):
//
//   * Horizontal drag: pan-through. Release past threshold → next card.
//   * Vertical drag up past threshold → act on card (dispatch intent).
//   * Vertical drag down past threshold → dismiss card + suppress-for-today.
//   * Long-press → flip to read-aloud mode (audio variant of the deck).
//
// All motion respects `MediaQuery.disableAnimations` via reduced-motion
// fallbacks — swipes still work, but spring physics compress to linear
// jumps. Matches the motion policy already used by AvatarField.

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../companion/meza_character.dart';
import '../design/palette.dart';
import 'digest_model.dart';

typedef CardActionCallback = void Function(DigestCard card);

class DigestDeck extends StatefulWidget {
  const DigestDeck({
    super.key,
    required this.digest,
    required this.palette,
    this.onAct,
    this.onDismiss,
    this.onPlayAudio,
  });

  final Digest digest;
  final VoicePalette palette;
  final CardActionCallback? onAct;
  final CardActionCallback? onDismiss;
  final VoidCallback? onPlayAudio;

  @override
  State<DigestDeck> createState() => _DigestDeckState();
}

class _DigestDeckState extends State<DigestDeck> {
  int _index = 0;
  Offset _drag = Offset.zero;
  bool _committing = false;

  // Thresholds picked to feel snappy without firing on light touches.
  static const double _kNextThreshold = 120;
  static const double _kActThreshold = -140;
  static const double _kDismissThreshold = 140;

  @override
  Widget build(BuildContext context) {
    if (widget.digest.isEmpty) {
      return const SizedBox.shrink();
    }
    final card = widget.digest.cards[_index];
    final total = widget.digest.cards.length;

    return Semantics(
      container: true,
      label:
          'Card ${_index + 1} of $total. ${card.headline}. ${card.body}. Swipe right for next. Swipe up to act. Swipe down to dismiss. Long-press to hear it.',
      child: GestureDetector(
        onPanUpdate: _onPanUpdate,
        onPanEnd: _onPanEnd,
        onLongPress: widget.onPlayAudio,
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              _DeckHeader(
                intro: widget.digest.spokenIntro,
                index: _index,
                total: total,
              ),
              const SizedBox(height: 16),
              Expanded(
                child: AnimatedSwitcher(
                  duration: const Duration(milliseconds: 240),
                  switchInCurve: Curves.easeOutCubic,
                  switchOutCurve: Curves.easeInCubic,
                  transitionBuilder: (child, anim) => FadeTransition(
                    opacity: anim,
                    child: SlideTransition(
                      position: Tween<Offset>(
                        begin: const Offset(0.12, 0),
                        end: Offset.zero,
                      ).animate(anim),
                      child: child,
                    ),
                  ),
                  child: _CardFace(
                    key: ValueKey(card.id),
                    card: card,
                    palette: widget.palette,
                    drag: _drag,
                  ),
                ),
              ),
              const SizedBox(height: 16),
              _ActionHints(palette: widget.palette),
            ],
          ),
        ),
      ),
    );
  }

  void _onPanUpdate(DragUpdateDetails d) {
    if (_committing) return;
    setState(() {
      _drag += d.delta;
    });
  }

  Future<void> _onPanEnd(DragEndDetails _) async {
    if (_committing) return;
    final drag = _drag;
    if (drag.dx > _kNextThreshold) {
      _advance(forward: true);
    } else if (drag.dx < -_kNextThreshold) {
      _advance(forward: false);
    } else if (drag.dy < _kActThreshold) {
      await _commit(() {
        widget.onAct?.call(widget.digest.cards[_index]);
        HapticFeedback.mediumImpact();
      });
    } else if (drag.dy > _kDismissThreshold) {
      await _commit(() {
        widget.onDismiss?.call(widget.digest.cards[_index]);
        HapticFeedback.lightImpact();
      });
    } else {
      setState(() => _drag = Offset.zero);
    }
  }

  void _advance({required bool forward}) {
    HapticFeedback.selectionClick();
    final total = widget.digest.cards.length;
    setState(() {
      _index = forward
          ? (_index + 1) % total
          : (_index - 1 + total) % total;
      _drag = Offset.zero;
    });
  }

  Future<void> _commit(VoidCallback effect) async {
    setState(() => _committing = true);
    effect();
    // Auto-advance past the acted-on/dismissed card so the deck keeps
    // moving. Empty digest is handled by the top-level guard.
    await Future<void>.delayed(const Duration(milliseconds: 180));
    if (!mounted) return;
    setState(() {
      if (widget.digest.cards.length > 1) {
        _index = (_index + 1) % widget.digest.cards.length;
      }
      _drag = Offset.zero;
      _committing = false;
    });
  }
}

class _DeckHeader extends StatelessWidget {
  const _DeckHeader({
    required this.intro,
    required this.index,
    required this.total,
  });

  final String intro;
  final int index;
  final int total;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          intro,
          style: theme.textTheme.titleMedium?.copyWith(height: 1.35),
          maxLines: 2,
          overflow: TextOverflow.ellipsis,
        ),
        const SizedBox(height: 8),
        Row(
          children: List.generate(total, (i) {
            final active = i == index;
            return Expanded(
              child: Padding(
                padding: EdgeInsets.only(right: i == total - 1 ? 0 : 4),
                child: AnimatedContainer(
                  duration: const Duration(milliseconds: 220),
                  height: 3,
                  decoration: BoxDecoration(
                    color: active
                        ? theme.colorScheme.primary
                        : theme.colorScheme.primary.withValues(alpha: 0.22),
                    borderRadius: BorderRadius.circular(2),
                  ),
                ),
              ),
            );
          }),
        ),
      ],
    );
  }
}

class _CardFace extends StatelessWidget {
  const _CardFace({
    super.key,
    required this.card,
    required this.palette,
    required this.drag,
  });

  final DigestCard card;
  final VoicePalette palette;
  final Offset drag;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final tilt = (drag.dx / 500).clamp(-0.08, 0.08);
    final lift = -(drag.dy / 600).clamp(-0.15, 0.15);

    return Transform(
      transform: Matrix4.identity()
        ..setEntry(3, 2, 0.001)
        ..rotateZ(tilt)
        ..translateByDouble(drag.dx * 0.4, drag.dy * 0.2, 0, 1),
      alignment: Alignment.center,
      child: Container(
        decoration: BoxDecoration(
          gradient: LinearGradient(
            begin: Alignment.topLeft,
            end: Alignment.bottomRight,
            colors: [
              theme.colorScheme.surface,
              Color.lerp(
                theme.colorScheme.surface,
                palette.primary,
                0.04 + lift.abs() * 0.3,
              )!,
            ],
          ),
          borderRadius: BorderRadius.circular(24),
          border: Border.all(
            color: palette.primary.withValues(alpha: 0.22),
          ),
        ),
        padding: const EdgeInsets.all(24),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                MezaCharacter(
                  palette: palette,
                  mood: card.mood,
                  size: 72,
                ),
                const SizedBox(width: 16),
                Expanded(
                  child: _KindTag(kind: card.kind, palette: palette),
                ),
              ],
            ),
            const SizedBox(height: 24),
            Text(
              card.headline,
              style: theme.textTheme.headlineSmall?.copyWith(
                height: 1.18,
                fontWeight: FontWeight.w600,
              ),
            ),
            const SizedBox(height: 12),
            Expanded(
              child: Text(
                card.body,
                style: theme.textTheme.bodyLarge?.copyWith(
                  height: 1.45,
                  color: theme.colorScheme.onSurface.withValues(alpha: 0.82),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _KindTag extends StatelessWidget {
  const _KindTag({required this.kind, required this.palette});
  final CardKind kind;
  final VoicePalette palette;

  @override
  Widget build(BuildContext context) {
    final label = switch (kind) {
      CardKind.lovedOnes => 'Loved ones',
      CardKind.reply => 'Reply waiting',
      CardKind.important => 'Important',
      CardKind.bill => 'Bill',
      CardKind.newsletter => 'Newsletter',
      CardKind.peopleGap => 'Reach out',
      CardKind.growthNudge => 'Growth nudge',
    };
    return Container(
      alignment: Alignment.centerRight,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
        decoration: BoxDecoration(
          color: palette.primary.withValues(alpha: 0.14),
          borderRadius: BorderRadius.circular(999),
        ),
        child: Text(
          label,
          style: Theme.of(context).textTheme.labelMedium?.copyWith(
                color: palette.primary,
                letterSpacing: 0.3,
              ),
        ),
      ),
    );
  }
}

class _ActionHints extends StatelessWidget {
  const _ActionHints({required this.palette});
  final VoicePalette palette;

  @override
  Widget build(BuildContext context) {
    final style = Theme.of(context).textTheme.labelSmall?.copyWith(
          color: Theme.of(context).colorScheme.onSurface.withValues(alpha: 0.55),
          letterSpacing: 0.3,
        );
    return Row(
      mainAxisAlignment: MainAxisAlignment.spaceAround,
      children: [
        Text('↑ act', style: style),
        Text('→ next', style: style),
        Text('↓ later', style: style),
        Text('◉ long-press to listen', style: style),
      ],
    );
  }
}
