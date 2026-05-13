// Meza — expressive, viseme-aware character.
//
// Two render paths, one public API:
//
//   * **Painter path** (default) — pure Dart, always ships. The
//     [MezaPainterCharacter] draws body + eyes + mouth as a single
//     custom painter. It supports every feature the Rive artboard
//     exposes: moods, reactions, eye tracking (lookAt), visemes,
//     face-tuck, and speaking on/off.
//
//   * **Rive path** — opt-in, via [MezaCharacter.rive]. Loads an
//     artboard from `assets/rive/meza.riv` with a `MezaMood` state
//     machine exposing the same inputs (`mood`, `viseme`, `tuck`,
//     `speaking`, `intensity`, `look_x`, `look_y`, `blink` trigger,
//     plus the reaction triggers). When a `.riv` is added to the
//     pubspec assets and the state machine is authored per
//     `app/assets/rive/meza.spec.md`, that render path becomes
//     available with **zero client-side code changes** — the public
//     contract is identical.
//
// References:
//   * The Rive "Many Moods" pattern — 9 mood poses + viseme-driven
//     mouth. We mirror that input surface here.
//   * The videosdk-live/character-sdk-flutter-rive-example — weak
//     reference, no viseme work, but confirms the `rive: ^0.13.20`
//     + `rootBundle.load` + `StateMachineController.fromArtboard`
//     integration shape.

import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';

// Rive package is not in the dependency closure yet (see pubspec.yaml
// for why). When a `.riv` asset lands, re-enable the import and the
// two Rive-only blocks below (marked `// RIVE:`).
// import 'package:rive/rive.dart' as rive;

import '../design/haptics.dart';
import '../design/motion.dart';
import '../design/palette.dart';
import '../design/theme.dart';
import 'meza_speech.dart' show TuckDirection;
import 'meza_visemes.dart';

/// Eleven moods. 0..8 are the original set; 9..10 are for speech states.
/// The ID is the number the Rive state machine reads from its `mood` input.
enum MezaMood {
  idle, // 0
  curious, // 1
  thinking, // 2
  warm, // 3
  alert, // 4
  shy, // 5
  sleepy, // 6
  delighted, // 7
  focused, // 8

  /// VAD listening — user is speaking. Head tilts forward/down encouragingly,
  /// like a good listener leaning in. Faster breath; eager body-language.
  listening, // 9

  /// Excited — Meza is actively speaking something lively (cloud TTS on).
  /// High energy, bright glow, slight bounce. Efficient-servant personality.
  excited, // 10

  /// Remembering — memory card rises, screen warms. Slow, contemplative breath.
  remembering, // 11

  /// Forgetting — screen desaturates, haptic sweep. Very slow, minimal motion.
  forgetting, // 12

  /// Drafting outreach — person avatar joins Meza's orb. Warm, engaged presence.
  draftingOutreach, // 13

  /// Quiet — inactive, minimal motion. Single word of time/weather.
  quiet, // 14
}

enum MezaReaction { poke, squeeze, giggle, startle, acknowledge }

/// External trigger surface — callers drive the mascot through this.
/// The painter path and Rive path both listen to the same controller.
class MezaCharacterController extends ChangeNotifier {
  MezaReaction? _pendingReaction;
  Offset? _lookTarget;
  Viseme _viseme = Viseme.rest;
  bool _speaking = false;
  TuckDirection _tuck = TuckDirection.none;

  // ── VAD / processing state ────────────────────────────────────

  /// Normalised microphone amplitude 0..1 during a recording session.
  /// Drives the listening-bob intensity; zero when not recording.
  double _vadAmplitude = 0.0;
  double get vadAmplitude => _vadAmplitude;

  /// True while the STT pipeline is classifying / uploading to Groq.
  bool _processing = false;
  bool get processing => _processing;

  void setVadAmplitude(double amp) {
    final clamped = amp.clamp(0.0, 1.0);
    if ((_vadAmplitude - clamped).abs() < 0.01) return;
    _vadAmplitude = clamped;
    notifyListeners();
  }

  void setProcessing(bool active) {
    if (_processing == active) return;
    _processing = active;
    notifyListeners();
  }

  // ── Always-listening state ─────────────────────────────────────
  bool _alwaysListening = false;
  bool get alwaysListening => _alwaysListening;

  void setAlwaysListening(bool active) {
    if (_alwaysListening == active) return;
    _alwaysListening = active;
    notifyListeners();
  }

  // ── reactions ─────────────────────────────────────────────────

  MezaReaction? consumeReaction() {
    final r = _pendingReaction;
    _pendingReaction = null;
    return r;
  }

  void react(MezaReaction r) {
    _pendingReaction = r;
    notifyListeners();
  }

  // ── gaze ──────────────────────────────────────────────────────

  Offset? get lookTarget => _lookTarget;

  void lookAt(Offset? target) {
    _lookTarget = target;
    notifyListeners();
  }

  // ── speech / viseme ───────────────────────────────────────────

  Viseme get viseme => _viseme;
  bool get speaking => _speaking;
  TuckDirection get tuck => _tuck;

  void setViseme(Viseme v) {
    if (_viseme == v) return;
    _viseme = v;
    notifyListeners();
  }

  void setSpeaking(bool s) {
    if (_speaking == s) return;
    _speaking = s;
    notifyListeners();
  }

  void faceTuck(TuckDirection d) {
    if (_tuck == d) return;
    _tuck = d;
    notifyListeners();
  }
}

/// The public widget. Chooses the Rive path when a `.riv` asset is
/// available and validated, otherwise falls back to the painter.
class MezaCharacter extends StatefulWidget {
  const MezaCharacter({
    super.key,
    required this.palette,
    this.mood = MezaMood.idle,
    this.size = 180,
    this.controller,
    this.onTap,
    this.interactive = true,
    this.riveAssetPath,
  });

  final VoicePalette palette;
  final MezaMood mood;
  final double size;
  final MezaCharacterController? controller;
  final VoidCallback? onTap;
  final bool interactive;

  /// Optional asset path to a compiled Rive artboard. When null, the
  /// painter path is used. When non-null, the Rive artboard is
  /// preloaded once at [MezaRive.preload]; if loading fails (artboard
  /// missing, state machine missing inputs, parse error), the painter
  /// is used and a warning is logged — **the mascot always shows**.
  final String? riveAssetPath;

  @override
  State<MezaCharacter> createState() => _MezaCharacterState();
}

class _MezaCharacterState extends State<MezaCharacter>
    with TickerProviderStateMixin {
  late final BreathingController _breath;
  late final AnimationController _blink;
  late final AnimationController _poke;
  late final AnimationController _squeeze;
  late final AnimationController _giggle;
  late final AnimationController _startle;
  late final AnimationController _ack;
  late final AnimationController _gazeSpring;
  late final AnimationController _tuckAnim;
  late final AnimationController _visemeAnim;

  /// Continuous bob while the user is speaking (VAD amplitude > 0).
  /// Oscillates at ~2.2 Hz — fast enough to feel alive but slow enough
  /// not to be distracting. Amplitude-modulated: higher voice = bigger bob.
  late final AnimationController _listenBob;

  /// Gentle scale pulse while the STT pipeline is processing / thinking.
  late final AnimationController _processingPulse;

  /// Spring bounce when Meza starts speaking in excited/delighted mode.
  late final AnimationController _excitedBounce;

  double _currentVadAmplitude = 0.0;

  /// Guards so we only call repeat() / animateTo() on a transition,
  /// not on every notifyListeners tick.
  bool _listenBobActive = false;
  bool _processingPulseActive = false;

  Offset _gazeCurrent = Offset.zero;
  Offset _gazeTargetPx = Offset.zero;
  Timer? _blinkTimer;
  Offset _panDelta = Offset.zero;

  Viseme _visemeFrom = Viseme.rest;
  Viseme _visemeTo = Viseme.rest;
  TuckDirection _tuckCurrent = TuckDirection.none;

  // RIVE: fields for the Rive render path. Types are `dynamic` while
  // the rive package is out of the dependency closure; swap to
  // `rive.Artboard?`, `rive.StateMachineController?`, `_RiveInputs?`
  // when re-enabling.
  Object? _riveArtboard;
  Object? _riveCtrl;
  _RiveInputs? _riveInputs;
  bool _riveTried = false;

  bool _lastReduceMotion = false;

  /// Maps MezaMood to BreathingRate for dynamic breathing speed.
  BreathingRate _breathingRateFor(MezaMood mood) {
    switch (mood) {
      case MezaMood.listening:
      case MezaMood.excited:
      case MezaMood.alert:
      case MezaMood.delighted:
        return BreathingRate.listening;
      case MezaMood.remembering:
        return BreathingRate.remembering;
      case MezaMood.forgetting:
      case MezaMood.quiet:
      case MezaMood.sleepy:
        return BreathingRate.remembering; // Slow breathing
      default:
        return BreathingRate.idle;
    }
  }

  @override
  void initState() {
    super.initState();
    _breath = BreathingController(
      vsync: this,
      rate: _breathingRateFor(widget.mood),
    )..start();
    _blink = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 180),
    );
    _poke = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 320),
    );
    _squeeze = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 520),
    );
    _giggle = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 720),
    );
    _startle = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 420),
    );
    _ack = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 520),
    );
    _gazeSpring = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 320),
    )..addListener(_updateGaze);
    _tuckAnim = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 280),
    );
    _visemeAnim = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 80),
    );

    // ── Speech-state controllers ─────────────────────────────────────────
    // Repeat controllers are started/stopped in _onControllerTick rather
    // than here so they only run when actually needed.
    _listenBob = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 450),
    );
    _processingPulse = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 900),
    );
    // One-shot spring bounce for the excited mood.
    _excitedBounce = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 580),
    );

    widget.controller?.addListener(_onControllerTick);
    _scheduleNextBlink();
    _tryLoadRive();
  }

  Future<void> _tryLoadRive() async {
    // RIVE: no-op until the rive package is re-enabled. Real
    // implementation (preserved in git history) was:
    //
    //   await rive.RiveFile.initialize();
    //   final bytes = await rootBundle.load(widget.riveAssetPath!);
    //   final file  = rive.RiveFile.import(bytes);
    //   final ctrl  = rive.StateMachineController.fromArtboard(
    //       file.mainArtboard, 'MezaMood');
    //   file.mainArtboard.addController(ctrl!);
    //   _riveInputs = _RiveInputs.resolve(ctrl);
    //   setState(() { _riveArtboard = file.mainArtboard; _riveCtrl = ctrl; });
    //
    // Keeping the surrounding plumbing (fields, .riv asset path prop,
    // input notifications below) live means re-enabling is a pubspec
    // + 9 lines here, not a refactor.
    if (widget.riveAssetPath != null) {
      debugPrint(
        'meza: riveAssetPath=${widget.riveAssetPath} set, but the '
        'rive package is not in the dependency closure (see pubspec). '
        'Painter fallback is active.',
      );
    }
    _riveTried = true;
  }

  @override
  void didUpdateWidget(covariant MezaCharacter old) {
    super.didUpdateWidget(old);
    if (old.controller != widget.controller) {
      old.controller?.removeListener(_onControllerTick);
      widget.controller?.addListener(_onControllerTick);
    }
    if (old.mood != widget.mood) {
      final newRate = _breathingRateFor(widget.mood);
      _breath.setRate(newRate);
      _riveInputs?.mood?.value = widget.mood.index.toDouble();
      // Spring-bounce when Meza enters the excited (TTS-playing) mood.
      if (widget.mood == MezaMood.excited) {
        _excitedBounce.forward(from: 0.0);
      }
    }
  }

  void _scheduleNextBlink() {
    final gap = 2200 + math.Random().nextInt(3800);
    _blinkTimer?.cancel();
    _blinkTimer = Timer(Duration(milliseconds: gap), () {
      if (!mounted) return;
      _blink.forward(from: 0).whenComplete(() => _blink.reverse());
      _riveInputs?.blink?.fire();
      _scheduleNextBlink();
    });
  }

  void _onControllerTick() {
    // Skip motion-heavy animations when reduce-motion is enabled
    // Breathing is handled by BreathingController which collapses to opacity pulse
    if (_lastReduceMotion) {
      // Still update visemes and gaze for accessibility (non-motion state changes)
      final nextViseme = widget.controller?.viseme ?? Viseme.rest;
      if (nextViseme != _visemeTo) {
        _visemeFrom = _visemeTo;
        _visemeTo = nextViseme;
        _visemeAnim.forward(from: 0);
        _riveInputs?.viseme?.value = nextViseme.index.toDouble();
      }
      _riveInputs?.speaking?.value = widget.controller?.speaking ?? false;
      return;
    }

    final r = widget.controller?.consumeReaction();
    if (r != null) _playReaction(r);

    final look = widget.controller?.lookTarget;
    _gazeTargetPx = look == null ? Offset.zero : _lookTargetToEyeOffset(look);
    if (!_gazeSpring.isAnimating) _gazeSpring.forward(from: 0);
    _riveInputs?.lookX?.value =
        (_gazeTargetPx.dx / (widget.size * 0.04)).clamp(-1.0, 1.0);
    _riveInputs?.lookY?.value =
        (_gazeTargetPx.dy / (widget.size * 0.04)).clamp(-1.0, 1.0);

    final nextViseme = widget.controller?.viseme ?? Viseme.rest;
    if (nextViseme != _visemeTo) {
      _visemeFrom = _visemeTo;
      _visemeTo = nextViseme;
      _visemeAnim.forward(from: 0);
      _riveInputs?.viseme?.value = nextViseme.index.toDouble();
    }
    _riveInputs?.speaking?.value = widget.controller?.speaking ?? false;

    final nextTuck = widget.controller?.tuck ?? TuckDirection.none;
    if (nextTuck != _tuckCurrent) {
      _tuckCurrent = nextTuck;
      _tuckAnim.forward(from: 0);
      _riveInputs?.tuck?.value = nextTuck.index.toDouble();
    }

    // ── VAD listen bob ────────────────────────────────────────────────────
    final amp = widget.controller?.vadAmplitude ?? 0.0;
    _currentVadAmplitude = amp;
    final shouldBob = amp > 0.05;
    if (shouldBob && !_listenBobActive) {
      _listenBobActive = true;
      _listenBob.repeat(reverse: true);
    } else if (!shouldBob && _listenBobActive) {
      _listenBobActive = false;
      _listenBob.animateTo(0.0, duration: const Duration(milliseconds: 250));
    }

    // ── Processing scale pulse ────────────────────────────────────────────
    final isProcessing = widget.controller?.processing ?? false;
    if (isProcessing && !_processingPulseActive) {
      _processingPulseActive = true;
      _processingPulse.repeat(reverse: true);
    } else if (!isProcessing && _processingPulseActive) {
      _processingPulseActive = false;
      _processingPulse.animateTo(0.0,
          duration: const Duration(milliseconds: 350));
    }
  }

  Offset _lookTargetToEyeOffset(Offset widgetLocal) {
    final half = widget.size / 2;
    final dx = (widgetLocal.dx - half) / half;
    final dy = (widgetLocal.dy - half) / half;
    final maxPx = widget.size * 0.04;
    return Offset(
      dx.clamp(-1.0, 1.0) * maxPx,
      dy.clamp(-1.0, 1.0) * maxPx,
    );
  }

  void _updateGaze() {
    final t = Curves.easeOutCubic.transform(_gazeSpring.value);
    setState(() {
      _gazeCurrent = Offset.lerp(_gazeCurrent, _gazeTargetPx, t)!;
    });
  }

  void _playReaction(MezaReaction r) {
    switch (r) {
      case MezaReaction.poke:
        _poke.forward(from: 0);
        // Use voice-specific haptic based on palette
        if (widget.palette.identifier == 'warmer') {
          MezaHaptics.attentionTapVoiceA();
        } else {
          MezaHaptics.attentionTapVoiceB();
        }
        _riveInputs?.react?.fire();
      case MezaReaction.squeeze:
        _squeeze.forward(from: 0);
        MezaHaptics.memorySurface();
        _riveInputs?.react?.fire();
      case MezaReaction.giggle:
        _giggle.forward(from: 0);
        MezaHaptics.speakUnderline();
        _riveInputs?.react?.fire();
      case MezaReaction.startle:
        _startle.forward(from: 0);
        MezaHaptics.outreachConfirm();
        _riveInputs?.react?.fire();
      case MezaReaction.acknowledge:
        _ack.forward(from: 0);
        _riveInputs?.react?.fire();
    }
  }

  @override
  void dispose() {
    widget.controller?.removeListener(_onControllerTick);
    _blinkTimer?.cancel();
    for (final c in [
      _breath,
      _blink,
      _poke,
      _squeeze,
      _giggle,
      _startle,
      _ack,
      _gazeSpring,
      _tuckAnim,
      _visemeAnim,
      _listenBob,
      _processingPulse,
      _excitedBounce,
    ]) {
      c.dispose();
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final env = MezaTheme.of(context);
    final useRive = _riveArtboard != null;
    final profile = _profileFor(widget.mood);

    // React to reduce-motion changes
    if (env.reduceMotion != _lastReduceMotion) {
      _lastReduceMotion = env.reduceMotion;
      _breath.setReduceMotion(env.reduceMotion);
    }

    final child = SizedBox(
      width: widget.size,
      height: widget.size,
      // RIVE: when re-enabled, swap this conditional back to
      //   useRive
      //     ? rive.Rive(artboard: _riveArtboard! as rive.Artboard,
      //                 fit: BoxFit.contain)
      //     : AnimatedBuilder(...)
      child: AnimatedBuilder(
        animation: Listenable.merge([
          _breath,
          _blink,
          _poke,
          _squeeze,
          _giggle,
          _startle,
          _ack,
          _tuckAnim,
          _visemeAnim,
          _listenBob,
          _processingPulse,
          _excitedBounce,
        ]),
        builder: (_, __) {
          final breathT = Curves.easeInOutSine.transform(_breath.value);
          final breathAmp = profile.breathAmplitudePx * breathT;
          final squint = 1.0 - _blink.value;
          final pokePop = _triangleEase(_poke.value) * 0.06;
          final squeezeAmt = _triangleEase(_squeeze.value);
          final giggleBounce = _giggleCurve(_giggle.value);
          final startlePulse = _triangleEase(_startle.value);
          final ackBreath = _ack.value;
          final visemeT = Curves.easeOutCubic.transform(_visemeAnim.value);
          final mouthShape = VisemeShape.lerp(
            VisemeShape.of(_visemeFrom),
            VisemeShape.of(_visemeTo),
            visemeT,
          );
          final tuckT = Curves.easeOutCubic.transform(_tuckAnim.value);

          // ── Speech-state animation values ──────────────────────────
          // Listen bob: amplitude-modulated gentle vertical nod.
          // Controller oscillates 0→1→0 (eased); VAD amplitude
          // scales how far the character bobs (max 8 px up).
          final vadAmp = widget.controller?.vadAmplitude ?? 0.0;
          final listenBobOffset =
              Curves.easeInOutSine.transform(_listenBob.value) * vadAmp * 8.0;

          // Processing pulse: gentle scale heartbeat while thinking.
          final processingScale = 1.0 +
              Curves.easeInOutSine.transform(_processingPulse.value) * 0.04;

          // Excited bounce: damped spring upward when TTS starts.
          final exciteT = _excitedBounce.value;
          final excitedBounceOffset = exciteT == 0.0
              ? 0.0
              : math.sin(exciteT * math.pi * 2.5) *
                  math.pow(1.0 - exciteT, 2).toDouble() *
                  16.0;

          return CustomPaint(
            painter: _MezaPainter(
              palette: widget.palette,
              profile: profile,
              breathAmplitude: breathAmp + ackBreath * 4 + giggleBounce * 2,
              blinkSquint: squint * (1 - startlePulse * 0.7),
              reactionScale: 1.0 + pokePop + startlePulse * 0.05,
              squeezeX: squeezeAmt * 0.18,
              squeezeY: -squeezeAmt * 0.12,
              panDx: _panDelta.dx * 0.18,
              panDy: _panDelta.dy * 0.18,
              gazeOffset: _gazeCurrent,
              pupilSharpness: startlePulse +
                  (widget.mood == MezaMood.alert ? 0.5 : 0) +
                  ((widget.controller?.alwaysListening ?? false) ? 1.5 : 0),
              mouth: mouthShape,
              speakingGlow: widget.controller?.speaking ?? false ? 0.18 : 0,
              tuckDir: _tuckCurrent,
              tuckProgress: tuckT,
              listenBobOffset: listenBobOffset,
              processingScale: processingScale,
              excitedBounceOffset: excitedBounceOffset,
            ),
          );
        },
      ),
    );

    if (!widget.interactive) return child;

    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onTap: () {
        widget.onTap?.call();
        _playReaction(MezaReaction.poke);
      },
      onLongPress: () => _playReaction(MezaReaction.squeeze),
      onPanUpdate: (d) => setState(() {
        _panDelta = Offset(
          (_panDelta.dx + d.delta.dx).clamp(-16.0, 16.0),
          (_panDelta.dy + d.delta.dy).clamp(-16.0, 16.0),
        );
      }),
      onPanEnd: (_) => setState(() => _panDelta = Offset.zero),
      onPanCancel: () => setState(() => _panDelta = Offset.zero),
      child: child,
    );
  }

  static double _triangleEase(double t) => t < 0.5 ? t * 2 : (1.0 - t) * 2;

  static double _giggleCurve(double t) {
    if (t == 0) return 0;
    final phase = t * math.pi * 3;
    final decay = (1.0 - t);
    return math.sin(phase) * decay * decay;
  }

  _MoodProfile _profileFor(MezaMood m) {
    switch (m) {
      case MezaMood.idle:
        return const _MoodProfile(
          breathAmplitudePx: 2,
          eyeOpen: 0.82,
          bodyScale: 1.0,
          eyeXShift: 0,
          eyeYShift: 0,
          glow: 0.0,
        );
      case MezaMood.curious:
        return const _MoodProfile(
          breathAmplitudePx: 6,
          eyeOpen: 1.0,
          bodyScale: 1.04,
          eyeXShift: 4,
          eyeYShift: -2,
          glow: 0.1,
        );
      case MezaMood.thinking:
        return const _MoodProfile(
          breathAmplitudePx: 4,
          eyeOpen: 0.5,
          bodyScale: 0.97,
          eyeXShift: 0,
          eyeYShift: 1,
          glow: 0.0,
        );
      case MezaMood.warm:
        return const _MoodProfile(
          breathAmplitudePx: 5,
          eyeOpen: 0.62,
          bodyScale: 1.02,
          eyeXShift: 0,
          eyeYShift: -1,
          glow: 0.28,
        );
      case MezaMood.alert:
        return const _MoodProfile(
          breathAmplitudePx: 10,
          eyeOpen: 1.0,
          bodyScale: 1.06,
          eyeXShift: 0,
          eyeYShift: -3,
          glow: 0.18,
        );
      case MezaMood.shy:
        return const _MoodProfile(
          breathAmplitudePx: 3,
          eyeOpen: 0.42,
          bodyScale: 0.92,
          eyeXShift: -3,
          eyeYShift: 5,
          glow: 0.0,
        );
      case MezaMood.sleepy:
        return const _MoodProfile(
          breathAmplitudePx: 1,
          eyeOpen: 0.18,
          bodyScale: 0.95,
          eyeXShift: 0,
          eyeYShift: 3,
          glow: 0.0,
        );
      case MezaMood.delighted:
        return const _MoodProfile(
          breathAmplitudePx: 7,
          eyeOpen: 0.52,
          bodyScale: 1.06,
          eyeXShift: 0,
          eyeYShift: -2,
          glow: 0.38,
        );
      case MezaMood.focused:
        return const _MoodProfile(
          breathAmplitudePx: 3,
          eyeOpen: 0.98,
          bodyScale: 1.0,
          eyeXShift: 0,
          eyeYShift: 0,
          glow: 0.06,
        );

      // ── Speech-state moods ──────────────────────────────────────────────

      // Listening: head tilts forward/down (encouraging lean-in).
      // Breath is faster; eyes slightly soft — attentive, not alert.
      case MezaMood.listening:
        return const _MoodProfile(
          breathAmplitudePx: 8,
          eyeOpen: 0.85,
          bodyScale: 1.05,
          eyeXShift: 0,
          eyeYShift: 4,
          glow: 0.05,
        );

      // Excited: Meza is actively speaking — high energy, bright glow,
      // slightly larger body. Spring-bounce is driven by _excitedBounce
      // controller on top of this base profile.
      case MezaMood.excited:
        return const _MoodProfile(
          breathAmplitudePx: 12,
          eyeOpen: 0.72,
          bodyScale: 1.08,
          eyeXShift: 0,
          eyeYShift: -3,
          glow: 0.42,
        );

      // ── Companion View moods ─────────────────────────────────────────────

      // Remembering: memory card rises, screen warms. Slow, contemplative breath.
      case MezaMood.remembering:
        return const _MoodProfile(
          breathAmplitudePx: 3,
          eyeOpen: 0.5,
          bodyScale: 0.98,
          eyeXShift: 0,
          eyeYShift: 2,
          glow: 0.15,
        );

      // Forgetting: screen desaturates, haptic sweep. Very slow, minimal motion.
      case MezaMood.forgetting:
        return const _MoodProfile(
          breathAmplitudePx: 1,
          eyeOpen: 0.3,
          bodyScale: 0.94,
          eyeXShift: 0,
          eyeYShift: 3,
          glow: 0.0,
        );

      // Drafting outreach: person avatar joins Meza's orb. Warm, engaged presence.
      case MezaMood.draftingOutreach:
        return const _MoodProfile(
          breathAmplitudePx: 5,
          eyeOpen: 0.7,
          bodyScale: 1.02,
          eyeXShift: 2,
          eyeYShift: -1,
          glow: 0.25,
        );

      // Quiet: inactive, minimal motion. Single word of time/weather.
      case MezaMood.quiet:
        return const _MoodProfile(
          breathAmplitudePx: 1,
          eyeOpen: 0.2,
          bodyScale: 0.92,
          eyeXShift: 0,
          eyeYShift: 3,
          glow: 0.0,
        );
    }
  }
}

// ─────────────────────────────── Rive inputs (stub) ─────────────────
//
// Placeholder that lets the painter-path code continue to push values
// into `_riveInputs?.x?.value = ...` calls without a compile break
// when the rive package is absent. Each field accepts any assignment
// and quietly drops it.
//
// When the rive package re-enters the dependency closure, replace this
// entire class with the real implementation (kept in the git history
// for reference). All call-sites stay the same.

class _RiveInputs {
  _RiveInputs()
      : mood = null,
        viseme = null,
        tuck = null,
        speaking = null,
        intensity = null,
        lookX = null,
        lookY = null,
        blink = null,
        react = null;
  final _StubNumber? mood;
  final _StubNumber? viseme;
  final _StubNumber? tuck;
  final _StubBool? speaking;
  final _StubNumber? intensity;
  final _StubNumber? lookX;
  final _StubNumber? lookY;
  final _StubTrigger? blink;
  final _StubTrigger? react;
}

class _StubNumber {
  double value = 0;
}

class _StubBool {
  bool value = false;
}

class _StubTrigger {
  void fire() {}
}

// ─────────────────────────────── Painter path ───────────────────────

@immutable
class _MoodProfile {
  const _MoodProfile({
    required this.breathAmplitudePx,
    required this.eyeOpen,
    required this.bodyScale,
    required this.eyeXShift,
    required this.eyeYShift,
    required this.glow,
  });
  final double breathAmplitudePx;
  final double eyeOpen;
  final double bodyScale;
  final double eyeXShift;
  final double eyeYShift;
  final double glow;

  @override
  bool operator ==(Object other) =>
      other is _MoodProfile &&
      other.breathAmplitudePx == breathAmplitudePx &&
      other.eyeOpen == eyeOpen &&
      other.bodyScale == bodyScale &&
      other.eyeXShift == eyeXShift &&
      other.eyeYShift == eyeYShift &&
      other.glow == glow;

  @override
  int get hashCode => Object.hash(
        breathAmplitudePx,
        eyeOpen,
        bodyScale,
        eyeXShift,
        eyeYShift,
        glow,
      );
}

class _MezaPainter extends CustomPainter {
  _MezaPainter({
    required this.palette,
    required this.profile,
    required this.breathAmplitude,
    required this.blinkSquint,
    required this.reactionScale,
    required this.squeezeX,
    required this.squeezeY,
    required this.panDx,
    required this.panDy,
    required this.gazeOffset,
    required this.pupilSharpness,
    required this.mouth,
    required this.speakingGlow,
    required this.tuckDir,
    required this.tuckProgress,
    this.listenBobOffset = 0.0,
    this.processingScale = 1.0,
    this.excitedBounceOffset = 0.0,
  });

  final VoicePalette palette;
  final _MoodProfile profile;
  final double breathAmplitude;
  final double blinkSquint;
  final double reactionScale;
  final double squeezeX;
  final double squeezeY;
  final double panDx;
  final double panDy;
  final Offset gazeOffset;
  final double pupilSharpness;
  final VisemeShape mouth;
  final double speakingGlow;
  final TuckDirection tuckDir;
  final double tuckProgress;

  /// Vertical offset in pixels driven by VAD amplitude during listening.
  /// Positive = character moves up (away from bottom of canvas).
  final double listenBobOffset;

  /// Scale multiplier driven by the processing-pulse controller.
  /// Applied to the body radius so the whole character breathes slightly.
  final double processingScale;

  /// Upward spring-bounce offset (px) from the excited-bounce controller.
  final double excitedBounceOffset;

  @override
  void paint(Canvas canvas, Size size) {
    final centerX = size.width / 2 + panDx;
    // Subtract bob and bounce offsets — negative Y moves character upward,
    // creating the lean-in (listen) and spring-jump (excited) effects.
    final centerY =
        size.height / 2 + panDy - listenBobOffset - excitedBounceOffset;

    // Face-tuck: the whole face rotates away along a pivot at the
    // base of the head. tuckProgress ramps from 0→1 as the tuck
    // engages; body stays put, just the face pivots.
    var faceRotation = 0.0;
    var faceSlide = 0.0;
    var faceFade = 0.0;
    switch (tuckDir) {
      case TuckDirection.left:
        faceRotation = -0.35 * tuckProgress;
        faceSlide = -size.width * 0.10 * tuckProgress;
      case TuckDirection.right:
        faceRotation = 0.35 * tuckProgress;
        faceSlide = size.width * 0.10 * tuckProgress;
      case TuckDirection.down:
        faceFade = 0.45 * tuckProgress;
      case TuckDirection.none:
        break;
    }

    final baseR = math.min(size.width, size.height) *
        0.42 *
        profile.bodyScale *
        reactionScale;
    // processingScale breathes the whole body during STT classification.
    final radius = (baseR + breathAmplitude) * processingScale;

    // Ambient glow when speaking or in a glow-mood.
    final glowStrength = profile.glow + speakingGlow;
    if (glowStrength > 0) {
      final glowPaint = Paint()
        ..shader = RadialGradient(
          colors: [
            palette.primary.withValues(alpha: glowStrength),
            palette.primary.withValues(alpha: 0),
          ],
        ).createShader(Rect.fromCircle(
          center: Offset(centerX, centerY),
          radius: radius * 1.6,
        ));
      canvas.drawCircle(Offset(centerX, centerY), radius * 1.6, glowPaint);
    }

    // Body.
    final body = Paint()
      ..shader = LinearGradient(
        begin: Alignment.topCenter,
        end: Alignment.bottomCenter,
        colors: palette.orbGradient,
      ).createShader(Rect.fromCircle(
        center: Offset(centerX, centerY),
        radius: radius,
      ));
    canvas.save();
    canvas.translate(centerX, centerY);
    canvas.scale(1 + squeezeX, 1 + squeezeY);
    canvas.translate(-centerX, -centerY);
    final path = _blobPath(centerX, centerY, radius, 5);
    canvas.drawPath(path, body);
    canvas.restore();

    // Face layer — rotates/slides on tuck. All features (eyes + mouth)
    // draw inside this transform so they move together.
    canvas.save();
    canvas.translate(centerX + faceSlide, centerY);
    canvas.rotate(faceRotation);
    canvas.translate(-centerX, -centerY);

    final paintDarkness = 0.88 - faceFade;
    _drawEyes(canvas, centerX, centerY, radius, paintDarkness);
    _drawMouth(canvas, centerX, centerY, radius, paintDarkness);

    canvas.restore();
  }

  void _drawEyes(
    Canvas canvas,
    double cx,
    double cy,
    double radius,
    double alphaMul,
  ) {
    final eyeRx = radius * (0.10 + pupilSharpness * 0.02);
    final eyeRyOpen = radius * 0.16 * profile.eyeOpen;
    final eyeRy = eyeRyOpen * blinkSquint.clamp(0.0, 1.0);
    final eyeOffsetX = radius * 0.28 + profile.eyeXShift;
    final eyeY = cy - radius * 0.14 + profile.eyeYShift;

    final eyePaint = Paint()
      ..color = const Color(0xFF1B1613).withValues(alpha: alphaMul);

    canvas.drawOval(
      Rect.fromCenter(
        center: Offset(
          cx - eyeOffsetX + gazeOffset.dx,
          eyeY + gazeOffset.dy,
        ),
        width: eyeRx * 2,
        height: eyeRy * 2,
      ),
      eyePaint,
    );
    canvas.drawOval(
      Rect.fromCenter(
        center: Offset(
          cx + eyeOffsetX + gazeOffset.dx,
          eyeY + gazeOffset.dy,
        ),
        width: eyeRx * 2,
        height: eyeRy * 2,
      ),
      eyePaint,
    );

    if (eyeRy > 2) {
      final hl = Paint()..color = palette.primary.withValues(alpha: 0.22);
      canvas.drawOval(
        Rect.fromCenter(
          center: Offset(
            cx - eyeOffsetX + gazeOffset.dx - eyeRx * 0.25,
            eyeY + gazeOffset.dy - eyeRy * 0.35,
          ),
          width: eyeRx * 0.5,
          height: eyeRy * 0.4,
        ),
        hl,
      );
      canvas.drawOval(
        Rect.fromCenter(
          center: Offset(
            cx + eyeOffsetX + gazeOffset.dx - eyeRx * 0.25,
            eyeY + gazeOffset.dy - eyeRy * 0.35,
          ),
          width: eyeRx * 0.5,
          height: eyeRy * 0.4,
        ),
        hl,
      );
    }
  }

  void _drawMouth(
    Canvas canvas,
    double cx,
    double cy,
    double radius,
    double alphaMul,
  ) {
    // Mouth coordinates are fractional relative to radius.
    // Anchor point sits slightly below centre.
    final ringPath = Path();
    final ring = mouth.ring;
    if (ring.length < 2) return;

    // If the shape is a thin line (rest / fv), draw it as a soft
    // stroked arc rather than a filled region.
    final isThin = mouth.fillOpen < 0.1;

    final points = ring
        .map((p) => Offset(cx + p.$1 * radius, cy + p.$2 * radius))
        .toList(growable: false);

    if (isThin) {
      final stroke = Paint()
        ..color = const Color(0xFF1B1613).withValues(alpha: alphaMul * 0.7)
        ..style = PaintingStyle.stroke
        ..strokeWidth = math.max(1.5, radius * 0.025)
        ..strokeCap = StrokeCap.round;
      ringPath.moveTo(points.first.dx, points.first.dy);
      if (points.length == 2) {
        ringPath.quadraticBezierTo(
          (points[0].dx + points[1].dx) / 2,
          (points[0].dy + points[1].dy) / 2 + radius * 0.02,
          points[1].dx,
          points[1].dy,
        );
      } else {
        for (var i = 1; i < points.length; i++) {
          ringPath.lineTo(points[i].dx, points[i].dy);
        }
      }
      canvas.drawPath(ringPath, stroke);
      return;
    }

    // Open mouth: fill outline, then draw an inner dark opening,
    // optional teeth strip, optional tongue flash.
    ringPath.moveTo(points.first.dx, points.first.dy);
    for (var i = 1; i < points.length; i++) {
      ringPath.lineTo(points[i].dx, points[i].dy);
    }
    ringPath.close();

    // Outer lip outline — slightly darker than the body.
    final lip = Paint()
      ..color = const Color(0xFF2A1F1A).withValues(alpha: alphaMul * 0.85);
    canvas.drawPath(ringPath, lip);

    // Inner cavity — a smaller ellipse at the mouth's geometric centre.
    final cxs = points.map((p) => p.dx).reduce((a, b) => a + b) / points.length;
    final cys = points.map((p) => p.dy).reduce((a, b) => a + b) / points.length;
    final inW = radius * 0.18 * mouth.fillOpen + radius * 0.04;
    final inH = radius * 0.12 * mouth.fillOpen + radius * 0.02;

    final cavity = Paint()
      ..color = const Color(0xFF0B0503).withValues(alpha: alphaMul);
    canvas.drawOval(
      Rect.fromCenter(
        center: Offset(cxs, cys),
        width: inW * 2,
        height: inH * 2,
      ),
      cavity,
    );

    if (mouth.teeth) {
      final teeth = Paint()
        ..color = const Color(0xFFF5EDE0).withValues(alpha: alphaMul * 0.9);
      canvas.drawRect(
        Rect.fromCenter(
          center: Offset(cxs, cys - inH * 0.6),
          width: inW * 1.6,
          height: inH * 0.35,
        ),
        teeth,
      );
    }

    if (mouth.tongue) {
      final tongue = Paint()
        ..color = const Color(0xFFCB7060).withValues(alpha: alphaMul * 0.9);
      canvas.drawOval(
        Rect.fromCenter(
          center: Offset(cxs, cys + inH * 0.3),
          width: inW * 0.8,
          height: inH * 0.6,
        ),
        tongue,
      );
    }
  }

  /// Build the body outline using a small set of cubic Bézier
  /// segments rather than a many-sided polygon. The landing-page SVG
  /// uses four curves to describe Meza's silhouette; we do the same
  /// here so the Android painter matches the web rendering — on the
  /// old polygon-path code she read as a faceted pumpkin at 200 px.
  ///
  /// The seven control points are driven off a tiny sin-wobble so
  /// Meza still breathes, but the curves themselves guarantee a
  /// smooth silhouette at any zoom level.
  Path _blobPath(double cx, double cy, double radius, int bumps) {
    // Parametric quad-curve squircle. Eight anchor points around the
    // circumference with per-quadrant control points tuned for a soft
    // sponge silhouette. The `wobble` parameter breathes the whole
    // outline in and out without changing its topology.
    final path = Path();
    final wobble = math.sin(bumps.toDouble()) * (radius * 0.012);
    final r = radius + wobble;

    // Horizontal radius is slightly wider than vertical — makes her
    // feel grounded instead of perfectly spherical.
    final rx = r * 1.03;
    final ry = r * 0.97;

    // Magic number for approximating a circle with cubic Béziers.
    const k = 0.5522847498;
    final kx = rx * k;
    final ky = ry * k;

    final top = Offset(cx, cy - ry);
    final right = Offset(cx + rx, cy);
    final bottom = Offset(cx, cy + ry);
    final left = Offset(cx - rx, cy);

    path.moveTo(top.dx, top.dy);
    path.cubicTo(
      top.dx + kx,
      top.dy,
      right.dx,
      right.dy - ky,
      right.dx,
      right.dy,
    );
    path.cubicTo(
      right.dx,
      right.dy + ky,
      bottom.dx + kx,
      bottom.dy,
      bottom.dx,
      bottom.dy,
    );
    path.cubicTo(
      bottom.dx - kx,
      bottom.dy,
      left.dx,
      left.dy + ky,
      left.dx,
      left.dy,
    );
    path.cubicTo(
      left.dx,
      left.dy - ky,
      top.dx - kx,
      top.dy,
      top.dx,
      top.dy,
    );
    path.close();
    return path;
  }

  @override
  bool shouldRepaint(covariant _MezaPainter old) => true;
}
