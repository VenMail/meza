// Local notifications for new mail — the "ping" users expect.
//
// Design:
//
//   * One channel, "new_mail" (Android notification channel). Sound,
//     vibration, importance: HIGH — because we only fire this for
//     triaged-loved-ones mail, not the long tail.
//
//   * Grouped by thread. If Mom sends three messages in ten minutes,
//     the user gets one grouped notification summarising the thread.
//
//   * Respect quiet hours: 21:00 → 07:00 local time. Low-importance
//     delivery during those hours (no sound/vibration, just a badge)
//     unless the triage verdict is urgent.
//
//   * Works offline: notifications are synthesised entirely from the
//     local sqflite mail store, without calling the gateway.
//
// Integration:
//
//   * `MailNotificationService.init()` one-time at app start.
//   * `notifyNewMessage(...)` called by the sync engine whenever a
//     fresh `MessageEnvelope` with a LovedOnes / Personal / Important
//     triage verdict lands.
//   * `cancelThread(threadId)` called when the user opens the
//     corresponding thread — clears the grouped notification.

import 'package:flutter/foundation.dart';

// flutter_local_notifications does not support web. Guard every call
// with kIsWeb so the web build compiles without pulling in platform
// channels that don't exist in the browser.
import 'package:flutter_local_notifications/flutter_local_notifications.dart';

import '../mail/mail_store.dart';

class MailNotificationService {
  MailNotificationService._();

  static final _plugin = FlutterLocalNotificationsPlugin();
  static bool _ready = false;

  /// One-time setup. Call from main() after `WidgetsFlutterBinding.ensureInitialized`.
  /// Idempotent — safe to call repeatedly. No-op on web.
  static Future<void> init() async {
    if (kIsWeb || _ready) return;
    try {
      const android = AndroidInitializationSettings('@mipmap/ic_launcher');
      const darwin = DarwinInitializationSettings(
        requestAlertPermission: false,
        requestBadgePermission: false,
        requestSoundPermission: false,
      );
      const settings = InitializationSettings(
        android: android,
        iOS: darwin,
        macOS: darwin,
      );
      await _plugin.initialize(settings);

      // Android notification channel registration — required on 8.0+
      // for any notifications to show at all.
      final androidImpl = _plugin
          .resolvePlatformSpecificImplementation<
              AndroidFlutterLocalNotificationsPlugin>();
      await androidImpl?.createNotificationChannel(
        const AndroidNotificationChannel(
          _kChannelId,
          'New mail',
          description: 'When someone who matters reaches out.',
          importance: Importance.high,
          playSound: true,
        ),
      );

      _ready = true;
    } catch (e, st) {
      debugPrint('mail_notifications: init failed: $e\n$st');
      _ready = false;
    }
  }

  /// Request permission to post notifications. No-op on web.
  static Future<bool> requestPermission() async {
    if (kIsWeb) return false;
    if (!_ready) await init();
    final android = _plugin.resolvePlatformSpecificImplementation<
        AndroidFlutterLocalNotificationsPlugin>();
    final ios = _plugin.resolvePlatformSpecificImplementation<
        IOSFlutterLocalNotificationsPlugin>();
    final granted = await android?.requestNotificationsPermission();
    final iosGranted = await ios?.requestPermissions(
      alert: true, badge: true, sound: true,
    );
    return (granted ?? true) || (iosGranted ?? true);
  }

  /// Show (or update) a notification for a newly arrived message.
  /// No-op on web.
  static Future<void> notifyNewMessage(
    MessageEnvelope m, {
    required String displayName,
    required bool urgent,
  }) async {
    if (kIsWeb) return;
    if (!_ready) await init();
    if (!_ready) return;

    final now = DateTime.now();
    final isQuiet = now.hour >= 21 || now.hour < 7;
    final lowImportance = isQuiet && !urgent;

    final id = _stableIdForThread(m.threadId);
    final title = displayName;
    final body = m.subject.isNotEmpty ? m.subject : m.bodyPreview;

    final androidDetails = AndroidNotificationDetails(
      _kChannelId,
      'New mail',
      channelDescription: 'When someone who matters reaches out.',
      importance: lowImportance ? Importance.low : Importance.high,
      priority: lowImportance ? Priority.low : Priority.high,
      groupKey: 'meza.new_mail',
      category: AndroidNotificationCategory.email,
      styleInformation: BigTextStyleInformation(
        body,
        contentTitle: title,
        summaryText: 'Meza',
      ),
      playSound: !lowImportance,
    );

    final darwin = DarwinNotificationDetails(
      presentAlert: !lowImportance,
      presentBadge: true,
      presentSound: !lowImportance,
      threadIdentifier: m.threadId,
    );

    try {
      await _plugin.show(
        id,
        title,
        body,
        NotificationDetails(
          android: androidDetails,
          iOS: darwin,
          macOS: darwin,
        ),
        payload: 'thread:${m.threadId}',
      );
    } catch (e) {
      debugPrint('mail_notifications: show failed: $e');
    }
  }

  /// Clear a thread's notification once the user opens it in-app.
  static Future<void> cancelThread(String threadId) async {
    if (kIsWeb || !_ready) return;
    await _plugin.cancel(_stableIdForThread(threadId));
  }

  /// Clear all Mezaam notifications (used on logout / forget-all).
  static Future<void> cancelAll() async {
    if (kIsWeb || !_ready) return;
    await _plugin.cancelAll();
  }

  static int _stableIdForThread(String threadId) {
    var h = 0;
    for (final c in threadId.codeUnits) {
      h = ((h << 5) - h + c) & 0x7fffffff;
    }
    return h;
  }
}

const _kChannelId = 'meza.new_mail';
