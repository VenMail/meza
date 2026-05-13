// Real Google sign-in for Mezaam (Venmail-relay variant).
//
// Flow:
//
//   1. Client generates PKCE verifier + S256 challenge.
//   2. `POST /v1/oauth/google/authorize {code_challenge, login_hint}`
//      → gateway returns a Google consent URL with Venmail's
//      `client_id` baked in.
//   3. [flutter_web_auth_2] opens the URL in a platform sign-in
//      session (SFAuthenticationSession on iOS / Chrome Custom Tabs
//      on Android) and waits for the `mezaam://oauth-callback` deep
//      link to return.
//   4. Client extracts `code` from the redirect URL.
//   5. `POST /v1/oauth/google/exchange {code, code_verifier}` → the
//      gateway finishes the exchange using Venmail's `client_secret`
//      and returns `{access_token, refresh_token, email, ...}`.
//   6. Tokens go into [FlutterSecureStorage]; the connected email is
//      returned to the onboarding UI for display.
//
// Failure modes:
//
//   * User cancels the web-auth window → `CanceledByUser` exception.
//     Onboarding catches and shows "Sign-in cancelled".
//   * Gateway unreachable → `GatewayException` (shown as a retry
//     prompt). The Android/Windows bundle points at
//     `https://api.brainpad.me` by default via the
//     `MEZAAM_GATEWAY_URL` compile-time define.
//   * Google returns `redirect_uri_mismatch` → something wasn't added
//     to Venmail's Google project. The operator needs to add
//     `https://api.brainpad.me/v1/oauth/google/callback` in the
//     Google Cloud Console; see
//     `docs/runbooks/venmail-oauth-setup.md`.

import 'dart:async';
import 'dart:convert';
import 'dart:math';

import 'package:flutter/foundation.dart';
import 'package:flutter_web_auth_2/flutter_web_auth_2.dart';

import '../mail/oauth_google_client.dart';
import '../mail/token_store.dart';
import '../mail/web_oauth_stub.dart'
    if (dart.library.html) '../mail/web_oauth_web.dart';
import 'onboarding_flow.dart';

/// Deep-link scheme the Android/Windows clients register for OAuth
/// returns. Must match the `android:scheme` in AndroidManifest.xml
/// and the gateway's registered redirect URI's path.
const _kCallbackScheme = 'mezaam';
const _kCallbackHost = 'oauth-callback';

class GoogleSignInService {
  GoogleSignInService({
    required this.oauthClient,
    required this.tokens,
  });

  final GoogleOauthClient oauthClient;
  final TokenStore tokens;

  /// Run the full sign-in flow. Returns a [MailConnectResult.success]
  /// with the signed-in email on success, or a
  /// [MailConnectResult.failure] with a human-readable message on
  /// anything that went wrong.
  Future<MailConnectResult> signIn() async {
    try {
      // Step 1-2: ask the gateway for a consent URL.
      final state = _generateOauthState();
      final handle = await oauthClient.startAuthorize(state: state);

      // Step 3: obtain the authorization code.
      String code;
      if (kIsWeb) {
        // Web: open popup, get code via postMessage.
        final webCallback = await signInWithGooglePopup(
          handle.authorizationUrl,
        );
        if (webCallback == null) {
          return const MailConnectResult.failure(
              'Sign-in cancelled or timed out.');
        }
        if (webCallback.state != state) {
          return const MailConnectResult.failure(
            'Sign-in response did not match this device session. Try again.',
          );
        }
        if (webCallback.error != null) {
          return MailConnectResult.failure(
            _explainGoogleError(webCallback.error!, null),
          );
        }
        code = webCallback.code ?? '';
        if (code.isEmpty) {
          return const MailConnectResult.failure(
            'Google returned no authorization code.',
          );
        }
      } else {
        // Mobile / desktop: platform auth session.
        final redirectUrl = await FlutterWebAuth2.authenticate(
          url: handle.authorizationUrl,
          callbackUrlScheme: _kCallbackScheme,
          options: const FlutterWebAuth2Options(
            timeout: 300,
            preferEphemeral: true,
          ),
        );
        final uri = Uri.parse(redirectUrl);
        if (uri.host != _kCallbackHost) {
          return MailConnectResult.failure(
            'Unexpected redirect: ${uri.host}. If this keeps happening, '
            'check the Google Cloud console redirect URI.',
          );
        }
        if (uri.queryParameters['state'] != state) {
          return const MailConnectResult.failure(
            'Sign-in response did not match this device session. Try again.',
          );
        }
        final err = uri.queryParameters['error'];
        if (err != null) {
          return MailConnectResult.failure(
            _explainGoogleError(err, uri.queryParameters['error_description']),
          );
        }
        code = uri.queryParameters['code'] ?? '';
        if (code.isEmpty) {
          return const MailConnectResult.failure(
            'Google returned no authorization code.',
          );
        }
      }

      // Step 5: exchange (common path for web + mobile).
      final tokens = await oauthClient.exchange(
        code: code,
        verifier: handle.codeVerifier,
      );
      final email = tokens.email?.trim();
      if (email == null || email.isEmpty) {
        return const MailConnectResult.failure(
          'Google signed in, but did not return the account email. Try again.',
        );
      }

      // Step 6: persist.
      await this.tokens.write(
            accessToken: tokens.accessToken,
            refreshToken: tokens.refreshToken,
            email: email,
          );

      return MailConnectResult.success(email);
    } on TimeoutException {
      return const MailConnectResult.failure(
        'The sign-in window timed out. Try again.',
      );
    } catch (e) {
      final s = e.toString();
      if (s.contains('CanceledByUser') || s.contains('CANCELED')) {
        return const MailConnectResult.failure('Sign-in cancelled.');
      }
      return MailConnectResult.failure(_humanise(s));
    }
  }

  /// Read the stored access token (after a successful sign-in).
  String? readAccessToken() => tokens.readAccessToken();

  /// Read the stored refresh token.
  String? readRefreshToken() => tokens.readRefreshToken();

  /// Read the connected account's email address.
  String? readConnectedEmail() => tokens.readEmail();

  /// Revoke locally — blows away stored tokens. (A full revoke-at-
  /// Google call is a server-side concern the gateway owns.)
  Future<void> signOut() => tokens.clear();

  String _generateOauthState() {
    final rng = Random.secure();
    final bytes = List<int>.generate(24, (_) => rng.nextInt(256));
    return base64UrlEncode(bytes).replaceAll('=', '');
  }

  String _explainGoogleError(String err, String? desc) {
    switch (err) {
      case 'access_denied':
        return "Meza didn't get permission to read your mail.";
      case 'redirect_uri_mismatch':
        return "The server's redirect URL isn't registered with "
            'Google. Ask the admin to add '
            'https://api.brainpad.me/v1/oauth/google/callback '
            'to the Google Cloud OAuth client.';
      case 'invalid_client':
        return 'The Google client is misconfigured. '
            'Ask the admin to check the gateway env.';
      default:
        return desc?.isNotEmpty == true
            ? '$err: $desc'
            : 'Google returned: $err';
    }
  }

  String _humanise(String s) {
    if (s.contains('SocketException')) {
      return "No network. Try again when you're online.";
    }
    if (s.contains('HandshakeException')) {
      return "Couldn't establish a secure connection. Check the "
          'system time and try again.';
    }
    return 'Sign-in failed. Check your connection and try again.';
  }
}
