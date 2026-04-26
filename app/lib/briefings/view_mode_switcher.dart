// Compact segmented control for switching between briefing view modes.
//
// Lives at the top of the briefing surface. Three pills — Flashcards,
// Scroll, Classic — and the selected one gets a filled pill. Tapping a
// pill persists the choice via `briefingViewModeProvider` and the
// parent surface rebuilds to the matching widget.

import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../design/palette.dart';
import '../design/typography.dart';
import 'view_mode.dart';

class ViewModeSwitcher extends ConsumerWidget {
  const ViewModeSwitcher({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final modeAsync = ref.watch(briefingViewModeProvider);
    final current = modeAsync.valueOrNull ?? BriefingViewMode.grouped;

    return Container(
      decoration: BoxDecoration(
        color: MezaColors.surfaceRaised.withValues(alpha: 0.6),
        borderRadius: BorderRadius.circular(999),
        border: Border.all(
          color: MezaColors.inkSubtle.withValues(alpha: 0.3),
          width: 0.5,
        ),
      ),
      padding: const EdgeInsets.all(3),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          for (final mode in BriefingViewMode.values)
            _ModePill(
              mode: mode,
              selected: mode == current,
              onTap: () async {
                final notifier = ref.read(briefingViewModeProvider.notifier);
                await notifier.set(mode);
              },
            ),
        ],
      ),
    );
  }
}

class _ModePill extends StatelessWidget {
  const _ModePill({
    required this.mode,
    required this.selected,
    required this.onTap,
  });

  final BriefingViewMode mode;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onTap: onTap,
      child: AnimatedContainer(
        duration: const Duration(milliseconds: 220),
        curve: Curves.easeOutCubic,
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
        decoration: BoxDecoration(
          color: selected
              ? MezaColors.accentEmber.withValues(alpha: 0.18)
              : Colors.transparent,
          borderRadius: BorderRadius.circular(999),
        ),
        child: Text(
          mode.label,
          style: MezaTypography.labelSmall.copyWith(
            color: selected ? MezaColors.inkPrimary : MezaColors.inkMuted,
            fontWeight: selected ? FontWeight.w600 : FontWeight.w500,
          ),
        ),
      ),
    );
  }
}
