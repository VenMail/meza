import 'package:flutter/material.dart';

import '../companion/meza_character.dart';
import '../design/tokens.dart';

/// Voice Identity Picker — onboarding step.
///
/// Shows two orbs side by side. User hears each voice speak the same
/// sentence, then picks by tapping or saying "this one".
///
/// UI never uses gender labels — "warmer" vs "cooler" voice.
///
/// See docs/11-ui-ux-brief.md §6 and §17.
class VoicePicker extends StatelessWidget {
  final ValueChanged<VoicePalette> onSelected;

  const VoicePicker({
    super.key,
    required this.onSelected,
  });

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: MezaColors.surfaceVoid,
      body: SafeArea(
        child: Padding(
          padding: const EdgeInsets.all(32),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              const SizedBox(height: 60),
              // Title
              Text(
                'Which voice feels more like a friend?',
                style: MezaTypography.displaySmall.copyWith(
                  color: MezaColors.inkPrimary,
                ),
              ),
              const SizedBox(height: 8),
              // Subtitle
              Text(
                'Listen to both, then choose. You can always change this later.',
                style: MezaTypography.bodyLarge.copyWith(
                  color: MezaColors.inkMuted,
                ),
              ),
              const SizedBox(height: 60),
              // Two orbs side by side
              Row(
                mainAxisAlignment: MainAxisAlignment.center,
                children: [
                  // Voice A — warmer
                  Expanded(
                    child: _VoiceOption(
                      palette: VoicePalette.voiceA,
                      label: 'Warmer',
                      onTap: () => onSelected(VoicePalette.voiceA),
                    ),
                  ),
                  const SizedBox(width: 32),
                  // Voice B — cooler
                  Expanded(
                    child: _VoiceOption(
                      palette: VoicePalette.voiceB,
                      label: 'Cooler',
                      onTap: () => onSelected(VoicePalette.voiceB),
                    ),
                  ),
                ],
              ),
              const Spacer(),
              // Hint text
              Center(
                child: Text(
                  'Tap to hear each voice, then pick one',
                  style: MezaTypography.labelMedium.copyWith(
                    color: MezaColors.inkSubtle,
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _VoiceOption extends StatefulWidget {
  final VoicePalette palette;
  final String label;
  final VoidCallback onTap;

  const _VoiceOption({
    required this.palette,
    required this.label,
    required this.onTap,
  });

  @override
  State<_VoiceOption> createState() => _VoiceOptionState();
}

class _VoiceOptionState extends State<_VoiceOption>
    with SingleTickerProviderStateMixin {
  late AnimationController _pressController;

  @override
  void initState() {
    super.initState();
    _pressController = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 150),
    );
  }

  @override
  void dispose() {
    _pressController.dispose();
    super.dispose();
  }

  void _onTapDown(TapDownDetails _) {
    _pressController.forward();
  }

  void _onTapUp(TapUpDetails _) {
    _pressController.reverse();
    widget.onTap();
  }

  void _onTapCancel() {
    _pressController.reverse();
  }

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      onTapDown: _onTapDown,
      onTapUp: _onTapUp,
      onTapCancel: _onTapCancel,
      child: AnimatedBuilder(
        animation: _pressController,
        builder: (context, child) {
          final scale = 1 - (_pressController.value * 0.05);
          return Transform.scale(
            scale: scale,
            child: child,
          );
        },
        child: Column(
          children: [
            // Orb
            MezaCharacter(
              palette: widget.palette,
              mood: MezaMood.idle,
              size: 140,
            ),
            const SizedBox(height: 24),
            // Label
            Text(
              widget.label,
              style: MezaTypography.titleMedium.copyWith(
                color: MezaColors.inkPrimary,
              ),
            ),
            const SizedBox(height: 8),
            // Play hint
            Container(
              padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
              decoration: BoxDecoration(
                color: MezaColors.surfaceRaised,
                borderRadius: BorderRadius.circular(20),
              ),
              child: Text(
                'Tap to play',
                style: MezaTypography.labelMedium.copyWith(
                  color: MezaColors.inkMuted,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
