// Single-surface horizontal scroll view for a BriefingSet.
//
// Renders every card in a PageView. Each card page occupies ~92% of the
// viewport width so neighbouring cards peek at the edges and invite the
// swipe. As the user pans, the focused card fades in and its neighbours
// fade out and scale down slightly — a single point of visual focus at
// any moment, matching the "one card, instant preview" brief.
//
// Voice dive-in and TTS live in BriefingDeck (listen-first surface).
// This view is read-first: tap a dive-in prompt to trigger the same
// ask callback; no auto-speak, no mic hold.

import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../api/providers.dart';
import '../design/motion.dart';
import '../design/palette.dart';
import '../design/typography.dart';
import '../mail/mail_store.dart';
import 'briefing_deck.dart' show AskAboutCardCallback;
import 'briefing_model.dart';
import 'email_detail_view.dart';
import 'email_exploration_view.dart';

class BriefingScrollView extends ConsumerStatefulWidget {
  const BriefingScrollView({
    super.key,
    required this.briefing,
    required this.onAsk,
  });

  final BriefingSet briefing;
  final AskAboutCardCallback onAsk;

  @override
  ConsumerState<BriefingScrollView> createState() => _BriefingScrollViewState();
}

class _BriefingScrollViewState extends ConsumerState<BriefingScrollView> {
  final PageController _controller = PageController(viewportFraction: 0.92);
  double _page = 0;

  @override
  void initState() {
    super.initState();
    _controller.addListener(() {
      final next = _controller.page ?? 0;
      if ((next - _page).abs() > 0.001) {
        setState(() => _page = next);
      }
    });
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final cards = widget.briefing.cards;
    if (cards.isEmpty) {
      return const _EmptyBriefing();
    }
    return PageView.builder(
      controller: _controller,
      itemCount: cards.length,
      itemBuilder: (context, i) {
        final delta = (_page - i).abs().clamp(0.0, 1.0);
        final opacity = 1.0 - delta * 0.55;
        final scale = 1.0 - delta * 0.04;
        final slide = delta * 18;
        return Padding(
          padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 12),
          child: AnimatedOpacity(
            duration: MezaMotion.hushDuration,
            opacity: opacity,
            child: Transform.translate(
              offset: Offset(0, slide),
              child: Transform.scale(
                scale: scale,
                child: _ScrollCard(
                  card: cards[i],
                  onAsk: widget.onAsk,
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}

class _ScrollCard extends ConsumerWidget {
  const _ScrollCard({required this.card, required this.onAsk});

  final BriefingCard card;
  final AskAboutCardCallback onAsk;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    return Container(
      decoration: BoxDecoration(
        gradient: LinearGradient(
          begin: Alignment.topLeft,
          end: Alignment.bottomRight,
          colors: [
            MezaColors.accentEmber.withValues(alpha: 0.12),
            MezaColors.surfaceRaised,
            MezaColors.surfaceOverlay.withValues(alpha: 0.82),
          ],
          stops: const [0.0, 0.45, 1.0],
        ),
        borderRadius: BorderRadius.circular(24),
        border: Border.all(
          color: MezaColors.accentEmber.withValues(alpha: 0.22),
        ),
        boxShadow: [
          BoxShadow(
            color: MezaColors.accentEmber.withValues(alpha: 0.09),
            blurRadius: 34,
            offset: const Offset(0, 18),
          ),
        ],
      ),
      padding: const EdgeInsets.fromLTRB(22, 24, 22, 20),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            card.category.label.toUpperCase(),
            style: MezaTypography.labelSmall.copyWith(
              color: MezaColors.accentEmber,
              letterSpacing: 2,
            ),
          ),
          const SizedBox(height: 10),
          Text(
            card.headline,
            style: MezaTypography.titleLarge.copyWith(
              color: MezaColors.inkPrimary,
              height: 1.15,
              fontWeight: FontWeight.w700,
            ),
          ),
          const SizedBox(height: 14),
          Expanded(
            child: SingleChildScrollView(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  if (card.primarySummary.isNotEmpty)
                    _HeardSummary(text: card.primarySummary),
                  if (card.screenLine.trim().isNotEmpty &&
                      card.screenLine.trim() != card.primarySummary.trim()) ...[
                    const SizedBox(height: 14),
                    Text(
                      card.screenLine,
                      style: MezaTypography.bodyLarge.copyWith(
                        color: MezaColors.inkMuted,
                        height: 1.45,
                      ),
                    ),
                  ],
                ],
              ),
            ),
          ),
          if (card.evidenceEmailIds.isNotEmpty) ...[
            const SizedBox(height: 14),
            _ExploreButton(
              count: card.evidenceEmailIds.length,
              onTap: () => _openExplore(context, ref),
            ),
          ],
          if (card.diveInPrompts.isNotEmpty) ...[
            const SizedBox(height: 14),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: card.diveInPrompts
                  .take(3)
                  .map((p) => _DivePromptChip(
                        prompt: p,
                        onTap: () => onAsk(card, p),
                      ))
                  .toList(),
            ),
          ],
        ],
      ),
    );
  }

  Future<void> _openExplore(BuildContext context, WidgetRef ref) async {
    final store = ref.read(mailStoreProvider).asData?.value;
    if (store == null) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Mail cache is still loading')),
      );
      return;
    }
    final envelopes = await store.findByIds(card.evidenceEmailIds);
    if (!context.mounted) return;
    if (envelopes.isEmpty) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Cited mail is not on this device yet')),
      );
      return;
    }
    Navigator.of(context).push(MaterialPageRoute<void>(
      builder: (_) => EmailExplorationView(card: card, envelopes: envelopes),
    ));
  }
}

class _HeardSummary extends StatelessWidget {
  const _HeardSummary({required this.text});

  final String text;

  @override
  Widget build(BuildContext context) {
    return Container(
      width: double.infinity,
      padding: const EdgeInsets.fromLTRB(16, 15, 16, 16),
      decoration: BoxDecoration(
        color: MezaColors.surfaceVoid.withValues(alpha: 0.34),
        borderRadius: BorderRadius.circular(18),
        border: Border.all(
          color: MezaColors.accentEmber.withValues(alpha: 0.22),
          width: 0.7,
        ),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              const Icon(
                Icons.graphic_eq_rounded,
                color: MezaColors.accentEmber,
                size: 16,
              ),
              const SizedBox(width: 8),
              Text(
                'Heard first',
                style: MezaTypography.labelSmall.copyWith(
                  color: MezaColors.accentEmber,
                  fontWeight: FontWeight.w700,
                  letterSpacing: 0.5,
                ),
              ),
            ],
          ),
          const SizedBox(height: 9),
          Text(
            text,
            style: MezaTypography.bodyLarge.copyWith(
              color: MezaColors.inkPrimary,
              height: 1.46,
              fontWeight: FontWeight.w600,
            ),
          ),
        ],
      ),
    );
  }
}

class _ExploreButton extends StatelessWidget {
  const _ExploreButton({required this.count, required this.onTap});
  final int count;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return InkWell(
      borderRadius: BorderRadius.circular(14),
      onTap: onTap,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
        decoration: BoxDecoration(
          color: MezaColors.accentEmber.withValues(alpha: 0.14),
          borderRadius: BorderRadius.circular(14),
          border: Border.all(
            color: MezaColors.accentEmber.withValues(alpha: 0.35),
            width: 0.5,
          ),
        ),
        child: Row(
          children: [
            const Icon(Icons.explore, size: 16, color: MezaColors.accentEmber),
            const SizedBox(width: 8),
            Expanded(
              child: Text(
                'Explore $count email${count == 1 ? '' : 's'}',
                style: MezaTypography.labelLarge.copyWith(
                  color: MezaColors.accentEmber,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ),
            const Icon(Icons.arrow_forward,
                size: 16, color: MezaColors.accentEmber),
          ],
        ),
      ),
    );
  }
}

// ignore: unused_element
class _ScrollCitedList extends StatelessWidget {
  const _ScrollCitedList({required this.envelopes, required this.card});
  final List<MessageEnvelope> envelopes;
  final BriefingCard card;

  @override
  Widget build(BuildContext context) {
    return SafeArea(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(20, 14, 20, 20),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              'Cited emails',
              style: MezaTypography.labelSmall.copyWith(
                color: MezaColors.accentEmber,
                letterSpacing: 2,
                fontWeight: FontWeight.w600,
              ),
            ),
            const SizedBox(height: 10),
            Flexible(
              child: ListView.separated(
                shrinkWrap: true,
                itemCount: envelopes.length,
                separatorBuilder: (_, __) => Divider(
                  height: 1,
                  thickness: 0.5,
                  color: MezaColors.inkSubtle.withValues(alpha: 0.12),
                ),
                itemBuilder: (_, i) {
                  final e = envelopes[i];
                  return ListTile(
                    contentPadding: EdgeInsets.zero,
                    title: Text(
                      e.subject.isEmpty ? '(no subject)' : e.subject,
                      style: MezaTypography.bodyLarge
                          .copyWith(color: MezaColors.inkPrimary),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                    subtitle: Text(
                      e.fromAddress,
                      style: MezaTypography.labelSmall
                          .copyWith(color: MezaColors.inkMuted),
                    ),
                    onTap: () {
                      Navigator.of(context).pop();
                      Navigator.of(context).push(MaterialPageRoute<void>(
                        builder: (_) => EmailDetailView(
                          envelope: e,
                          card: card,
                        ),
                      ));
                    },
                  );
                },
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _DivePromptChip extends StatelessWidget {
  const _DivePromptChip({required this.prompt, required this.onTap});

  final String prompt;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return InkWell(
      borderRadius: BorderRadius.circular(999),
      onTap: onTap,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
        decoration: BoxDecoration(
          color: MezaColors.surfaceOverlay,
          borderRadius: BorderRadius.circular(999),
          border: Border.all(
            color: MezaColors.inkSubtle.withValues(alpha: 0.2),
            width: 0.5,
          ),
        ),
        child: Text(
          prompt,
          style: MezaTypography.labelSmall.copyWith(
            color: MezaColors.inkMuted,
          ),
        ),
      ),
    );
  }
}

class _EmptyBriefing extends StatelessWidget {
  const _EmptyBriefing();

  @override
  Widget build(BuildContext context) {
    return Center(
      child: Text(
        'No briefing yet.',
        style: MezaTypography.bodyLarge.copyWith(color: MezaColors.inkMuted),
      ),
    );
  }
}
