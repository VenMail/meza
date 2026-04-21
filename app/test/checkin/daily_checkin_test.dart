import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/api/dto.dart';
import 'package:mezaam/checkin/daily_checkin.dart';

Widget _host(Widget child) => MaterialApp(home: Scaffold(body: child));

void main() {
  testWidgets('silent plan renders nothing and calls onMicOpen immediately',
      (tester) async {
    var micOpens = 0;
    await tester.pumpWidget(_host(DailyCheckin(
      plan: const CheckinPlan(
        opener: 'user_leads',
        targetDurationSecs: 0,
        openMicAfterOpener: true,
      ),
      handle: '',
      timeOfDayPhrase: '',
      nudgePhrase: '',
      onMicOpen: () => micOpens++,
    )));
    await tester.pump();
    expect(find.byType(Text), findsNothing);
    expect(micOpens, 1);
  });

  testWidgets('gentle_hello opener renders warm copy', (tester) async {
    await tester.pumpWidget(_host(DailyCheckin(
      plan: const CheckinPlan(
        opener: 'gentle_hello',
        targetDurationSecs: 30,
        openMicAfterOpener: true,
      ),
      handle: 'Kemi',
      timeOfDayPhrase: 'morning',
      nudgePhrase: '',
      onMicOpen: () {},
    )));
    await tester.pump();
    expect(find.text('mm, hey.'), findsOneWidget);
  });

  testWidgets('time_of_day opener uses supplied phrase', (tester) async {
    await tester.pumpWidget(_host(DailyCheckin(
      plan: const CheckinPlan(
        opener: 'time_of_day',
        targetDurationSecs: 30,
        openMicAfterOpener: true,
      ),
      handle: '',
      timeOfDayPhrase: 'evening',
      nudgePhrase: '',
      onMicOpen: () {},
    )));
    await tester.pump();
    expect(find.text('evening.'), findsOneWidget);
  });

  testWidgets('just_thinking opener names the handle if present',
      (tester) async {
    await tester.pumpWidget(_host(DailyCheckin(
      plan: const CheckinPlan(
        opener: 'just_thinking',
        targetDurationSecs: 30,
        openMicAfterOpener: true,
      ),
      handle: 'Ade',
      timeOfDayPhrase: '',
      nudgePhrase: '',
      onMicOpen: () {},
    )));
    await tester.pump();
    expect(find.text('i was just thinking about Ade.'), findsOneWidget);
  });

  testWidgets('nudge opener renders the nudge phrase', (tester) async {
    await tester.pumpWidget(_host(DailyCheckin(
      plan: const CheckinPlan(
        opener: 'nudge',
        targetDurationSecs: 40,
        openMicAfterOpener: true,
      ),
      handle: '',
      timeOfDayPhrase: '',
      nudgePhrase: 'thinking of Kemi?',
      onMicOpen: () {},
    )));
    await tester.pump();
    expect(find.text('thinking of Kemi?'), findsOneWidget);
  });
}
