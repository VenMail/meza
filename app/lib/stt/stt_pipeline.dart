// Mezaam STT pipeline — realtime streaming edition.
//
// Threads partial + final transcripts from the gateway relay into the
// app's state machine. Finals are classified by [LocalClassifier];
// anything the classifier cannot confidently resolve becomes a
// [ConversationIntent].
//
// UI contract (use via [SttPipeline.stateStream]):
//   idle          → show mic button, character in default mood
//   listening     → character in listening pose, amplitude drives bob,
//                   [partialTranscript] updates live for captions
//   processing    → character in thinking pose, contextLabel shown
//   result        → intent emitted on [intentStream], back to idle
//
// Caller owns the mic button gesture; pipeline owns everything after
// recordStart() / recordStop().

import 'dart:async';

import 'package:flutter/foundation.dart';

import '../diag/voice_latency.dart';
import '../intent/intent_model.dart';
import 'local_classifier.dart';
import 'rt_stt_client.dart';

enum SttPhase { idle, listening, processing }

@immutable
class SttPipelineState {
  final SttPhase phase;
  final String? contextLabel;
  final double amplitude;
  final String partialTranscript;
  final String? backend;

  const SttPipelineState({
    this.phase = SttPhase.idle,
    this.contextLabel,
    this.amplitude = 0,
    this.partialTranscript = '',
    this.backend,
  });

  SttPipelineState copyWith({
    SttPhase? phase,
    String? contextLabel,
    bool clearLabel = false,
    double? amplitude,
    String? partialTranscript,
    String? backend,
  }) =>
      SttPipelineState(
        phase: phase ?? this.phase,
        contextLabel: clearLabel ? null : (contextLabel ?? this.contextLabel),
        amplitude: amplitude ?? this.amplitude,
        partialTranscript: partialTranscript ?? this.partialTranscript,
        backend: backend ?? this.backend,
      );

  @override
  bool operator ==(Object other) =>
      other is SttPipelineState &&
      other.phase == phase &&
      other.contextLabel == contextLabel &&
      other.amplitude == amplitude &&
      other.partialTranscript == partialTranscript &&
      other.backend == backend;

  @override
  int get hashCode =>
      Object.hash(phase, contextLabel, amplitude, partialTranscript, backend);
}

class SttPipeline {
  SttPipeline({required this.gatewayBaseUrl, this.contextHint = ''});

  final String gatewayBaseUrl;
  String contextHint;

  final _stateCtrl = StreamController<SttPipelineState>.broadcast();
  final _intentCtrl = StreamController<MezaIntent>.broadcast();
  final _amplitudeCtrl = StreamController<double>.broadcast();

  Stream<SttPipelineState> get stateStream => _stateCtrl.stream;
  Stream<MezaIntent> get intentStream => _intentCtrl.stream;

  /// Amplitude stream exposed for the mic-hot ring and barge-in VAD.
  Stream<double> get amplitudeStream => _amplitudeCtrl.stream;

  SttPipelineState get currentState => _state;

  SttPipelineState _state = const SttPipelineState();
  final _classifier = LocalClassifier();
  RtSttClient? _client;
  StreamSubscription<SttEvent>? _eventsSub;
  StreamSubscription<double>? _ampSub;
  String _latestFinal = '';
  bool _disposed = false;

  Future<void> recordStart() async {
    if (_disposed || _client != null) return;
    _latestFinal = '';
    VoiceLatencyTracker.instance.micStart();

    final client = RtSttClient(gatewayBaseUrl: gatewayBaseUrl);
    _client = client;

    _eventsSub = client.events.listen(_onEvent);
    _ampSub = client.amplitude.listen((d) {
      // Map [-60, 0] dBFS → [0, 1] normalised.
      final norm = ((d + 60) / 60).clamp(0.0, 1.0);
      if (!_amplitudeCtrl.isClosed) _amplitudeCtrl.add(norm);
      if (_state.phase == SttPhase.listening) {
        _pushState(_state.copyWith(amplitude: norm));
      }
    });

    _pushState(const SttPipelineState(
      phase: SttPhase.listening,
      partialTranscript: '',
    ));
    await client.start();
  }

  Future<void> recordStop() async {
    if (_disposed || _client == null) return;
    final client = _client!;
    _pushState(_state.copyWith(
      phase: SttPhase.processing,
      contextLabel: 'thinking…',
      amplitude: 0,
    ));

    await client.stop();
    // Give the relay ~2s to flush the final frame.
    await Future<void>.delayed(const Duration(milliseconds: 1800));
    await _shutdownClient();
    if (_disposed) return;

    final transcript = _latestFinal.trim();
    if (transcript.isEmpty) {
      _pushState(const SttPipelineState(phase: SttPhase.idle));
      return;
    }

    final local = _classifier.classify(transcript, contextHint: contextHint);
    final intent = (local.isConfident && local.intent != null)
        ? local.intent!
        : ConversationIntent(transcript);

    VoiceLatencyTracker.instance.finalIntent();
    _intentCtrl.add(intent);
    _pushState(const SttPipelineState(phase: SttPhase.idle));
  }

  /// Inject an already-transcribed string directly into the classifier.
  Future<void> submitTranscript(String transcript) async {
    if (_disposed) return;
    if (transcript.trim().isEmpty) return;

    _pushState(const SttPipelineState(
      phase: SttPhase.processing,
      contextLabel: 'thinking…',
    ));

    await Future<void>.delayed(Duration.zero);
    if (_disposed) return;

    final local = _classifier.classify(transcript, contextHint: contextHint);
    final intent = (local.isConfident && local.intent != null)
        ? local.intent!
        : ConversationIntent(transcript);

    VoiceLatencyTracker.instance.finalIntent();
    _intentCtrl.add(intent);
    _pushState(const SttPipelineState(phase: SttPhase.idle));
  }

  Future<void> cancel() async {
    try {
      await _client?.cancel();
    } catch (_) {}
    await _shutdownClient();
    _pushState(const SttPipelineState(phase: SttPhase.idle));
  }

  Future<void> dispose() async {
    _disposed = true;
    await _shutdownClient();
    if (!_stateCtrl.isClosed) await _stateCtrl.close();
    if (!_intentCtrl.isClosed) await _intentCtrl.close();
    if (!_amplitudeCtrl.isClosed) await _amplitudeCtrl.close();
  }

  // ── internals ───────────────────────────────────────────────────────

  void _onEvent(SttEvent ev) {
    switch (ev.kind) {
      case SttEventKind.ready:
        _pushState(_state.copyWith(backend: ev.backend));
      case SttEventKind.partial:
        VoiceLatencyTracker.instance.firstPartial();
        if (_state.phase == SttPhase.listening) {
          _pushState(_state.copyWith(partialTranscript: ev.text));
        }
      case SttEventKind.finalResult:
        _latestFinal = ev.text;
        if (_state.phase == SttPhase.listening) {
          _pushState(_state.copyWith(partialTranscript: ev.text));
        }
      case SttEventKind.error:
        debugPrint('stt_pipeline: error ${ev.errorMessage}');
        unawaited(_recoverFromClientError());
      case SttEventKind.closed:
        if (_state.phase == SttPhase.listening) {
          unawaited(_recoverFromClientError());
        }
    }
  }

  Future<void> _recoverFromClientError() async {
    if (_disposed) return;
    _latestFinal = '';
    await _shutdownClient();
    if (!_disposed) {
      _pushState(const SttPipelineState(phase: SttPhase.idle));
    }
  }

  Future<void> _shutdownClient() async {
    await _eventsSub?.cancel();
    _eventsSub = null;
    await _ampSub?.cancel();
    _ampSub = null;
    try {
      await _client?.dispose();
    } catch (_) {}
    _client = null;
  }

  void _pushState(SttPipelineState s) {
    if (_disposed) return;
    _state = s;
    if (!_stateCtrl.isClosed) _stateCtrl.add(s);
  }
}
