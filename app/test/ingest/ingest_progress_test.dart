import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/ingest/ingest_progress.dart';

Widget _host(Widget child) => MaterialApp(home: child);

void main() {
  testWidgets('empty state renders warm copy', (tester) async {
    await tester.pumpWidget(_host(const IngestProgressScreen(batches: [])));
    expect(find.textContaining('nothing being brought in'), findsOneWidget);
  });

  testWidgets('running batch uses "reading through quietly"',
      (tester) async {
    await tester.pumpWidget(_host(IngestProgressScreen(
      batches: const [
        IngestBatchView(
          batchId: 'a',
          channel: 'gmail',
          status: IngestBatchStatus.running,
          totalItems: 100,
          processedItems: 10,
        ),
      ],
    )));
    expect(find.text('reading through quietly.'), findsOneWidget);
    expect(find.text('mail'), findsOneWidget);
  });

  testWidgets('failed state stays warm (never "failed")', (tester) async {
    await tester.pumpWidget(_host(IngestProgressScreen(
      batches: const [
        IngestBatchView(
          batchId: 'a',
          channel: 'wa_export',
          status: IngestBatchStatus.failed,
        ),
      ],
    )));
    expect(find.textContaining('stalled'), findsOneWidget);
    expect(find.text('failed'), findsNothing);
  });

  testWidgets('unknown-total falls back to indeterminate bar', (tester) async {
    await tester.pumpWidget(_host(IngestProgressScreen(
      batches: const [
        IngestBatchView(
          batchId: 'a',
          channel: 'photo_library',
          status: IngestBatchStatus.running,
          totalItems: null,
        ),
      ],
    )));
    final bar = tester.widget<LinearProgressIndicator>(
      find.byType(LinearProgressIndicator),
    );
    expect(bar.value, isNull);
  });

  testWidgets('never cites item counts or percentages', (tester) async {
    await tester.pumpWidget(_host(IngestProgressScreen(
      batches: const [
        IngestBatchView(
          batchId: 'a',
          channel: 'gmail',
          status: IngestBatchStatus.running,
          totalItems: 500,
          processedItems: 123,
        ),
      ],
    )));
    expect(find.textContaining('123'), findsNothing);
    expect(find.textContaining('of 500'), findsNothing);
    expect(find.textContaining('%'), findsNothing);
  });
}
