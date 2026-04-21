import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/memory/memory_timeline.dart';

Widget _host(Widget child) => MaterialApp(home: Scaffold(body: child));

void main() {
  testWidgets('empty state renders gentle copy', (tester) async {
    await tester
        .pumpWidget(_host(const MemoryTimeline(memories: <TimelineMemory>[])));
    expect(find.textContaining("haven't saved"), findsOneWidget);
  });

  testWidgets('renders memories newest first', (tester) async {
    final now = DateTime.now().toUtc().millisecondsSinceEpoch ~/ 1000;
    await tester.pumpWidget(_host(MemoryTimeline(memories: [
      TimelineMemory(
        id: 'a',
        bodyPlaintext: 'old thing',
        capturedAtUnix: now - 100 * 86400,
      ),
      TimelineMemory(
        id: 'b',
        bodyPlaintext: 'new thing',
        capturedAtUnix: now - 1 * 86400,
      ),
    ])));
    final newY = tester.getTopLeft(find.text('new thing')).dy;
    final oldY = tester.getTopLeft(find.text('old thing')).dy;
    expect(newY < oldY, true);
  });

  testWidgets('timestamp copy never cites day counts', (tester) async {
    final now = DateTime.now().toUtc().millisecondsSinceEpoch ~/ 1000;
    await tester.pumpWidget(_host(MemoryTimeline(memories: [
      TimelineMemory(
        id: 'a',
        bodyPlaintext: 'x',
        capturedAtUnix: now - 20 * 86400,
      ),
      TimelineMemory(
        id: 'b',
        bodyPlaintext: 'y',
        capturedAtUnix: now - 200 * 86400,
      ),
    ])));
    // Banned metric-cited phrases should not appear.
    expect(find.textContaining('days'), findsNothing);
    expect(find.textContaining('ago'), findsWidgets); // "some time ago" is fine
    expect(find.textContaining('earlier this month'), findsOneWidget);
  });

  testWidgets('onTap fires with the tapped memory', (tester) async {
    final now = DateTime.now().toUtc().millisecondsSinceEpoch ~/ 1000;
    TimelineMemory? tapped;
    await tester.pumpWidget(_host(MemoryTimeline(
      memories: [
        TimelineMemory(id: 'a', bodyPlaintext: 'hi', capturedAtUnix: now),
      ],
      onTap: (m) => tapped = m,
    )));
    await tester.tap(find.text('hi'));
    await tester.pump();
    expect(tapped?.id, 'a');
  });
}
