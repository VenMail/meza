// Realtime TTS client — talks the Mezaam gateway relay (Cartesia
// Sonic primary → Kokoro fallback, keys stay server-side).
//
// Protocol (mirrors `core/gateway/src/tts_relay.rs`):
//
//   C→G  {"type":"speak","text":"...","voice":"sonic-english","speed":1.0}
//   G→C  {"type":"ready","backend":"cartesia"}
//   G→C  binary PCM (s16le, 24 kHz, mono)
//   G→C  {"type":"viseme","shape":"ahh","offset_ms":420,"duration_ms":80}
//   G→C  {"type":"complete"}
//   G→C  {"type":"error",...}
//   C→G  {"type":"cancel"}                (barge-in)
//
// Playback: PCM is collected into a WAV blob and handed to just_audio.
// Visemes arrive with absolute offsets from the start of playback, so
// the driver schedules them against a Stopwatch — real mouth sync,
// not the grapheme-paced fake we used before.

import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:crypto/crypto.dart';
import 'package:flutter/foundation.dart';
import 'package:just_audio/just_audio.dart';
import 'package:web_socket_channel/web_socket_channel.dart';

import '../companion/meza_speech.dart';
import '../companion/meza_visemes.dart';
import '../diag/voice_latency.dart';
import 'native_pcm_player.dart'
    if (dart.library.io) 'native_pcm_player_io.dart';
import 'tts_pcm_cache_stub.dart' if (dart.library.io) 'tts_pcm_cache_io.dart';
import 'web_pcm_player_stub.dart'
    if (dart.library.html) 'web_pcm_player_web.dart';

@immutable
class TimedViseme {
  final Viseme viseme;
  final int offsetMs;
  final int durationMs;
  const TimedViseme(this.viseme, this.offsetMs, this.durationMs);
}

class RtTtsClient {
  RtTtsClient({
    required String gatewayBaseUrl,
    this.voice = 'sonic-english',
    this.speed = 1.0,
    this.volume = 1.0,
    this.outputGain = 1.35,
    this.sampleRate = 24000,
  }) : _wsUrl = _wsFromBase(gatewayBaseUrl, '/v1/tts/stream');

  final String voice;
  final double speed;
  final double volume;
  final double outputGain;
  final int sampleRate;
  final String _wsUrl;

  late final AudioPlayer? _player = kIsWeb ? null : AudioPlayer();
  final NativePcmPlayer _nativePcm = NativePcmPlayer();
  WebSocketChannel? _ws;
  StreamSubscription<dynamic>? _wsSub;
  Timer? _visemeTimer;
  int _gen = 0;
  bool _disposed = false;

  /// Speak [text]. Returns true when relay audio plays successfully.
  /// If [driver] is supplied, real phoneme-aligned visemes drive the
  /// mouth during playback (Cartesia path) — or faked visemes on the
  /// Kokoro fallback (gateway emits those).
  Future<bool> speak(
    String text, {
    SpeechDriver? driver,
    bool faceTuckAtEnd = false,
    String? voice,
    VoidCallback? onPlaybackStart,
  }) async {
    if (_disposed || text.trim().isEmpty) return false;
    final myGen = ++_gen;
    await _teardownSocket();
    final requestedVoice = voice ?? this.voice;
    final cacheKey = _cacheKey(text, requestedVoice);

    final cached = await TtsPcmCache.read(cacheKey);
    if (cached != null && cached.isNotEmpty) {
      return _playPcmBytes(
        cached,
        text: text,
        driver: driver,
        faceTuckAtEnd: faceTuckAtEnd,
        gen: myGen,
        onPlaybackStart: onPlaybackStart,
      );
    }

    final pcm = BytesBuilder(copy: false);
    final visemes = <TimedViseme>[];
    final done = Completer<void>();
    String? backend;
    final streamNative = NativePcmPlayer.isAvailable;
    var nativeStarted = false;
    Stopwatch? nativeStartedAt;
    Future<void>? nativeMouth;
    var nativeBytesWritten = 0;

    try {
      _ws = WebSocketChannel.connect(Uri.parse(_wsUrl));
    } catch (e) {
      debugPrint('rt_tts: connect failed $e');
      return false;
    }

    _wsSub = _ws!.stream.listen((data) {
      if (_gen != myGen || _disposed) return;
      if (data is String) {
        final v = _safeJson(data);
        if (v == null) return;
        switch (v['type'] as String?) {
          case 'ready':
            backend = v['backend'] as String?;
          case 'viseme':
            final shape = v['shape'] as String? ?? 'rest';
            final offset = (v['offset_ms'] as num?)?.toInt() ?? 0;
            final dur = (v['duration_ms'] as num?)?.toInt() ?? 60;
            visemes.add(TimedViseme(_shapeFromName(shape), offset, dur));
          case 'complete':
            if (!done.isCompleted) done.complete();
          case 'error':
            debugPrint('rt_tts: backend error ${v['message']}');
            if (!done.isCompleted) done.complete();
        }
      } else if (data is List<int>) {
        if (pcm.isEmpty) VoiceLatencyTracker.instance.ttsFirstAudio();
        final chunk = Uint8List.fromList(data);
        pcm.add(chunk);
        if (streamNative) {
          final playbackChunk =
              outputGain <= 1 ? chunk : _applyPcmGain(chunk, outputGain);
          if (!nativeStarted) {
            nativeStarted = true;
            nativeStartedAt = Stopwatch()..start();
            onPlaybackStart?.call();
            unawaited(_nativePcm.start(
              sampleRate: sampleRate,
              volume: volume,
            ));
            if (driver != null) {
              nativeMouth = driver.speakText(
                text,
                faceTuckAtEnd: faceTuckAtEnd,
              );
            }
          }
          nativeBytesWritten += playbackChunk.length;
          unawaited(_nativePcm.write(playbackChunk));
        }
      }
    }, onError: (Object e) {
      debugPrint('rt_tts: ws error $e');
      if (!done.isCompleted) done.complete();
    }, onDone: () {
      if (!done.isCompleted) done.complete();
    });

    try {
      _ws!.sink.add(jsonEncode({
        'type': 'speak',
        'text': text,
        'voice': requestedVoice,
        'speed': speed,
      }));
    } catch (e) {
      debugPrint('rt_tts: send speak failed $e');
      await _teardownSocket();
      return false;
    }

    try {
      const synthTimeout =
          kIsWeb ? Duration(seconds: 12) : Duration(seconds: 30);
      await done.future.timeout(synthTimeout);
    } on TimeoutException {
      debugPrint('rt_tts: synth timeout');
    }
    if (_gen != myGen || _disposed) return false;

    final bytes = pcm.takeBytes();
    if (bytes.isEmpty) {
      debugPrint('rt_tts: no PCM from $backend');
      await _teardownSocket();
      return false;
    }
    unawaited(TtsPcmCache.write(cacheKey, bytes));
    if (streamNative && nativeStarted) {
      await _waitForNativeDrain(
        bytesWritten: nativeBytesWritten,
        startedAt: nativeStartedAt,
      );
      if (_gen == myGen && !_disposed) {
        if (faceTuckAtEnd) driver?.cancel();
        await nativeMouth;
        await _nativePcm.stop();
        VoiceLatencyTracker.instance.ttsComplete();
      }
      await _teardownSocket();
      return _gen == myGen && !_disposed;
    }

    // Server TTS PCM can arrive conservatively mastered. Apply a small
    // saturating gain before playback so "100%" in-app volume is actually
    // audible on phone speakers without relying on Android call volume.
    final playbackBytes =
        outputGain <= 1 ? bytes : _applyPcmGain(bytes, outputGain);
    final wav = _pcmToWav(playbackBytes, sampleRate: sampleRate);

    var played = false;
    try {
      if (driver != null && visemes.isNotEmpty) {
        _scheduleVisemes(driver, visemes, myGen);
      }
      if (kIsWeb) {
        onPlaybackStart?.call();
        played = await playWebPcm16(
          playbackBytes,
          sampleRate: sampleRate,
          volume: volume,
        );
      } else {
        await _player!.stop();
        await _player.setVolume(volume.clamp(0.0, 1.0).toDouble());
        await _player.setAudioSource(_BytesAudioSource(wav, 'audio/wav'));
        onPlaybackStart?.call();
        await _player.play();
        played = true;
      }
    } catch (e) {
      debugPrint('rt_tts: play error $e');
    } finally {
      _visemeTimer?.cancel();
      _visemeTimer = null;
    }

    if (faceTuckAtEnd && driver != null && _gen == myGen && !_disposed) {
      driver.cancel();
    }
    if (played) {
      VoiceLatencyTracker.instance.ttsComplete();
    }
    await _teardownSocket();
    return played;
  }

  Future<bool> _playPcmBytes(
    Uint8List bytes, {
    required String text,
    SpeechDriver? driver,
    required bool faceTuckAtEnd,
    required int gen,
    VoidCallback? onPlaybackStart,
  }) async {
    if (_disposed || _gen != gen || bytes.isEmpty) return false;
    final playbackBytes =
        outputGain <= 1 ? bytes : _applyPcmGain(bytes, outputGain);
    try {
      Future<void>? mouth;
      if (driver != null) {
        mouth = driver.speakText(text, faceTuckAtEnd: faceTuckAtEnd);
      }
      if (NativePcmPlayer.isAvailable) {
        await _nativePcm.start(sampleRate: sampleRate, volume: volume);
        onPlaybackStart?.call();
        await _nativePcm.write(playbackBytes);
        await _waitForNativeDrain(
          bytesWritten: playbackBytes.length,
          startedAt: Stopwatch()..start(),
        );
        await _nativePcm.stop();
      } else if (kIsWeb) {
        onPlaybackStart?.call();
        await playWebPcm16(
          playbackBytes,
          sampleRate: sampleRate,
          volume: volume,
        );
      } else {
        await _player!.stop();
        await _player.setVolume(volume.clamp(0.0, 1.0).toDouble());
        await _player.setAudioSource(
          _BytesAudioSource(
            _pcmToWav(playbackBytes, sampleRate: sampleRate),
            'audio/wav',
          ),
        );
        onPlaybackStart?.call();
        await _player.play();
      }
      await mouth;
      VoiceLatencyTracker.instance.ttsComplete();
      return true;
    } catch (e) {
      debugPrint('rt_tts: cached play error $e');
      return false;
    }
  }

  Future<void> stop() async {
    _gen++;
    _visemeTimer?.cancel();
    _visemeTimer = null;
    try {
      _ws?.sink.add(jsonEncode({'type': 'cancel'}));
    } catch (_) {}
    await _teardownSocket();
    try {
      if (kIsWeb) {
        await stopWebPcm16();
      } else {
        await _nativePcm.stop();
        await _player!.stop();
      }
    } catch (_) {}
  }

  Future<void> dispose() async {
    _disposed = true;
    await stop();
    try {
      if (kIsWeb) {
        await stopWebPcm16();
      } else {
        await _nativePcm.stop();
        await _player!.dispose();
      }
    } catch (_) {}
  }

  // ── internals ───────────────────────────────────────────────────────

  void _scheduleVisemes(
    SpeechDriver driver,
    List<TimedViseme> visemes,
    int gen,
  ) {
    final sw = Stopwatch()..start();
    var i = 0;
    _visemeTimer?.cancel();
    _visemeTimer = Timer.periodic(const Duration(milliseconds: 10), (t) {
      if (_gen != gen || _disposed) {
        t.cancel();
        return;
      }
      while (
          i < visemes.length && visemes[i].offsetMs <= sw.elapsedMilliseconds) {
        driver.cancel(); // drop any prior scheduled loop
        // Direct set — SpeechDriver exposes setViseme via the underlying
        // controller; use its public speak() path with a single event.
        driver.speak([VisemeEvent(visemes[i].viseme, visemes[i].durationMs)]);
        i++;
      }
      if (i >= visemes.length) t.cancel();
    });
  }

  Future<void> _teardownSocket() async {
    await _wsSub?.cancel();
    _wsSub = null;
    try {
      await _ws?.sink.close();
    } catch (_) {}
    _ws = null;
  }

  Future<void> _waitForNativeDrain({
    required int bytesWritten,
    required Stopwatch? startedAt,
  }) async {
    final totalMs = ((bytesWritten / 2) / sampleRate * 1000).round();
    final elapsed = startedAt?.elapsedMilliseconds ?? 0;
    final remaining = totalMs - elapsed + 160;
    if (remaining > 0) {
      await Future<void>.delayed(Duration(milliseconds: remaining));
    }
  }

  String _cacheKey(String text, String voice) {
    final normalizedText = text.trim().replaceAll(RegExp(r'\s+'), ' ');
    final raw = '$voice|$speed|$sampleRate|$normalizedText';
    return sha256.convert(utf8.encode(raw)).toString();
  }

  static Map<String, dynamic>? _safeJson(String s) {
    try {
      final v = jsonDecode(s);
      return v is Map<String, dynamic> ? v : null;
    } catch (_) {
      return null;
    }
  }

  static Viseme _shapeFromName(String name) {
    switch (name) {
      case 'ahh':
        return Viseme.ahh;
      case 'eee':
        return Viseme.eee;
      case 'ohh':
        return Viseme.ohh;
      case 'ooo':
        return Viseme.ooo;
      case 'fv':
        return Viseme.fv;
      case 'lnt':
        return Viseme.lnt;
      case 'mbp':
        return Viseme.mbp;
      case 'rest':
      default:
        return Viseme.rest;
    }
  }

  static Uint8List _pcmToWav(Uint8List pcm, {required int sampleRate}) {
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

    b.add(utf8.encode('RIFF'));
    u32le(totalLen);
    b.add(utf8.encode('WAVE'));
    b.add(utf8.encode('fmt '));
    u32le(16);
    u16le(1); // PCM
    u16le(1); // channels
    u32le(sampleRate);
    u32le(byteRate);
    u16le(2); // block align
    u16le(16); // bits per sample
    b.add(utf8.encode('data'));
    u32le(dataLen);
    b.add(pcm);
    return b.toBytes();
  }

  static Uint8List _applyPcmGain(Uint8List pcm, double gain) {
    final out = Uint8List(pcm.length);
    for (var i = 0; i + 1 < pcm.length; i += 2) {
      var sample = pcm[i] | (pcm[i + 1] << 8);
      if (sample & 0x8000 != 0) sample -= 0x10000;
      final boosted = (sample * gain).round().clamp(-32768, 32767);
      final encoded = boosted < 0 ? boosted + 0x10000 : boosted;
      out[i] = encoded & 0xff;
      out[i + 1] = (encoded >> 8) & 0xff;
    }
    return out;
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

/// StreamAudioSource backed by an in-memory byte array. just_audio ships
/// `BytesAudioSource` on some platforms; we define a portable one here
/// to keep the WAV blob self-contained.
class _BytesAudioSource extends StreamAudioSource {
  _BytesAudioSource(this._bytes, this._contentType);

  final Uint8List _bytes;
  final String _contentType;

  @override
  Future<StreamAudioResponse> request([int? start, int? end]) async {
    start ??= 0;
    end ??= _bytes.length;
    return StreamAudioResponse(
      sourceLength: _bytes.length,
      contentLength: end - start,
      offset: start,
      stream: Stream.value(_bytes.sublist(start, end)),
      contentType: _contentType,
    );
  }
}
