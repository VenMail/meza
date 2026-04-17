import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import '../design/tokens.dart';
import '../privacy/privacy_light.dart';
import 'avatar_field.dart';

/// The Companion View — the one root surface of Mezaam.
///
/// No tabs. No navigation. One surface with moods that transform in place.
///
/// Moods: Listening / Speaking / Quiet
///
/// See docs/11-ui-ux-brief.md §4.
class CompanionView extends StatefulWidget {
  final VoicePalette voicePalette;
  final ValueChanged<String>? onTextSubmit;

  const CompanionView({
    super.key,
    required this.voicePalette,
    this.onTextSubmit,
  });

  @override
  State<CompanionView> createState() => _CompanionViewState();
}

class _CompanionViewState extends State<CompanionView> {
  AvatarState _avatarState = AvatarState.idle;
  final TextEditingController _textController = TextEditingController();
  bool _showTextInput = false;

  @override
  void dispose() {
    _textController.dispose();
    super.dispose();
  }

  void _setMood(AvatarState state) {
    setState(() => _avatarState = state);
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: MezaColors.surfaceVoid,
      body: SafeArea(
        child: Stack(
          children: [
            // Privacy Light — top-left, always visible
            Positioned(
              top: 16,
              left: 20,
              child: PrivacyLight(
                state: PrivacyLightState.justBetweenUs,
                onTap: () => _showPrivacyDetail(context),
              ),
            ),

            // Center: Avatar Field
            Center(
              child: AvatarField(
                palette: widget.voicePalette,
                state: _avatarState,
                size: 220,
                onLongPress: _toggleTextInput,
              ),
            ),

            // Bottom: Mood controls (dev/temporary — for testing)
            Positioned(
              bottom: 40,
              left: 0,
              right: 0,
              child: _buildMoodControls(),
            ),

            // Text input overlay (accessibility fallback)
            if (_showTextInput) _buildTextInputOverlay(),
          ],
        ),
      ),
    );
  }

  Widget _buildMoodControls() {
    return Row(
      mainAxisAlignment: MainAxisAlignment.center,
      children: [
        _moodButton('Idle', AvatarState.idle),
        _moodButton('Listen', AvatarState.listening),
        _moodButton('Speak', AvatarState.speaking),
        _moodButton('Quiet', AvatarState.quiet),
      ],
    );
  }

  Widget _moodButton(String label, AvatarState state) {
    final isActive = _avatarState == state;
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 8),
      child: TextButton(
        onPressed: () => _setMood(state),
        style: TextButton.styleFrom(
          foregroundColor: isActive ? MezaColors.accentEmber : MezaColors.inkMuted,
          backgroundColor: isActive ? MezaColors.surfaceRaised : null,
        ),
        child: Text(label),
      ),
    );
  }

  Widget _buildTextInputOverlay() {
    return Container(
      color: MezaColors.surfaceVoid.withOpacity(0.9),
      child: Center(
        child: Padding(
          padding: const EdgeInsets.all(32),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(
                'What would you like to say?',
                style: MezaTypography.bodyLarge.copyWith(
                  color: MezaColors.inkPrimary,
                ),
              ),
              const SizedBox(height: 16),
              TextField(
                controller: _textController,
                autofocus: true,
                style: MezaTypography.bodyLarge.copyWith(
                  color: MezaColors.inkPrimary,
                ),
                decoration: InputDecoration(
                  hintText: 'Type your message...',
                  hintStyle: MezaTypography.bodyLarge.copyWith(
                    color: MezaColors.inkSubtle,
                  ),
                  filled: true,
                  fillColor: MezaColors.surfaceRaised,
                  border: OutlineInputBorder(
                    borderRadius: BorderRadius.circular(12),
                    borderSide: BorderSide.none,
                  ),
                ),
                onSubmitted: (text) {
                  widget.onTextSubmit?.call(text);
                  _textController.clear();
                  _toggleTextInput();
                },
              ),
              const SizedBox(height: 16),
              Row(
                mainAxisAlignment: MainAxisAlignment.end,
                children: [
                  TextButton(
                    onPressed: _toggleTextInput,
                    child: Text(
                      'Cancel',
                      style: MezaTypography.labelLarge.copyWith(
                        color: MezaColors.inkMuted,
                      ),
                    ),
                  ),
                  const SizedBox(width: 8),
                  ElevatedButton(
                    onPressed: () {
                      final text = _textController.text;
                      if (text.isNotEmpty) {
                        widget.onTextSubmit?.call(text);
                        _textController.clear();
                      }
                      _toggleTextInput();
                    },
                    style: ElevatedButton.styleFrom(
                      backgroundColor: MezaColors.accentEmerald,
                      foregroundColor: MezaColors.surfaceVoid,
                    ),
                    child: const Text('Send'),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }

  void _toggleTextInput() {
    setState(() => _showTextInput = !_showTextInput);
  }

  void _showPrivacyDetail(BuildContext context) {
    showModalBottomSheet(
      context: context,
      backgroundColor: Colors.transparent,
      builder: (context) => PrivacyDetail(
        state: PrivacyLightState.justBetweenUs,
      ),
    );
  }
}
