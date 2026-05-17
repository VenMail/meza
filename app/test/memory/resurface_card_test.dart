import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/memory/resurface_card.dart';

Widget _host(Widget child) => MaterialApp(home: Scaffold(body: child));

void main() {
  testWidgets('renders the memory and handle lead-in', (tester) async {
    await tester.pumpWidget(_host(ResurfaceCard(
      memoryPlaintext: 'we walked from the harbor up to the church',
      handle: 'Ade',
      onDismiss: () {},
      onLinger: () {},
    )));
    expect(
        find.textContaining('i was just thinking about Ade'), findsOneWidget);
    expect(find.textContaining('harbor'), findsOneWidget);
  });

  testWidgets('renders without handle when null', (tester) async {
    await tester.pumpWidget(_host(ResurfaceCard(
      memoryPlaintext: 'the sound of rain on the porch',
      onDismiss: () {},
      onLinger: () {},
    )));
    expect(find.text('i was just thinking about this.'), findsOneWidget);
  });

  testWidgets('never cites day counts or metrics', (tester) async {
    await tester.pumpWidget(_host(ResurfaceCard(
      memoryPlaintext: 'x',
      handle: 'Kemi',
      onDismiss: () {},
      onLinger: () {},
    )));
    expect(find.textContaining('days'), findsNothing);
    expect(find.textContaining('ago'), findsNothing);
    expect(find.textContaining("it's been"), findsNothing);
  });

  testWidgets('onLinger fires on "stay with it"', (tester) async {
    var lingered = 0;
    await tester.pumpWidget(_host(ResurfaceCard(
      memoryPlaintext: 'x',
      onDismiss: () {},
      onLinger: () => lingered++,
    )));
    await tester.tap(find.text('stay with it'));
    await tester.pump();
    expect(lingered, 1);
  });

  testWidgets('onDismiss fires on "not right now"', (tester) async {
    var dismissed = 0;
    await tester.pumpWidget(_host(ResurfaceCard(
      memoryPlaintext: 'x',
      onDismiss: () => dismissed++,
      onLinger: () {},
    )));
    await tester.tap(find.text('not right now'));
    await tester.pump();
    expect(dismissed, 1);
  });
}
