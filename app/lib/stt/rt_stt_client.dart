// Realtime STT client — streams PCM over WebSocket to the Mezaam
// gateway relay, which proxies Speechmatics → Deepgram → Groq batch as
// a failover chain. The API keys never leave the server.
//
// Protocol (mirrors `core/gateway/src/stt_relay.rs`):
//
//   C→G  binary PCM chunks (s16le, 16kHz, mono, ~100ms each)
//   C→G  {"type":"end_of_audio"}
//   G→C  {"type":"ready","backend":"speechmatics|deepgram|groq"}
//   G→C  {"type":"partial","text":"..."}
//   G→C  {"type":"final","text":"...","is_endpoint":true}
//   G→C  {"type":"error","code":"...","message":"..."}

import 'dart:async';
import 'dart:convert';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:record/record.dart';
import 'package:web_socket_channel/web_socket_channel.dart';

@immutable
class SttEvent {
  final SttEventKind kind;
  final String text;
  final String? backend;
  final bool isEndpoint;
  final String? errorMessage;

  const SttEvent._({
    required this.kind,
    this.text = '',
    this.backend,
    this.isEndpoint = false,
    this.errorMessage,
  });

  factory SttEvent.ready(String? backend) =>
      SttEvent._(kind: SttEventKind.ready, backend: backend);
  factory SttEvent.partial(String text) =>
      SttEvent._(kind: SttEventKind.partial, text: text);
  factory SttEvent.finalResult(String text, {bool isEndpoint = false}) =>
      SttEvent._(
        kind: SttEventKind.finalResult,
        text: text,
        isEndpoint: isEndpoint,
      );
  factory SttEvent.error(String message) =>
      SttEvent._(kind: SttEventKind.error, errorMessage: message);
  factory SttEvent.closed() => const SttEvent._(kind: SttEventKind.closed);
}

enum SttEventKind { ready, partial, finalResult, error, closed }

class RtSttClient {
  RtSttClient({
    required String gatewayBaseUrl,
    this.language = 'en',
    this.sampleRate = 16000,
  }) : _wsUrl = _wsFromBase(gatewayBaseUrl, '/v1/stt/stream');

  final String language;
  final int sampleRate;
  final String _wsUrl;

  final _events = StreamController<SttEvent>.broadcast();
  final _amplitude = StreamController<double>.broadcast();

  WebSocketChannel? _ws;
  AudioRecorder? _recorder;
  StreamSubscription<Uint8List>? _pcmSub;
  StreamSubscription<dynamic>? _wsSub;
  bool _running = false;
  bool _closed = false;

  Stream<SttEvent> get events => _events.stream;

  /// dBFS (negative) computed locally from the same PCM we forward.
  /// Consumers drive the character bob and barge-in VAD off this — no
  /// second mic session.
  Stream<double> get amplitude => _amplitude.stream;

  bool get isRunning => _running;

  Future<void> start() async {
    if (_running || _closed) return;
    _running = true;

    _recorder = AudioRecorder();
    try {
      final granted = await _recorder!.hasPermission();
      if (!granted) {
        _events.add(SttEvent.error('mic-permission-denied'));
        _running = false;
        await _teardown();
        return;
      }
    } catch (e) {
      _events.add(SttEvent.error('mic-permission: $e'));
      _running = false;
      await _teardown();
      return;
    }

    try {
      _ws = WebSocketChannel.connect(
        Uri.parse('$_wsUrl?lang=$language&backend=auto'),
      );
    } catch (e) {
      _events.add(SttEvent.error('ws-connect: $e'));
      _running = false;
      await _teardown();
      return;
    }

    _wsSub = _ws!.stream.listen(
      _onWsFrame,
      onError: (Object e) => _events.add(SttEvent.error('ws: $e')),
      onDone: () {
        if (!_closed) _events.add(SttEvent.closed());
      },
    );

    try {
      final pcmStream = await _recorder!.startStream(
        RecordConfig(
          encoder: AudioEncoder.pcm16bits,
          sampleRate: sampleRate,
          numChannels: 1,
          bitRate: 256000,
          autoGain: true,
          echoCancel: true,
          noiseSuppress: true,
          streamBufferSize: sampleRate ~/ 10 * 2,
        ),
      );
      _pcmSub = pcmStream.listen(
        (chunk) {
          if (_closed) return;
          final bytes = chunk;
          _emitAmplitude(bytes);
          try {
            _ws?.sink.add(bytes);
          } catch (_) {
            // Backpressure: drop; the relay flushes at end_of_audio.
          }
        },
        onError: (Object e) => debugPrint('rt_stt: pcm error $e'),
      );
    } catch (e) {
      _events.add(SttEvent.error('record-start: $e'));
      _running = false;
      await _teardown();
    }
  }

  Future<void> stop() async {
    if (!_running || _closed) return;
    _running = false;
    try {
      await _recorder?.stop();
    } catch (_) {}
    await _pcmSub?.cancel();
    _pcmSub = null;
    try {
      _ws?.sink.add(jsonEncode({'type': 'end_of_audio'}));
    } catch (_) {}
  }

  Future<void> cancel() async {
    _running = false;
    try {
      _ws?.sink.add(jsonEncode({'type': 'cancel'}));
    } catch (_) {}
    await _teardown();
  }

  Future<void> dispose() async {
    _closed = true;
    await _teardown();
    if (!_events.isClosed) await _events.close();
    if (!_amplitude.isClosed) await _amplitude.close();
  }

  // ── internals ───────────────────────────────────────────────────────

  Future<void> _teardown() async {
    _running = false;
    try {
      await _recorder?.stop();
    } catch (_) {}
    await _pcmSub?.cancel();
    _pcmSub = null;
    _recorder?.dispose();
    _recorder = null;
    await _wsSub?.cancel();
    _wsSub = null;
    try {
      await _ws?.sink.close();
    } catch (_) {}
    _ws = null;
  }

  void _onWsFrame(dynamic data) {
    if (data is! String) return;
    Map<String, dynamic> v;
    try {
      v = jsonDecode(data) as Map<String, dynamic>;
    } catch (_) {
      return;
    }
    final type = v['type'] as String?;
    switch (type) {
      case 'ready':
        _events.add(SttEvent.ready(v['backend'] as String?));
      case 'backend':
        _events.add(SttEvent.ready(v['name'] as String?));
      case 'partial':
        _events.add(SttEvent.partial((v['text'] as String?) ?? ''));
      case 'final':
        _events.add(SttEvent.finalResult(
          (v['text'] as String?) ?? '',
          isEndpoint: (v['is_endpoint'] as bool?) ?? false,
        ));
      case 'error':
        _events.add(SttEvent.error(
          (v['message'] as String?) ?? (v['code'] as String?) ?? 'error',
        ));
    }
  }

  void _emitAmplitude(Uint8List bytes) {
    if (bytes.length < 2) return;
    final view = ByteData.sublistView(bytes);
    final sampleCount = bytes.length ~/ 2;
    if (sampleCount == 0) return;
    double sumSq = 0;
    for (var i = 0; i < sampleCount; i++) {
      final s = view.getInt16(i * 2, Endian.little).toDouble() / 32768.0;
      sumSq += s * s;
    }
    final rms = math.sqrt(sumSq / sampleCount).clamp(1e-6, 1.0);
    final dBFS = 20.0 * (math.log(rms) / math.ln10);
    if (_amplitude.isClosed) return;
    _amplitude.add(dBFS);
  }

  static String _wsFromBase(String base, String path) {
    Uri u;
    try {
      u = Uri.parse(base);
    } catch (_) {
      return 'ws://127.0.0.1:8080$path';
    }
    final scheme = switch (u.scheme) {
      'https' => 'wss',
      'http' => 'ws',
      'wss' => 'wss',
      'ws' => 'ws',
      _ => 'wss',
    };
    final port = u.hasPort ? ':${u.port}' : '';
    return '$scheme://${u.host}$port$path';
  }
}
