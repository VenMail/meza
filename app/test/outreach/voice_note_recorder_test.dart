import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/outreach/voice_note_recorder.dart';

Widget _host(Widget child) => MaterialApp(home: Scaffold(body: child));

void main() {
  testWidgets('prompt → record → stop → commit calls onCommit with the path',
      (tester) async {
    final ctrl = MockVoiceRecorder();
    String? committed;
    await tester.pumpWidget(_host(VoiceNoteRecorder(
      controller: ctrl,
      onCommit: (p) => committed = p,
      onCancel: () {},
    )));
    // Initial prompt stage.
    expect(find.text('record'), findsOneWidget);
    await tester.tap(find.text('record'));
    await tester.pump();
    expect(find.text('stop'), findsOneWidget);
    expect(find.text('listening'), findsOneWidget);

    await tester.tap(find.text('stop'));
    await tester.pump();
    // Review stage shows "use this" / "try again".
    expect(find.text('use this'), findsOneWidget);
    expect(find.text('try again'), findsOneWidget);

    await tester.tap(find.text('use this'));
    await tester.pump();
    expect(committed, 'memory://mock/voice-note.m4a');
  });

  testWidgets('cancel fires onCancel from any stage', (tester) async {
    var cancelled = 0;
    await tester.pumpWidget(_host(VoiceNoteRecorder(
      controller: MockVoiceRecorder(),
      onCommit: (_) {},
      onCancel: () => cancelled++,
    )));
    await tester.tap(find.byIcon(Icons.close));
    await tester.pump();
    expect(cancelled, 1);
  });

  testWidgets('retry sends user back to the record prompt', (tester) async {
    await tester.pumpWidget(_host(VoiceNoteRecorder(
      controller: MockVoiceRecorder(),
      onCommit: (_) {},
      onCancel: () {},
    )));
    await tester.tap(find.text('record'));
    await tester.pump();
    await tester.tap(find.text('stop'));
    await tester.pump();
    await tester.tap(find.text('try again'));
    await tester.pump();
    expect(find.text('record'), findsOneWidget);
  });

  testWidgets('recording surface never cites seconds or a count-down',
      (tester) async {
    await tester.pumpWidget(_host(VoiceNoteRecorder(
      controller: MockVoiceRecorder(),
      onCommit: (_) {},
      onCancel: () {},
    )));
    await tester.tap(find.text('record'));
    await tester.pump(const Duration(milliseconds: 500));
    expect(find.textContaining('s of '), findsNothing);
    expect(find.textContaining('remaining'), findsNothing);
  });
}
