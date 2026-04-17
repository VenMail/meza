import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';

import '../design/tokens.dart';
import '../privacy/privacy_light.dart';
import 'avatar_field.dart';
import 'caption_surface.dart';

/// The Companion View — the one root surface of Mezaam.
///
/// No tabs. No navigation. One surface with moods that transform in place.
/// Moods: Listening / Speaking / Quiet (+ internal Idle / Remembering).
///
/// See docs/11-ui-ux-brief.md §4.
class CompanionView extends StatefulWidget {
  final VoicePalette voicePalette;
  final ValueChanged<String>? onTextSubmit;

  /// Initial privacy state. Real wiring comes from the telemetry stream
  /// once the gateway lands; defaults to "just between us" for local-only
  /// development builds.
  final PrivacyLightState initialPrivacy;

  /// Optional caption stream. If null, Companion View stays silent — per
  /// principle #2 an empty screen with a breathing orb is still *present*.
  final List<CaptionLine>? captions;

  const CompanionView({
    super.key,
    required this.voicePalette,
    this.onTextSubmit,
    this.initialPrivacy = PrivacyLightState.justBetweenUs,
    this.captions,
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
            // Privacy Light — top-left, always visible.
            Positioned(
              top: 16,
              left: 20,
              child: PrivacyLight(
                state: widget.initialPrivacy,
                onTap: () => _showPrivacyDetail(context, widget.initialPrivacy),
              ),
            ),

            // Center: Avatar Field.
            Center(
              child: AvatarField(
                palette: widget.voicePalette,
                state: _avatarState,
                size: 220,
                onLongPress: _toggleTextInput,
              ),
            ),

            // Captions live just below the orb. Silence is still a state —
            // the surface renders nothing when there are no lines.
            Positioned(
              left: 24,
              right: 24,
              bottom: kDebugMode ? 120 : 48,
              child: Center(
                child: CaptionSurface(lines: widget.captions),
              ),
            ),

            // Dev-only mood controls. Gated behind kDebugMode so release
            // builds ship a clean, chrome-free surface.
            if (kDebugMode)
              Positioned(
                bottom: 40,
                left: 0,
                right: 0,
                child: _buildMoodControls(),
              ),

            // Text input overlay (accessibility fallback, §15).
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
          foregroundColor:
              isActive ? MezaColors.accentEmber : MezaColors.inkMuted,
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

  void _showPrivacyDetail(BuildContext context, PrivacyLightState state) {
    showModalBottomSheet(
      context: context,
      backgroundColor: Colors.transparent,
      builder: (context) => PrivacyDetail(state: state),
    );
  }
}
