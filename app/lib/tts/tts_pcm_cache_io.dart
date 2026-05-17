import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:crypto/crypto.dart';
import 'package:path_provider/path_provider.dart';

class TtsPcmCache {
  static Future<Uint8List?> read(String key) async {
    final file = await _fileFor(key);
    if (!await file.exists()) return null;
    return file.readAsBytes();
  }

  static Future<void> write(String key, Uint8List bytes) async {
    if (bytes.isEmpty) return;
    final file = await _fileFor(key);
    await file.parent.create(recursive: true);
    await file.writeAsBytes(bytes, flush: false);
  }

  static Future<File> _fileFor(String key) async {
    final root = await getApplicationSupportDirectory();
    final digest = sha256.convert(utf8.encode(key)).toString();
    return File('${root.path}/mezaam/tts/$digest.pcm');
  }
}
