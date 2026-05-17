// Google OAuth 2.0 client — PKCE authorization code flow, with the
// `client_secret` kept behind the Mezaam gateway proxy.
//
// The client holds:
//   * a freshly generated PKCE verifier (per authorize flow)
//   * the `code` Google returns at the redirect_uri
//   * the `access_token` + `refresh_token` after exchange
//
// The gateway holds:
//   * `client_id` + `client_secret` (mezaam.com's OAuth app)
//   * the redirect URL Google will call back
//
// This class doesn't open a browser — the caller does that (e.g. via
// `url_launcher` or a platform-native web-auth session). Keeping the
// IO surface small makes this unit-testable and reusable from desktop.

import 'dart:convert';
import 'dart:math';
import 'dart:typed_data';

import 'package:crypto/crypto.dart';
import 'package:dio/dio.dart';

class GoogleOauthTokens {
  final String accessToken;
  final String refreshToken;
  final int expiresInSeconds;
  final String? email;
  final DateTime acquiredAt;

  const GoogleOauthTokens({
    required this.accessToken,
    required this.refreshToken,
    required this.expiresInSeconds,
    required this.acquiredAt,
    this.email,
  });

  /// True once the access token is within 60s of expiry — callers should
  /// refresh before using. Matches the buffer Google recommends in their
  /// OAuth sample clients.
  bool get needsRefresh => DateTime.now().isAfter(
        acquiredAt.add(Duration(seconds: expiresInSeconds - 60)),
      );
}

class GoogleOauthCallbackPoll {
  const GoogleOauthCallbackPoll({
    required this.status,
    required this.state,
    this.code,
    this.error,
    this.errorDescription,
  });

  final String status;
  final String state;
  final String? code;
  final String? error;
  final String? errorDescription;

  bool get isReady => status == 'ready' && (code?.isNotEmpty ?? false);
  bool get isError => status == 'error';

  factory GoogleOauthCallbackPoll.fromJson(Map<String, dynamic> json) {
    return GoogleOauthCallbackPoll(
      status: json['status'] as String? ?? 'pending',
      state: json['state'] as String? ?? '',
      code: json['code'] as String?,
      error: json['error'] as String?,
      errorDescription: json['error_description'] as String?,
    );
  }
}

class GoogleOauthClient {
  GoogleOauthClient({required this.gatewayBaseUrl, Dio? dio})
      : _dio = dio ?? Dio();

  final String gatewayBaseUrl;
  final Dio _dio;

  /// One-step: start the authorize flow. Returns the URL the caller
  /// should open in a browser + the verifier the caller must hold
  /// until the exchange step.
  Future<AuthorizeHandle> startAuthorize({
    String? loginHint,
    String? state,
  }) async {
    final verifier = _generatePkceVerifier();
    final challenge = _s256Challenge(verifier);
    final resp = await _dio.post<Map<String, dynamic>>(
      '$gatewayBaseUrl/v1/oauth/google/authorize',
      data: {
        'code_challenge': challenge,
        if (loginHint != null) 'login_hint': loginHint,
        if (state != null) 'state': state,
      },
      options: Options(responseType: ResponseType.json),
    );
    final url = resp.data!['authorization_url']! as String;
    return AuthorizeHandle(
      authorizationUrl: url,
      codeVerifier: verifier,
    );
  }

  /// Exchange a Google-issued auth code for access + refresh tokens.
  /// `verifier` must be the one paired with the challenge from
  /// [startAuthorize].
  Future<GoogleOauthTokens> exchange({
    required String code,
    required String verifier,
    String? redirectUri,
  }) async {
    final resp = await _dio.post<Map<String, dynamic>>(
      '$gatewayBaseUrl/v1/oauth/google/exchange',
      data: {
        'code': code,
        'code_verifier': verifier,
        if (redirectUri != null) 'redirect_uri': redirectUri,
      },
      options: Options(responseType: ResponseType.json),
    );
    final j = resp.data!;
    return GoogleOauthTokens(
      accessToken: j['access_token']! as String,
      refreshToken: j['refresh_token']! as String,
      expiresInSeconds: j['expires_in']! as int,
      email: j['email'] as String?,
      acquiredAt: DateTime.now(),
    );
  }

  /// Refresh an access token using the stored refresh_token. If Google
  /// rotated the refresh_token, the result contains the new one — the
  /// caller must persist it.
  Future<GoogleOauthTokens> refresh({
    required String refreshToken,
  }) async {
    final resp = await _dio.post<Map<String, dynamic>>(
      '$gatewayBaseUrl/v1/oauth/google/refresh',
      data: {'refresh_token': refreshToken},
      options: Options(responseType: ResponseType.json),
    );
    final j = resp.data!;
    final rotated = j['refresh_token'] as String?;
    return GoogleOauthTokens(
      accessToken: j['access_token']! as String,
      refreshToken: rotated ?? refreshToken,
      expiresInSeconds: j['expires_in']! as int,
      acquiredAt: DateTime.now(),
    );
  }

  /// Poll for a Google callback captured by the gateway under OAuth `state`.
  /// The app uses this as a second return path when Android shows the
  /// callback page but does not dispatch `mezaam://oauth-callback`.
  Future<GoogleOauthCallbackPoll> pollCallback({
    required String state,
  }) async {
    final resp = await _dio.post<Map<String, dynamic>>(
      '$gatewayBaseUrl/v1/oauth/google/poll',
      data: {'state': state},
      options: Options(responseType: ResponseType.json),
    );
    return GoogleOauthCallbackPoll.fromJson(
      resp.data ?? const <String, dynamic>{},
    );
  }

  /// RFC 7636 §4.1: 43..128 chars from the unreserved URL set. 64 bytes
  /// of entropy comfortably clears the floor.
  String _generatePkceVerifier() {
    final rng = Random.secure();
    final bytes = Uint8List.fromList(
      List<int>.generate(64, (_) => rng.nextInt(256)),
    );
    return base64UrlEncode(bytes).replaceAll('=', '');
  }

  /// S256: BASE64URL(SHA256(ASCII(verifier))).
  String _s256Challenge(String verifier) {
    final digest = sha256.convert(utf8.encode(verifier));
    return base64UrlEncode(digest.bytes).replaceAll('=', '');
  }
}

class AuthorizeHandle {
  final String authorizationUrl;
  final String codeVerifier;
  const AuthorizeHandle({
    required this.authorizationUrl,
    required this.codeVerifier,
  });
}
