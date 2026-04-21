import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/recovery/quiz_screen.dart';

Widget _host(Widget child) => MaterialApp(home: child);

void main() {
  testWidgets('multiple-choice answer: correct pick passes', (tester) async {
    Map<String, bool>? outcome;
    bool? passed;
    await tester.pumpWidget(_host(QuizScreen(
      questions: const [
        QuizQuestionView(
          id: 'q1',
          prompt: 'who was with you in Lisbon?',
          choices: ['Ade', 'Kemi', 'Chidi', 'Tunde'],
          correctChoiceIndex: 1,
        ),
      ],
      passThreshold: 1,
      onComplete: (o, p) {
        outcome = o;
        passed = p;
      },
    )));
    await tester.tap(find.text('Kemi'));
    await tester.pump();
    await tester.tap(find.text('finish'));
    await tester.pump();
    expect(outcome?['q1'], true);
    expect(passed, true);
  });

  testWidgets('wrong pick fails, warm close copy, no right-answer reveal',
      (tester) async {
    bool? passed;
    await tester.pumpWidget(_host(QuizScreen(
      questions: const [
        QuizQuestionView(
          id: 'q1',
          prompt: 'who was with you in Lisbon?',
          choices: ['Ade', 'Kemi'],
          correctChoiceIndex: 0,
        ),
      ],
      passThreshold: 1,
      onComplete: (_, p) => passed = p,
    )));
    await tester.tap(find.text('Kemi')); // wrong
    await tester.pump();
    await tester.tap(find.text('finish'));
    await tester.pump();
    expect(passed, false);
    // The result view never reveals which was correct.
    expect(find.textContaining('Ade'), findsNothing);
    expect(find.textContaining('correct'), findsNothing);
    expect(find.textContaining("don't think that was you"), findsOneWidget);
  });

  testWidgets('next disabled until a choice is picked', (tester) async {
    await tester.pumpWidget(_host(QuizScreen(
      questions: const [
        QuizQuestionView(
          id: 'q1',
          prompt: 'who was with you?',
          choices: ['a', 'b'],
          correctChoiceIndex: 0,
        ),
        QuizQuestionView(
          id: 'q2',
          prompt: 'where?',
        ),
      ],
      passThreshold: 2,
      onComplete: (_, __) {},
    )));
    // No selection yet — finish/next should be disabled.
    final btn = tester.widget<ElevatedButton>(find.byType(ElevatedButton));
    expect(btn.onPressed, isNull);
  });

  testWidgets('progress bar present without citing "question N of M"',
      (tester) async {
    await tester.pumpWidget(_host(QuizScreen(
      questions: const [
        QuizQuestionView(
          id: 'q',
          prompt: 'hi',
          choices: ['a', 'b'],
          correctChoiceIndex: 0,
        ),
      ],
      passThreshold: 1,
      onComplete: (_, __) {},
    )));
    expect(find.textContaining('of'), findsNothing);
    expect(find.textContaining('question 1'), findsNothing);
  });
}
