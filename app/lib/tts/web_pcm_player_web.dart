// ignore_for_file: avoid_web_libraries_in_flutter, deprecated_member_use

import 'dart:async';
import 'dart:convert';
import 'dart:html' as html;
import 'dart:typed_data';

html.AudioElement? _activeElement;
String? _activeObjectUrl;

Future<void> primeWebPcmAudio() async {
  try {
    final wav = _pcmToWav(Uint8List(2), sampleRate: 24000);
    final blob = html.Blob(<Object>[wav], 'audio/wav');
    final url = html.Url.createObjectUrlFromBlob(blob);
    final element = html.AudioElement()
      ..src = url
      ..preload = 'auto'
      ..volume = 0
      ..style.display = 'none';
    html.document.body?.append(element);
    await element.play().timeout(
          const Duration(milliseconds: 500),
          onTimeout: () {},
        );
    element.remove();
    html.Url.revokeObjectUrl(url);
  } catch (_) {
    // The caller will fall back to speechSynthesis if actual playback fails.
  }
}

Future<bool> playWebPcm16(
  Uint8List pcm, {
  required int sampleRate,
  double volume = 1.0,
}) async {
  if (pcm.isEmpty) return false;
  await stopWebPcm16();
  final sampleCount = pcm.length ~/ 2;
  if (sampleCount == 0) return false;

  return _playViaAudioElement(pcm, sampleRate, sampleCount, volume);
}

Future<void> stopWebPcm16() async {
  final element = _activeElement;
  _activeElement = null;
  try {
    element?.pause();
    element?.removeAttribute('src');
    element?.remove();
    element?.load();
  } catch (_) {}

  final url = _activeObjectUrl;
  _activeObjectUrl = null;
  if (url != null) {
    try {
      html.Url.revokeObjectUrl(url);
    } catch (_) {}
  }
}

Future<bool> _playViaAudioElement(
  Uint8List pcm,
  int sampleRate,
  int sampleCount,
  double volume,
) async {
  final wav = _pcmToWav(pcm, sampleRate: sampleRate);
  final blob = html.Blob(<Object>[wav], 'audio/wav');
  final url = html.Url.createObjectUrlFromBlob(blob);
  final element = html.AudioElement()
    ..src = url
    ..preload = 'auto'
    ..autoplay = true
    ..volume = volume.clamp(0.0, 1.0).toDouble();
  element.style.display = 'none';
  html.document.body?.append(element);
  _activeObjectUrl = url;
  _activeElement = element;

  try {
    await element.play();
    final durationMs = ((sampleCount / sampleRate) * 1000).ceil();
    await element.onEnded.first.timeout(
      Duration(milliseconds: durationMs + 1500),
      onTimeout: () => html.Event('timeout'),
    );
    return true;
  } catch (_) {
    return false;
  } finally {
    if (identical(_activeElement, element)) {
      _activeElement = null;
    }
    if (_activeObjectUrl == url) {
      _activeObjectUrl = null;
    }
    try {
      element.remove();
    } catch (_) {}
    try {
      html.Url.revokeObjectUrl(url);
    } catch (_) {}
  }
}

Uint8List _pcmToWav(Uint8List pcm, {required int sampleRate}) {
  final byteRate = sampleRate * 2;
  final dataLen = pcm.length;
  final totalLen = 36 + dataLen;
  final b = BytesBuilder();
  void u32le(int v) {
    b.addByte(v & 0xff);
    b.addByte((v >> 8) & 0xff);
    b.addByte((v >> 16) & 0xff);
    b.addByte((v >> 24) & 0xff);
  }

  void u16le(int v) {
    b.addByte(v & 0xff);
    b.addByte((v >> 8) & 0xff);
  }

  b.add(ascii.encode('RIFF'));
  u32le(totalLen);
  b.add(ascii.encode('WAVE'));
  b.add(ascii.encode('fmt '));
  u32le(16);
  u16le(1);
  u16le(1);
  u32le(sampleRate);
  u32le(byteRate);
  u16le(2);
  u16le(16);
  b.add(ascii.encode('data'));
  u32le(dataLen);
  b.add(pcm);
  return b.toBytes();
}
