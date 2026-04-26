// Briefing view-mode enum + shared_preferences persistence.
//
// Three surfaces share the same underlying `BriefingSet` data:
//
//   • grouped — the original 3-card flashcard deck grouped by category
//     (personal / career / news). Listen-first, swipe-between-cards.
//
//   • scroll  — a single horizontal scroll surface: each card fades in
//     and out as the user pans. High focus, instant preview, visually
//     quiet (inspired by the Cora "Today's Brief" layout).
//
//   • classic — email-client-style list. Date-range picker + label
//     chips up top; tap the summarise button to run a range-scoped
//     briefing pipeline over the unread-in-range set. Reply / compose
//     routes through the existing DraftComposer.
//
// The mode is persisted per-device so users land in their last-used
// view on next open. The key is local — no server round-trip — and
// defaults to grouped until the user changes it.

import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:shared_preferences/shared_preferences.dart';

enum BriefingViewMode {
  grouped,
  scroll,
  classic;

  static BriefingViewMode fromName(String? raw) {
    switch (raw) {
      case 'scroll':
        return BriefingViewMode.scroll;
      case 'classic':
        return BriefingViewMode.classic;
      case 'grouped':
      default:
        return BriefingViewMode.grouped;
    }
  }

  String get label => switch (this) {
        BriefingViewMode.grouped => 'Flashcards',
        BriefingViewMode.scroll => 'Scroll',
        BriefingViewMode.classic => 'Classic',
      };
}

const String _prefsKey = 'mezaam.briefings.view_mode';

/// Thin notifier that reads the saved mode on first watch and persists
/// every change. Callers `ref.watch(briefingViewModeProvider)` to render
/// and `ref.read(briefingViewModeProvider.notifier).set(mode)` to update.
class BriefingViewModeNotifier extends AsyncNotifier<BriefingViewMode> {
  SharedPreferences? _prefs;

  @override
  Future<BriefingViewMode> build() async {
    _prefs = await SharedPreferences.getInstance();
    return BriefingViewMode.fromName(_prefs!.getString(_prefsKey));
  }

  Future<void> set(BriefingViewMode next) async {
    state = AsyncValue.data(next);
    try {
      await _prefs?.setString(_prefsKey, next.name);
    } catch (e) {
      if (kDebugMode) {
        debugPrint('view_mode persist failed: $e');
      }
    }
  }
}

final briefingViewModeProvider =
    AsyncNotifierProvider<BriefingViewModeNotifier, BriefingViewMode>(
  BriefingViewModeNotifier.new,
);
