import 'dart:convert';
import 'dart:typed_data';

import 'package:crypto/crypto.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../privacy/e2ee.dart';

class MailCacheCrypto {
  MailCacheCrypto._(this._key, this.degradedStorage)
      : _e2ee = E2eeService(masterKey: _key),
        _hmac = Hmac(sha256, _key);

  final Uint8List _key;
  final E2eeService _e2ee;
  final Hmac _hmac;

  /// True when the key had to fall back to preview local preferences.
  final bool degradedStorage;

  static const _keyName = 'meza.mail.cache.key.v1';
  static const _prefix = 'enc:v1:';
  static const _secure = FlutterSecureStorage(
    aOptions: AndroidOptions(
      encryptedSharedPreferences: true,
      resetOnError: true,
    ),
    webOptions: WebOptions(
      dbName: 'mezaam_secure',
      publicKey: 'mezaam_secure_mail_cache',
    ),
  );

  static Future<MailCacheCrypto> open() async {
    WidgetsFlutterBinding.ensureInitialized();
    final SharedPreferences? prefs;
    try {
      prefs = await SharedPreferences.getInstance();
    } catch (_) {
      return MailCacheCrypto._(E2eeService.newMasterKey(), true);
    }
    var degraded = false;
    String? encoded;
    try {
      encoded = await _secure.read(key: _keyName);
    } catch (_) {
      encoded = null;
    }
    encoded ??= prefs.getString(_keyName);
    if (encoded == null || encoded.isEmpty) {
      encoded = base64Encode(E2eeService.newMasterKey());
      try {
        await _secure.write(key: _keyName, value: encoded);
        await prefs.remove(_keyName);
      } catch (_) {
        degraded = true;
        await prefs.setString(_keyName, encoded);
      }
    } else if (prefs.containsKey(_keyName)) {
      try {
        await _secure.write(key: _keyName, value: encoded);
        await prefs.remove(_keyName);
      } catch (_) {
        degraded = true;
      }
    }

    final key = Uint8List.fromList(base64Decode(encoded));
    return MailCacheCrypto._(key, degraded);
  }

  static Future<void> clearKey() async {
    try {
      await _secure.delete(key: _keyName);
    } catch (_) {
      // Preview platforms may not expose secure storage.
    }
    try {
      final prefs = await SharedPreferences.getInstance();
      await prefs.remove(_keyName);
    } catch (_) {
      // Unit tests without plugin registration use an in-memory key only.
    }
  }

  bool isProtected(Object? value) =>
      value is String && value.startsWith(_prefix);

  String protect(String value) {
    if (value.isEmpty || value.startsWith(_prefix)) return value;
    final sealed = _e2ee.encrypt(value);
    return '$_prefix${base64Encode(sealed.nonce)}:${base64Encode(sealed.ciphertext)}';
  }

  String unprotect(Object? value) {
    final text = value as String? ?? '';
    if (!text.startsWith(_prefix)) return text;
    final body = text.substring(_prefix.length);
    final parts = body.split(':');
    if (parts.length != 2) return '';
    try {
      return _e2ee.decrypt(
        Sealed(
          nonce: Uint8List.fromList(base64Decode(parts[0])),
          ciphertext: Uint8List.fromList(base64Decode(parts[1])),
        ),
      );
    } catch (_) {
      return '';
    }
  }

  List<String> searchTokens(Iterable<String> values) {
    final terms = <String>{};
    for (final value in values) {
      terms.addAll(_plainTerms(value));
    }
    final out = terms.map(_tokenDigest).toList(growable: false)..sort();
    return out;
  }

  List<String> queryTokens(String query) => searchTokens([query]);

  Iterable<String> _plainTerms(String value) sync* {
    final lower = value.toLowerCase();
    for (final match
        in RegExp(r'[a-z0-9][a-z0-9._%+\-]{1,}').allMatches(lower)) {
      final term = match.group(0);
      if (term == null || term.length > 96) continue;
      yield term;
      if (term.contains('@')) {
        for (final part in term.split(RegExp(r'[@._+\-]'))) {
          if (part.length >= 2) yield part;
        }
      }
    }
  }

  String _tokenDigest(String term) =>
      base64UrlEncode(_hmac.convert(utf8.encode(term)).bytes)
          .replaceAll('=', '');
}
