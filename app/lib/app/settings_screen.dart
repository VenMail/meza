import 'package:flutter/material.dart';

import '../design/tokens.dart';
import '../recovery/recovery_setup.dart';

/// Settings surface. Opens as a full screen, closes with back.
///
/// Deliberately thin — the app has very few user-facing toggles on
/// purpose. What you get here: the forget-everything button, the
/// recovery-setup entry, and a plain-language privacy line.
class SettingsScreen extends StatelessWidget {
  const SettingsScreen({
    super.key,
    this.onForgetAll,
    this.onDisconnectMail,
    this.onRecoverySetupSubmit,
    this.onConnectCalendar,
    this.ttsVolume = 1.0,
    this.onTtsVolumeChanged,
  });

  final VoidCallback? onForgetAll;
  final VoidCallback? onDisconnectMail;
  final ValueChanged<RecoverySetupResult>? onRecoverySetupSubmit;
  final double ttsVolume;
  final ValueChanged<double>? onTtsVolumeChanged;

  /// Called when the user taps "Connect calendar". Hosts wire this to
  /// the Google OAuth re-consent flow (the existing client already
  /// includes the `calendar.events` scope; this just retriggers the
  /// authorize screen so Google issues a fresh refresh token covering
  /// it).
  final VoidCallback? onConnectCalendar;

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: MezaColors.surfaceVoid,
      appBar: AppBar(
        backgroundColor: MezaColors.surfaceVoid,
        elevation: 0,
        title: Text(
          'settings',
          style:
              MezaTypography.titleLarge.copyWith(color: MezaColors.inkPrimary),
        ),
        iconTheme: const IconThemeData(color: MezaColors.inkMuted),
      ),
      body: ListView(
        padding: const EdgeInsets.symmetric(horizontal: 20, vertical: 16),
        children: [
          const _SectionTitle(text: 'recovery'),
          _SettingsTile(
            icon: Icons.vpn_key_outlined,
            title: 'set up recovery',
            body: 'trusted contacts + a short memory quiz so you can get back '
                'in if you ever lose this device. no seed phrases, no passwords.',
            onTap: () => _openRecoverySetup(context),
          ),
          const SizedBox(height: 24),
          const _SectionTitle(text: 'voice'),
          _TtsVolumeTile(
            initialValue: ttsVolume,
            onChanged: onTtsVolumeChanged,
          ),
          const SizedBox(height: 24),
          const _SectionTitle(text: 'connections'),
          _SettingsTile(
            icon: Icons.event_outlined,
            title: 'connect calendar',
            body: 'lets Meza put accepted invites and proposed times on your '
                'Google Calendar. uses the same Google account that already '
                "powers your inbox — you'll see one consent screen and "
                'you can disconnect any time.',
            onTap: () => _connectCalendar(context),
          ),
          _SettingsTile(
            icon: Icons.link_off_outlined,
            title: 'disconnect mail',
            body: 'stops server sync, removes provider tokens, and clears the '
                'mail cache on this device. you can connect again later.',
            danger: true,
            onTap: () => _confirmDisconnectMail(context),
          ),
          const SizedBox(height: 24),
          const _SectionTitle(text: 'your data'),
          _SettingsTile(
            icon: Icons.download_outlined,
            title: 'take a copy of your data',
            body: 'everything we hold on the server — encrypted blobs, tags, '
                'consents. your memory content itself lives only on your devices.',
            onTap: () => _snack(context, 'export coming soon on this device.'),
          ),
          _SettingsTile(
            icon: Icons.delete_forever_outlined,
            title: 'forget everything',
            body:
                'gone means gone. every memory, every draft, every connection '
                'we hold — removed. you will be asked to confirm.',
            danger: true,
            onTap: () => _confirmForgetAll(context),
          ),
          const SizedBox(height: 24),
          const _SectionTitle(text: 'about'),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 12),
            child: Text(
              'Meza stays close to the people you love. nothing here is gamified '
              'or sold. the code that runs this is open-source to anyone we invite to review.',
              style: MezaTypography.bodySmall.copyWith(
                color: MezaColors.inkMuted,
              ),
            ),
          ),
        ],
      ),
    );
  }

  Future<void> _openRecoverySetup(BuildContext context) async {
    final result = await Navigator.of(context).push<RecoverySetupResult?>(
      MaterialPageRoute<RecoverySetupResult?>(
        builder: (_) => const RecoverySetupScreen(),
      ),
    );
    if (result != null) {
      onRecoverySetupSubmit?.call(result);
    }
  }

  Future<void> _connectCalendar(BuildContext context) async {
    // The Google OAuth client already includes calendar.events in its
    // scope set (see core/gateway/src/oauth_google.rs). For a user
    // whose Gmail is already connected, this button just re-prompts
    // Google to grant the new scope on the same refresh token —
    // typically a single tap on the Google consent screen.
    onConnectCalendar?.call();
    _snack(
      context,
      'opening Google… approve calendar access on the next screen.',
    );
  }

  Future<void> _confirmDisconnectMail(BuildContext context) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        backgroundColor: MezaColors.surfaceRaised,
        title: Text(
          'disconnect mail?',
          style: MezaTypography.titleMedium.copyWith(
            color: MezaColors.inkPrimary,
          ),
        ),
        content: Text(
          'Meza will stop syncing your mailbox, remove server-held provider '
          'tokens, and clear cached mail from this device.',
          style: MezaTypography.bodyMedium.copyWith(
            color: MezaColors.inkMuted,
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: const Text('not yet'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(ctx).pop(true),
            child: const Text('disconnect'),
          ),
        ],
      ),
    );
    if (confirmed == true) {
      onDisconnectMail?.call();
    }
  }

  Future<void> _confirmForgetAll(BuildContext context) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => _ForgetAllDialog(),
    );
    if (confirmed == true) {
      onForgetAll?.call();
    }
  }

  static void _snack(BuildContext ctx, String text) {
    ScaffoldMessenger.of(ctx).showSnackBar(SnackBar(
      content: Text(text, style: MezaTypography.bodyMedium),
      backgroundColor: MezaColors.surfaceOverlay,
    ));
  }
}

class _SectionTitle extends StatelessWidget {
  const _SectionTitle({required this.text});

  final String text;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.only(top: 16, bottom: 8, left: 8),
      child: Text(
        text,
        style: MezaTypography.labelMedium.copyWith(
          color: MezaColors.inkSubtle,
        ),
      ),
    );
  }
}

class _SettingsTile extends StatelessWidget {
  const _SettingsTile({
    required this.icon,
    required this.title,
    required this.body,
    required this.onTap,
    this.danger = false,
  });

  final IconData icon;
  final String title;
  final String body;
  final VoidCallback onTap;
  final bool danger;

  @override
  Widget build(BuildContext context) {
    final accent = danger ? MezaColors.accentEmber : MezaColors.accentEmerald;
    return Material(
      color: MezaColors.surfaceRaised,
      borderRadius: BorderRadius.circular(12),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.all(16),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Icon(icon, color: accent),
              const SizedBox(width: 16),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      title,
                      style: MezaTypography.titleSmall.copyWith(
                        color: MezaColors.inkPrimary,
                      ),
                    ),
                    const SizedBox(height: 4),
                    Text(
                      body,
                      style: MezaTypography.bodySmall.copyWith(
                        color: MezaColors.inkMuted,
                      ),
                    ),
                  ],
                ),
              ),
              const Icon(Icons.chevron_right, color: MezaColors.inkMuted),
            ],
          ),
        ),
      ),
    );
  }
}

class _TtsVolumeTile extends StatefulWidget {
  const _TtsVolumeTile({
    required this.initialValue,
    required this.onChanged,
  });

  final double initialValue;
  final ValueChanged<double>? onChanged;

  @override
  State<_TtsVolumeTile> createState() => _TtsVolumeTileState();
}

class _TtsVolumeTileState extends State<_TtsVolumeTile> {
  late double _value = widget.initialValue.clamp(0.0, 1.0).toDouble();

  @override
  Widget build(BuildContext context) {
    return Material(
      color: MezaColors.surfaceRaised,
      borderRadius: BorderRadius.circular(12),
      clipBehavior: Clip.antiAlias,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(16, 14, 16, 10),
        child: Row(
          children: [
            Icon(
              _value < 0.05
                  ? Icons.volume_off_rounded
                  : _value < 0.55
                      ? Icons.volume_down_rounded
                      : Icons.volume_up_rounded,
              color: MezaColors.accentEmerald,
            ),
            const SizedBox(width: 16),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    'voice volume',
                    style: MezaTypography.titleSmall.copyWith(
                      color: MezaColors.inkPrimary,
                    ),
                  ),
                  SliderTheme(
                    data: SliderTheme.of(context).copyWith(
                      activeTrackColor: MezaColors.accentEmerald,
                      inactiveTrackColor:
                          MezaColors.inkSubtle.withValues(alpha: 0.24),
                      thumbColor: MezaColors.accentEmerald,
                      overlayColor:
                          MezaColors.accentEmerald.withValues(alpha: 0.16),
                    ),
                    child: Slider(
                      value: _value,
                      min: 0,
                      max: 1,
                      divisions: 10,
                      onChanged: (next) {
                        setState(() => _value = next);
                        widget.onChanged?.call(next);
                      },
                    ),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _ForgetAllDialog extends StatefulWidget {
  @override
  State<_ForgetAllDialog> createState() => _ForgetAllDialogState();
}

class _ForgetAllDialogState extends State<_ForgetAllDialog> {
  static const String _requiredPhrase = 'delete everything about me';
  final TextEditingController _controller = TextEditingController();

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return Dialog(
      backgroundColor: MezaColors.surfaceRaised,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              'forget everything?',
              style: MezaTypography.titleMedium.copyWith(
                color: MezaColors.inkPrimary,
              ),
            ),
            const SizedBox(height: 12),
            Text(
              'this is not reversible. every memory, every draft, every '
              "connection meza holds for you — gone. the server's copies "
              'too.',
              style: MezaTypography.bodyMedium.copyWith(
                color: MezaColors.inkMuted,
              ),
            ),
            const SizedBox(height: 16),
            Text(
              'to confirm, type: $_requiredPhrase',
              style: MezaTypography.bodySmall.copyWith(
                color: MezaColors.inkSubtle,
              ),
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _controller,
              autofocus: true,
              onChanged: (_) => setState(() {}),
              style: MezaTypography.bodyMedium.copyWith(
                color: MezaColors.inkPrimary,
              ),
              decoration: InputDecoration(
                filled: true,
                fillColor: MezaColors.surfaceOverlay,
                border: OutlineInputBorder(
                  borderSide: BorderSide.none,
                  borderRadius: BorderRadius.circular(10),
                ),
              ),
            ),
            const SizedBox(height: 20),
            Row(
              mainAxisAlignment: MainAxisAlignment.end,
              children: [
                TextButton(
                  onPressed: () => Navigator.of(context).pop(false),
                  child: Text(
                    'not yet',
                    style: MezaTypography.labelLarge.copyWith(
                      color: MezaColors.inkMuted,
                    ),
                  ),
                ),
                const SizedBox(width: 8),
                ElevatedButton(
                  onPressed: _controller.text.trim() == _requiredPhrase
                      ? () => Navigator.of(context).pop(true)
                      : null,
                  style: ElevatedButton.styleFrom(
                    backgroundColor: MezaColors.accentEmber,
                    foregroundColor: MezaColors.surfaceVoid,
                    disabledBackgroundColor: MezaColors.surfaceOverlay,
                    disabledForegroundColor: MezaColors.inkSubtle,
                  ),
                  child: const Text('forget'),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}
