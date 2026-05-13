import 'package:connectivity_plus/connectivity_plus.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../mail/gateway_mail_api.dart';
import '../mail/mail_store.dart';
import '../mail/sync_engine.dart';
import 'dto.dart';
import 'gateway_client.dart';

/// Base URL for the gateway. Resolved at compile time via
/// `--dart-define=MEZAAM_GATEWAY_URL=https://...`.
///
/// Production default: `https://api.brainpad.me` — the Brainpad
/// hosted gateway. Override when running against a local dev server:
///
///   flutter run --dart-define=MEZAAM_GATEWAY_URL=http://10.0.2.2:8080
///
/// (10.0.2.2 is the Android emulator's alias for the host machine.)
final gatewayBaseUrlProvider = Provider<String>((ref) {
  return const String.fromEnvironment(
    'MEZAAM_GATEWAY_URL',
    defaultValue: 'https://api.brainpad.me',
  );
});

/// The single [GatewayClient] for the app. Stateless over its lifetime;
/// swapping it out (e.g. changing base URL in settings) invalidates the
/// derived providers below.
final gatewayClientProvider = Provider<GatewayClient>((ref) {
  return GatewayClient(baseUrl: ref.watch(gatewayBaseUrlProvider));
});

/// Current user's opaque id. Client-issued; no PII on the wire.
final currentUserIdProvider = Provider<String>((ref) {
  throw UnimplementedError(
    'currentUserIdProvider must be overridden at app root via ProviderScope',
  );
});

/// Polls the scheduler for a nudge on demand. Returns `null` when the
/// scheduler says silence (the common case) — callers MUST treat that
/// as "do nothing," not as an error.
final nextNudgeProvider =
    FutureProvider.autoDispose<NudgeCandidate?>((ref) async {
  final client = ref.watch(gatewayClientProvider);
  final userId = ref.watch(currentUserIdProvider);
  return client.nudgeNext(userId: userId);
});

/// Current user's pending outreach drafts. Updated via `ref.refresh()`
/// after any draft/approve/dispatch/discard action.
final pendingDraftsProvider =
    FutureProvider.autoDispose<List<Draft>>((ref) async {
  final client = ref.watch(gatewayClientProvider);
  final userId = ref.watch(currentUserIdProvider);
  return client.outreachPending(userId: userId);
});

/// Offline-first local mail cache. Process-wide singleton — opens the
/// SQLite file once and keeps it hot. Readers use the store directly
/// for list / search; writers enqueue into its `outbound_queue`.
final mailStoreProvider = FutureProvider<MailStore>((ref) async {
  return MailStore.open();
});

/// Provider-backed bridge that drains local outbound mail actions through
/// the gateway and hydrates the encrypted/offline mail cache from deltas.
final mailSyncEngineProvider = FutureProvider<SyncEngine>((ref) async {
  final store = await ref.watch(mailStoreProvider.future);
  final client = ref.watch(gatewayClientProvider);
  final userId = ref.watch(currentUserIdProvider);
  return SyncEngine(store, GatewayMailApi(client, userId));
});

/// Network connectivity state. Uses connectivity_plus to detect
/// WiFi, mobile data, or offline state.
final connectivityProvider = StreamProvider<List<ConnectivityResult>>((ref) {
  return Connectivity().onConnectivityChanged;
});

/// Combined online status — true if any connection available, false if none.
/// Checks if any result in the list is not ConnectivityResult.none.
final isOnlineProvider = Provider<bool>((ref) {
  final results = ref.watch(connectivityProvider).valueOrNull;
  if (results == null || results.isEmpty) {
    return true; // Assume online when unknown
  }
  return results.any((r) => r != ConnectivityResult.none);
});
