import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/companion/caption_surface.dart';
import 'package:mezaam/design/tokens.dart';

void main() {
  Widget host(Widget child) => MaterialApp(
        home: MezaTheme(child: Scaffold(body: child)),
      );

  testWidgets('empty lines render nothing (silence is a state)', (tester) async {
    await tester.pumpWidget(host(const CaptionSurface(lines: [])));
    expect(find.byType(Text), findsNothing);
  });

  testWidgets('null lines render nothing', (tester) async {
    await tester.pumpWidget(host(const CaptionSurface()));
    expect(find.byType(Text), findsNothing);
  });

  testWidgets('shows at most the last two lines', (tester) async {
    await tester.pumpWidget(host(const CaptionSurface(
      lines: [
        CaptionLine(text: 'first', speaker: CaptionSpeaker.meza),
        CaptionLine(text: 'second', speaker: CaptionSpeaker.user),
        CaptionLine(text: 'third', speaker: CaptionSpeaker.meza),
      ],
    )));
    expect(find.text('first'), findsNothing);
    expect(find.text('second'), findsOneWidget);
    expect(find.text('third'), findsOneWidget);
  });

  testWidgets('meza speaks one weight softer; user captions one firmer',
      (tester) async {
    await tester.pumpWidget(host(const CaptionSurface(
      lines: [
        CaptionLine(text: 'meza line', speaker: CaptionSpeaker.meza),
        CaptionLine(text: 'user line', speaker: CaptionSpeaker.user),
      ],
    )));
    final mezaStyle = tester.widget<Text>(find.text('meza line')).style!;
    final userStyle = tester.widget<Text>(find.text('user line')).style!;
    final mezaWeight = mezaStyle.fontVariations
        ?.firstWhere((v) => v.axis == 'wght')
        .value;
    final userWeight = userStyle.fontVariations
        ?.firstWhere((v) => v.axis == 'wght')
        .value;
    expect(mezaWeight, isNotNull);
    expect(userWeight, isNotNull);
    expect(mezaWeight! < userWeight!, isTrue,
        reason: 'Meza speaks softer than the user caption');
  });
}
