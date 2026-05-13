/// Persistent "install the app" banner for web users.
///
/// Shown at the bottom of every screen when [kIsWeb] is true.
/// The user can dismiss it for the session but it returns on the next
/// page load — the web experience is intentionally reduced and the
/// native app genuinely is better (voice replies, push alerts, offline
/// memory). We never permanently suppress this banner.
///
/// SharedPreferences (= localStorage on web) tracks whether the user
/// already clicked the APK link so we can show "downloading…" copy
/// instead of repeating the nag in the same session.
library;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../design/tokens.dart';
import '../platform/open_url_stub.dart'
    if (dart.library.html) '../platform/open_url_web.dart';

class WebInstallBanner extends StatefulWidget {
  const WebInstallBanner({super.key});

  @override
  State<WebInstallBanner> createState() => _WebInstallBannerState();
}

class _WebInstallBannerState extends State<WebInstallBanner> {
  static const _kClickedKey = 'meza.web.install_banner_clicked';
  static const _apkUrl =
      'https://meza.brainpad.me/download/mezaam-latest.apk';

  bool _dismissed = false;
  bool _clicked = false;

  @override
  void initState() {
    super.initState();
    _loadState();
  }

  Future<void> _loadState() async {
    final prefs = await SharedPreferences.getInstance();
    if (mounted) {
      setState(() {
        _clicked = prefs.getBool(_kClickedKey) ?? false;
      });
    }
  }

  Future<void> _onDownload() async {
    openUrl(_apkUrl); // opens new tab on web, no-op on native
    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(_kClickedKey, true);
    if (mounted) setState(() => _clicked = true);
  }

  @override
  Widget build(BuildContext context) {
    if (!kIsWeb) return const SizedBox.shrink();
    if (_dismissed) return const SizedBox.shrink();

    return Container(
      decoration: BoxDecoration(
        color: MezaColors.surfaceRaised,
        border: Border(
          top: BorderSide(
            color: MezaColors.inkSubtle.withValues(alpha: 0.18),
          ),
        ),
      ),
      padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 10),
      child: SafeArea(
        top: false,
        child: Row(
          children: [
            // Icon pill
            Container(
              width: 38,
              height: 38,
              decoration: BoxDecoration(
                color: MezaColors.accentEmber.withValues(alpha: 0.14),
                borderRadius: BorderRadius.circular(10),
              ),
              child: const Icon(
                Icons.phone_android_rounded,
                color: MezaColors.accentEmber,
                size: 20,
              ),
            ),
            const SizedBox(width: 12),

            // Copy
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                mainAxisSize: MainAxisSize.min,
                children: [
                  Text(
                    _clicked
                        ? 'Downloading… open the APK to install'
                        : 'Get the full Mezaam experience',
                    style: MezaTypography.labelLarge.copyWith(
                      color: MezaColors.inkPrimary,
                    ),
                  ),
                  const SizedBox(height: 2),
                  Text(
                    _clicked
                        ? 'Voice replies · push alerts · offline memory'
                        : 'Voice replies, nudges & push alerts — Android app',
                    style: MezaTypography.bodySmall.copyWith(
                      color: MezaColors.inkMuted,
                      fontSize: 11,
                    ),
                  ),
                ],
              ),
            ),
            const SizedBox(width: 8),

            // Action
            if (!_clicked)
              GestureDetector(
                onTap: _onDownload,
                child: Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 14,
                    vertical: 8,
                  ),
                  decoration: BoxDecoration(
                    color: MezaColors.accentEmber,
                    borderRadius: BorderRadius.circular(20),
                  ),
                  child: Text(
                    '↓ APK',
                    style: MezaTypography.labelLarge.copyWith(
                      color: MezaColors.surfaceVoid,
                      fontSize: 13,
                    ),
                  ),
                ),
              )
            else
              const Icon(
                Icons.check_circle_outline_rounded,
                color: MezaColors.accentEmerald,
                size: 22,
              ),

            const SizedBox(width: 6),

            // Session dismiss
            GestureDetector(
              onTap: () => setState(() => _dismissed = true),
              child: const Padding(
                padding: EdgeInsets.all(4),
                child: Icon(
                  Icons.close_rounded,
                  color: MezaColors.inkSubtle,
                  size: 18,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
