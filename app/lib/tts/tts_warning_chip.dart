// Tiny corner indicator that surfaces when TTS initialisation failed.
// Not an error banner — just a muted icon tucked in the top-right that
// users can tap for an explanation. The app is still usable without
// TTS; this chip only exists so the mouth-not-moving behaviour has a
// visible explanation the user can discover.

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../design/palette.dart';
import 'meza_tts.dart';

class TtsWarningChip extends ConsumerWidget {
  const TtsWarningChip({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    // On web the app uses WebTtsService (Kokoro via HTTP), not flutter_tts.
    // flutter_tts always reports unavailable on web, so suppress the chip
    // entirely — web TTS is handled elsewhere and works fine.
    if (kIsWeb) return const SizedBox.shrink();

    final async = ref.watch(mezaTtsProvider);
    return async.maybeWhen(
      data: (tts) {
        if (tts.availability == TtsAvailability.available) {
          return const SizedBox.shrink();
        }
        return Tooltip(
          message: 'Voice unavailable on this device — '
              'Meza will stay quiet for now',
          triggerMode: TooltipTriggerMode.tap,
          preferBelow: true,
          child: Container(
            padding: const EdgeInsets.symmetric(
              horizontal: 10,
              vertical: 6,
            ),
            decoration: BoxDecoration(
              color: MezaColors.surfaceOverlay,
              borderRadius: BorderRadius.circular(999),
              border: Border.all(
                color: MezaColors.inkSubtle.withValues(alpha: 0.3),
              ),
            ),
            child: const Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(
                  Icons.volume_off_rounded,
                  size: 14,
                  color: MezaColors.inkMuted,
                ),
                SizedBox(width: 6),
                Text(
                  'silent',
                  style: TextStyle(
                    color: MezaColors.inkMuted,
                    fontSize: 11,
                    letterSpacing: 0.3,
                  ),
                ),
              ],
            ),
          ),
        );
      },
      orElse: () => const SizedBox.shrink(),
    );
  }
}
