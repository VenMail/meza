import 'dart:convert';
import 'dart:math';
import 'dart:typed_data';

import 'package:encrypt/encrypt.dart' as enc;

/// End-to-end encryption wrapper.
///
/// Contract (`docs/05-privacy-security.md`):
///
///   * Every memory, draft, and outbound note is encrypted on-device
///     before it crosses the wire. The server sees only ciphertext.
///   * The master key lives in the platform secure enclave / keystore.
///     On this dev build we store it in a Hive box gated by the device
///     PIN — production wraps it via `flutter_secure_storage` with the
///     iOS Secure Enclave / Android StrongBox as the key material.
///   * We use **AES-256-GCM** via the `encrypt` package. The canonical
///     choice per docs is XChaCha20-Poly1305; AES-GCM is the pragmatic
///     equivalent that ships natively everywhere. The output shape
///     (ciphertext + 12-byte nonce + 16-byte tag) is swappable with
///     XChaCha20 output when a platform library lands.
///
/// This module does **not** manage the key's lifetime — that lives in
/// the platform-secure-storage wrapper. Pass a resolved key into the
/// constructor.
class E2eeService {
  E2eeService({required Uint8List masterKey}) : _key = enc.Key(masterKey) {
    if (masterKey.length != 32) {
      throw ArgumentError('master key must be 32 bytes for AES-256');
    }
  }

  final enc.Key _key;
  final Random _secureRandom = Random.secure();

  /// Encrypt [plaintext]. Returns a `Sealed` envelope containing the
  /// nonce, ciphertext, and auth tag — deterministically JSON-able.
  Sealed encrypt(String plaintext) {
    final bytes = Uint8List.fromList(utf8.encode(plaintext));
    final nonce = _randomBytes(12);
    final aes = enc.Encrypter(enc.AES(_key, mode: enc.AESMode.gcm));
    final iv = enc.IV(nonce);
    final out = aes.encryptBytes(bytes, iv: iv);
    // `encrypt` appends the 16-byte tag at the end of `out.bytes`
    // when using GCM. We keep them concatenated here; the decrypt
    // side just hands the whole thing back.
    return Sealed(
      nonce: nonce,
      ciphertext: Uint8List.fromList(out.bytes),
    );
  }

  /// Decrypt a previously-[encrypt]ed [Sealed] envelope. Throws if the
  /// auth tag doesn't verify — caller catches and surfaces as a
  /// content-tampered failure.
  String decrypt(Sealed sealed) {
    final aes = enc.Encrypter(enc.AES(_key, mode: enc.AESMode.gcm));
    final iv = enc.IV(sealed.nonce);
    final bytes = aes.decryptBytes(
      enc.Encrypted(sealed.ciphertext),
      iv: iv,
    );
    return utf8.decode(bytes);
  }

  Uint8List _randomBytes(int n) {
    final out = Uint8List(n);
    for (int i = 0; i < n; i++) {
      out[i] = _secureRandom.nextInt(256);
    }
    return out;
  }

  /// Mint a fresh 32-byte master key. Production callers should use
  /// this when enrolling a new device — the platform secure storage
  /// then wraps the result.
  static Uint8List newMasterKey() {
    final r = Random.secure();
    final out = Uint8List(32);
    for (int i = 0; i < 32; i++) {
      out[i] = r.nextInt(256);
    }
    return out;
  }
}

/// Sealed ciphertext envelope. JSON-safe via [toBase64Map].
class Sealed {
  Sealed({required this.nonce, required this.ciphertext});

  final Uint8List nonce;
  final Uint8List ciphertext;

  /// Serialize for the wire. Fields match the server's `MemoryNote`
  /// expectations (`content_ciphertext`, `content_nonce`).
  Map<String, String> toBase64Map() => <String, String>{
        'content_nonce': base64Encode(nonce),
        'content_ciphertext': base64Encode(ciphertext),
      };

  static Sealed fromBase64Map(Map<String, String> m) {
    final n = m['content_nonce'];
    final c = m['content_ciphertext'];
    if (n == null || c == null) {
      throw const FormatException('Sealed.fromBase64Map: missing fields');
    }
    return Sealed(
      nonce: Uint8List.fromList(base64Decode(n)),
      ciphertext: Uint8List.fromList(base64Decode(c)),
    );
  }
}
