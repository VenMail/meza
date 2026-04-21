// Mezaam STT pipeline — the complete voice-input stack.
//
// Three-tier architecture:
//
//   Tier 1 – Hold-to-record + VAD feedback
//     The user holds the mic button; VadDetector polls amplitude during
//     the recording and drives the character animation via [onAmplitude].
//
//   Tier 2 – Local classifier (fast, offline)
//     For short utterances (≤ 2.5 s) the Groq transcript is first fed
//     through [LocalClassifier]. If confidence ≥ 0.75 the result is
//     returned immediately (zero extra cloud round-trips for commands).
//
//   Tier 3 – Full NLP via Groq + classification
//     Long utterances, or anything the local classifier cannot confidently
//     resolve, fall through to Groq Whisper. The transcript is then
//     classified by [LocalClassifier] (which can still match commands in
//     longer speech), falling back to [ConversationIntent] as the default.
//
// UI contract (use via [SttPipeline.stateStream]):
//   idle          → show mic button, character in default mood
//   listening     → character in listening pose, amplitude drives bob
//   processing    → character in thinking pose, contextLabel shown
//   result        → intent emitted on [intentStream], back to idle
//
// Caller owns the mic button gesture; pipeline owns everything after
// recordStart() / recordStop().

import 'dart:async';

import 'package:flutter/foundation.dart';

import '../intent/intent_model.dart';
import 'groq_stt.dart';
import 'local_classifier.dart';
import 'vad_detector.dart';

// ── Pipeline state ────────────────────────────────────────────────────────────

enum SttPhase { idle, listening, processing }

@immutable
class SttPipelineState {
  final SttPhase phase;

  /// Shown in the caption area while processing. null = nothing shown.
  final String? contextLabel;

  /// Normalised amplitude 0..1, for character animation. Only meaningful
  /// during [SttPhase.listening].
  final double amplitude;

  const SttPipelineState({
    this.phase = SttPhase.idle,
    this.contextLabel,
    this.amplitude = 0,
  });

  SttPipelineState copyWith({
    SttPhase? phase,
    String? contextLabel,
    bool clearLabel = false,
    double? amplitude,
  }) =>
      SttPipelineState(
        phase: phase ?? this.phase,
        contextLabel: clearLabel ? null : (contextLabel ?? this.contextLabel),
        amplitude: amplitude ?? this.amplitude,
      );

  @override
  bool operator ==(Object other) =>
      other is SttPipelineState &&
      other.phase == phase &&
      other.contextLabel == contextLabel &&
      other.amplitude == amplitude;

  @override
  int get hashCode => Object.hash(phase, contextLabel, amplitude);
}

// ── Pipeline ──────────────────────────────────────────────────────────────────

/// Milliseconds below which we try the local classifier first.
const _shortMs = 2500;

class SttPipeline {
  SttPipeline({this.contextHint = ''});

  /// Current app context for the local classifier (e.g. 'shell.idle').
  String contextHint;

  final _stateCtrl  = StreamController<SttPipelineState>.broadcast();
  final _intentCtrl = StreamController<MezaIntent>.broadcast();

  Stream<SttPipelineState> get stateStream  => _stateCtrl.stream;
  Stream<MezaIntent>       get intentStream => _intentCtrl.stream;

  SttPipelineState get currentState => _state;

  SttPipelineState _state     = const SttPipelineState();
  final _groq       = GroqStt();
  final _classifier = LocalClassifier();
  VadDetector? _vad;
  bool _disposed    = false;
  bool _recording   = false;

  // ── Public API ─────────────────────────────────────────────────────────────

  /// Begin recording. Attaches a [VadDetector] for amplitude feedback.
  /// Idempotent while already recording.
  Future<void> recordStart() async {
    if (_disposed || _recording) return;

    await _groq.start();
    if (!_groq.isRecording) {
      debugPrint('stt_pipeline: start failed (no permission?)');
      return;
    }
    _recording = true;

    // Attach VAD to the active recorder for amplitude feedback.
    _vad = VadDetector(
      recorder: _groq.recorder,
      onAmplitude: (dBFS) {
        // Map [-60, 0] dBFS → [0, 1] normalised.
        final norm = ((dBFS + 60) / 60).clamp(0.0, 1.0);
        if (_state.phase == SttPhase.listening) {
          _pushState(_state.copyWith(amplitude: norm));
        }
      },
    );
    _vad!.start();

    _pushState(const SttPipelineState(phase: SttPhase.listening));
  }

  /// Stop recording, run STT + intent classification, emit intent.
  Future<void> recordStop() async {
    if (_disposed || !_recording) return;
    _recording = false;

    _vad?.stop();
    _vad = null;

    final started = DateTime.now();
    _pushState(const SttPipelineState(
      phase: SttPhase.processing,
      contextLabel: '…',
    ));

    final transcript = await _groq.stopAndTranscribe();
    if (_disposed) return;

    if (transcript == null || transcript.trim().isEmpty) {
      _pushState(const SttPipelineState(phase: SttPhase.idle));
      return;
    }

    final elapsed = DateTime.now().difference(started).inMilliseconds +
        _groq.lastRecordingDurationMs;

    final label = elapsed > _shortMs ? 'looking it up…' : 'thinking…';
    _pushState(_state.copyWith(phase: SttPhase.processing, contextLabel: label));

    final local = _classifier.classify(transcript, contextHint: contextHint);
    final intent = (local.isConfident && local.intent != null)
        ? local.intent!
        : ConversationIntent(transcript);

    _intentCtrl.add(intent);
    _pushState(const SttPipelineState(phase: SttPhase.idle));
  }

  /// Feed an already-transcribed string directly into the classifier.
  /// Used on web where the Web Speech API provides the transcript
  /// and we skip the record → Groq-STT step entirely.
  Future<void> submitTranscript(String transcript) async {
    if (_disposed) return;
    if (transcript.trim().isEmpty) return;

    _pushState(const SttPipelineState(
      phase: SttPhase.processing,
      contextLabel: 'thinking…',
    ));

    // Tiny async gap so the UI state update renders before we classify.
    await Future<void>.delayed(Duration.zero);
    if (_disposed) return;

    final local = _classifier.classify(transcript, contextHint: contextHint);
    final intent = (local.isConfident && local.intent != null)
        ? local.intent!
        : ConversationIntent(transcript);

    _intentCtrl.add(intent);
    _pushState(const SttPipelineState(phase: SttPhase.idle));
  }

  /// Cancel an in-progress recording without emitting an intent.
  Future<void> cancel() async {
    _recording = false;
    _vad?.stop();
    _vad = null;
    await _groq.cancel();
    _pushState(const SttPipelineState(phase: SttPhase.idle));
  }

  Future<void> dispose() async {
    _disposed = true;
    _vad?.dispose();
    await _groq.dispose();
    if (!_stateCtrl.isClosed)  await _stateCtrl.close();
    if (!_intentCtrl.isClosed) await _intentCtrl.close();
  }

  // ── Helpers ────────────────────────────────────────────────────────────────

  void _pushState(SttPipelineState s) {
    if (_disposed) return;
    _state = s;
    if (!_stateCtrl.isClosed) _stateCtrl.add(s);
  }
}
