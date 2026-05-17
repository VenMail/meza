import 'dart:io';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

class NativePcmPlayer {
  static const _channel = MethodChannel('mezaam/audio_pcm');

  static bool get isAvailable => !kIsWeb && Platform.isAndroid;

  Future<void> start({
    required int sampleRate,
    required double volume,
  }) async {
    if (!isAvailable) return;
    await _channel.invokeMethod<void>('start', <String, Object?>{
      'sampleRate': sampleRate,
      'volume': volume.clamp(0.0, 1.0).toDouble(),
    });
  }

  Future<void> write(Uint8List bytes) async {
    if (!isAvailable || bytes.isEmpty) return;
    await _channel.invokeMethod<void>('write', bytes);
  }

  Future<void> setVolume(double volume) async {
    if (!isAvailable) return;
    await _channel.invokeMethod<void>('setVolume', volume.clamp(0.0, 1.0));
  }

  Future<void> stop() async {
    if (!isAvailable) return;
    await _channel.invokeMethod<void>('stop');
  }
}
