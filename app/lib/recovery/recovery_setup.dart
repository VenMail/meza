import 'package:flutter/material.dart';

import '../design/tokens.dart';

/// Result of the recovery setup flow. Callers post this to
/// `/v1/recovery/social/designate` for each trustee.
class RecoverySetupResult {
  const RecoverySetupResult({
    required this.trusteeChannels,
    required this.allowSensitiveQuizTopics,
  });

  /// One of `'sms'`, `'whatsapp'`, `'email'` per trustee. The user's
  /// client holds the address book locally and renders names.
  final List<String> trusteeChannels;
  final bool allowSensitiveQuizTopics;

  @override
  String toString() =>
      'RecoverySetupResult(channels=$trusteeChannels, sensitive=$allowSensitiveQuizTopics)';
}

/// Setup flow: three steps, one screen.
///
/// Step 1 — explain recovery (no seed phrase, no password).
/// Step 2 — pick 2–3 trusted contacts + their channel.
/// Step 3 — consent for sensitive quiz topics.
class RecoverySetupScreen extends StatefulWidget {
  const RecoverySetupScreen({super.key});

  @override
  State<RecoverySetupScreen> createState() => _RecoverySetupScreenState();
}

class _RecoverySetupScreenState extends State<RecoverySetupScreen> {
  final List<String> _trustees = <String>[];
  bool _allowSensitive = false;

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: MezaColors.surfaceVoid,
      appBar: AppBar(
        backgroundColor: MezaColors.surfaceVoid,
        elevation: 0,
        title: Text(
          'recovery setup',
          style: MezaTypography.titleLarge.copyWith(
            color: MezaColors.inkPrimary,
          ),
        ),
        iconTheme: const IconThemeData(color: MezaColors.inkMuted),
      ),
      body: SingleChildScrollView(
        padding: const EdgeInsets.all(24),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _ExplainerBlock(),
            const SizedBox(height: 32),
            const _SectionLabel('trusted contacts'),
            const SizedBox(height: 8),
            Text(
              'if you lose this device, two of these three can help you recover. '
              'you can change them anytime.',
              style: MezaTypography.bodySmall.copyWith(
                color: MezaColors.inkMuted,
              ),
            ),
            const SizedBox(height: 16),
            for (int i = 0; i < _trustees.length; i++)
              _TrusteeRow(
                index: i + 1,
                channel: _trustees[i],
                onChange: (c) => setState(() => _trustees[i] = c),
                onRemove: () => setState(() => _trustees.removeAt(i)),
              ),
            if (_trustees.length < 3)
              _AddTrusteeButton(onAdd: (c) => setState(() => _trustees.add(c))),
            const SizedBox(height: 32),
            const _SectionLabel('quiz topics'),
            const SizedBox(height: 8),
            SwitchListTile(
              value: _allowSensitive,
              onChanged: (v) => setState(() => _allowSensitive = v),
              contentPadding: EdgeInsets.zero,
              title: Text(
                'include sensitive topics',
                style: MezaTypography.bodyMedium.copyWith(
                  color: MezaColors.inkPrimary,
                ),
              ),
              subtitle: Text(
                'health, finances, relationships. off by default.',
                style: MezaTypography.bodySmall.copyWith(
                  color: MezaColors.inkMuted,
                ),
              ),
              activeThumbColor: MezaColors.accentEmerald,
            ),
            const SizedBox(height: 40),
            ElevatedButton(
              onPressed: _trustees.length >= 2
                  ? () => Navigator.of(context).pop(
                        RecoverySetupResult(
                          trusteeChannels: List<String>.from(_trustees),
                          allowSensitiveQuizTopics: _allowSensitive,
                        ),
                      )
                  : null,
              style: ElevatedButton.styleFrom(
                backgroundColor: MezaColors.accentEmerald,
                foregroundColor: MezaColors.surfaceVoid,
                disabledBackgroundColor: MezaColors.surfaceOverlay,
                disabledForegroundColor: MezaColors.inkSubtle,
                padding: const EdgeInsets.symmetric(vertical: 14),
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(12),
                ),
              ),
              child: const Text('save recovery'),
            ),
            const SizedBox(height: 8),
            Center(
              child: Text(
                _trustees.length < 2
                    ? 'pick at least two trusted contacts'
                    : 'you can change this later in settings',
                style: MezaTypography.labelSmall.copyWith(
                  color: MezaColors.inkSubtle,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _ExplainerBlock extends StatelessWidget {
  @override
  Widget build(BuildContext context) {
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
            'no seed phrases. no passwords.',
            style: MezaTypography.titleMedium.copyWith(
              color: MezaColors.inkPrimary,
            ),
          ),
          const SizedBox(height: 8),
          Text(
            "if you ever lose this device, we'll ask you a short memory quiz — "
            'the kind only you would know — and two of your trusted contacts will '
            "confirm it's really you.",
            style: MezaTypography.bodyMedium.copyWith(
              color: MezaColors.inkMuted,
            ),
          ),
        ],
      ),
    );
  }
}

class _SectionLabel extends StatelessWidget {
  const _SectionLabel(this.text);
  final String text;
  @override
  Widget build(BuildContext context) {
    return Text(
      text,
      style: MezaTypography.labelLarge.copyWith(
        color: MezaColors.inkPrimary,
      ),
    );
  }
}

class _TrusteeRow extends StatelessWidget {
  const _TrusteeRow({
    required this.index,
    required this.channel,
    required this.onChange,
    required this.onRemove,
  });

  final int index;
  final String channel;
  final ValueChanged<String> onChange;
  final VoidCallback onRemove;

  static const List<String> _channels = ['sms', 'whatsapp', 'email'];

  @override
  Widget build(BuildContext context) {
    return Container(
      margin: const EdgeInsets.only(bottom: 12),
      padding: const EdgeInsets.all(16),
      decoration: BoxDecoration(
        color: MezaColors.surfaceRaised,
        borderRadius: BorderRadius.circular(12),
      ),
      child: Row(
        children: [
          Text(
            'trusted contact $index',
            style: MezaTypography.bodyMedium.copyWith(
              color: MezaColors.inkPrimary,
            ),
          ),
          const Spacer(),
          DropdownButton<String>(
            value: channel,
            dropdownColor: MezaColors.surfaceOverlay,
            underline: const SizedBox.shrink(),
            items: [
              for (final c in _channels)
                DropdownMenuItem<String>(
                  value: c,
                  child: Text(
                    c,
                    style: MezaTypography.bodyMedium.copyWith(
                      color: MezaColors.inkPrimary,
                    ),
                  ),
                ),
            ],
            onChanged: (v) {
              if (v != null) onChange(v);
            },
          ),
          IconButton(
            icon: const Icon(Icons.close, size: 18, color: MezaColors.inkMuted),
            onPressed: onRemove,
            tooltip: 'remove',
            splashRadius: 20,
          ),
        ],
      ),
    );
  }
}

class _AddTrusteeButton extends StatelessWidget {
  const _AddTrusteeButton({required this.onAdd});
  final ValueChanged<String> onAdd;
  @override
  Widget build(BuildContext context) {
    return OutlinedButton.icon(
      onPressed: () => onAdd('sms'),
      icon: const Icon(Icons.add, color: MezaColors.inkPrimary, size: 18),
      label: Text(
        'add trusted contact',
        style: MezaTypography.labelLarge.copyWith(
          color: MezaColors.inkPrimary,
        ),
      ),
      style: OutlinedButton.styleFrom(
        side: const BorderSide(color: MezaColors.inkMuted),
        padding: const EdgeInsets.symmetric(vertical: 14, horizontal: 16),
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(12),
        ),
      ),
    );
  }
}
