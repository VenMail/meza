import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/privacy/e2ee.dart';

void main() {
  group('E2eeService', () {
    test('encrypt / decrypt round-trips', () {
      final key = E2eeService.newMasterKey();
      final svc = E2eeService(masterKey: key);
      final sealed = svc.encrypt('sarah: the book arrived today.');
      final back = svc.decrypt(sealed);
      expect(back, 'sarah: the book arrived today.');
    });

    test('wrong key cannot decrypt', () {
      final svc1 = E2eeService(masterKey: E2eeService.newMasterKey());
      final svc2 = E2eeService(masterKey: E2eeService.newMasterKey());
      final sealed = svc1.encrypt('quiet.');
      expect(() => svc2.decrypt(sealed), throwsA(isA<Object>()));
    });

    test('Sealed round-trips through base64 JSON map', () {
      final svc = E2eeService(masterKey: E2eeService.newMasterKey());
      final sealed = svc.encrypt('something small');
      final m = sealed.toBase64Map();
      // Matches the server wire shape for MemoryNote.
      expect(m.keys.toSet(), {'content_nonce', 'content_ciphertext'});
      // Legal base64 — decoding must not throw.
      expect(() => base64Decode(m['content_nonce']!), returnsNormally);
      expect(() => base64Decode(m['content_ciphertext']!), returnsNormally);
      final round = Sealed.fromBase64Map(m);
      expect(svc.decrypt(round), 'something small');
    });

    test('wrong key length is rejected at construction', () {
      expect(
        () => E2eeService(masterKey: E2eeService.newMasterKey().sublist(0, 16)),
        throwsArgumentError,
      );
    });

    test('distinct encrypt calls use a fresh nonce', () {
      final svc = E2eeService(masterKey: E2eeService.newMasterKey());
      final a = svc.encrypt('same');
      final b = svc.encrypt('same');
      // Nonce randomness → ciphertexts differ even for identical plaintext.
      expect(a.ciphertext, isNot(b.ciphertext));
    });
  });
}
