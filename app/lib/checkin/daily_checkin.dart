import 'dart:async';

import 'package:flutter/material.dart';

import '../api/dto.dart';
import '../design/tokens.dart';

/// Presents the opener returned by `/v1/checkin/plan`. Short,
/// emotion-framed, never scripted — see `docs/04-psychology.md`.
///
/// This widget renders the opener line and schedules an automatic
/// mic-opening cue after the `target_duration_secs` elapses (the
/// companion-view listener uses that cue to flip to listening state).
/// It does NOT speak — TTS is the companion's job.
class DailyCheckin extends StatefulWidget {
  const DailyCheckin({
    super.key,
    required this.plan,
    required this.handle,
    required this.timeOfDayPhrase,
    required this.nudgePhrase,
    required this.onMicOpen,
    this.onDismiss,
  });

  final CheckinPlan plan;

  /// Display handle for the local user's own greeting personalization.
  /// Optional — blank string is legal and the copy works without it.
  final String handle;

  /// Client-rendered time-of-day word ("morning", "evening"). Client
  /// resolves locale-correctly; server never guesses.
  final String timeOfDayPhrase;

  /// Active nudge text when the plan opener is `nudge`. Empty otherwise.
  final String nudgePhrase;

  /// Fired when the plan's duration window closes. Parent flips the
  /// companion avatar to listening state.
  final VoidCallback onMicOpen;

  /// User dismissed the check-in (swipe or tap "not now").
  final VoidCallback? onDismiss;

  @override
  State<DailyCheckin> createState() => _DailyCheckinState();
}

class _DailyCheckinState extends State<DailyCheckin> {
  Timer? _micTimer;

  @override
  void initState() {
    super.initState();
    // Silent plan → do nothing; we render empty and expire instantly.
    if (widget.plan.isSilent) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) widget.onMicOpen();
      });
      return;
    }
    _micTimer = Timer(
      Duration(seconds: widget.plan.targetDurationSecs),
      () {
        if (!mounted) return;
        if (widget.plan.openMicAfterOpener) widget.onMicOpen();
      },
    );
  }

  @override
  void dispose() {
    _micTimer?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    if (widget.plan.isSilent) {
      return const SizedBox.shrink();
    }
    final text = _resolveOpener(
      opener: widget.plan.opener,
      handle: widget.handle,
      timeOfDay: widget.timeOfDayPhrase,
      nudge: widget.nudgePhrase,
    );
    return GestureDetector(
      onTap: widget.onDismiss,
      child: Container(
        margin: const EdgeInsets.symmetric(horizontal: 24, vertical: 16),
        padding: const EdgeInsets.all(20),
        decoration: BoxDecoration(
          color: MezaColors.surfaceRaised,
          borderRadius: BorderRadius.circular(16),
        ),
        child: Text(
          text,
          style: MezaTypography.memoryContent(
            size: 20,
            soft: MezaTypography.frauncesSoft,
            color: MezaColors.inkPrimary,
          ),
        ),
      ),
    );
  }

  static String _resolveOpener({
    required String opener,
    required String handle,
    required String timeOfDay,
    required String nudge,
  }) {
    return switch (opener) {
      'gentle_hello' => 'mm, hey.',
      'time_of_day' =>
        timeOfDay.isEmpty ? 'hi there.' : '${timeOfDay.toLowerCase()}.',
      'just_thinking' => handle.isEmpty
          ? 'i was just thinking about you.'
          : 'i was just thinking about $handle.',
      'nudge' => nudge.isEmpty ? 'mm, hey.' : nudge,
      'user_leads' => '',
      _ => 'mm, hey.',
    };
  }
}
