import 'dart:typed_data';

class NativePcmPlayer {
  static bool get isAvailable => false;

  Future<void> start({
    required int sampleRate,
    required double volume,
  }) async {}

  Future<void> write(Uint8List bytes) async {}

  Future<void> setVolume(double volume) async {}

  Future<void> stop() async {}
}
