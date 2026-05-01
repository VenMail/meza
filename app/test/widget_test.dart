import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/briefings/briefing_model.dart';
import 'package:mezaam/briefings/email_exploration_view.dart';
import 'package:mezaam/companion/meza_character.dart';
import 'package:mezaam/mail/mail_store.dart';

void main() {
  testWidgets('briefing email exploration renders cited messages',
      (WidgetTester tester) async {
    const card = BriefingCard(
      id: 'briefing-personal',
      category: BriefingCategory.personal,
      headline: 'Two inbox items need attention',
      spokenLine: 'Two inbox items need attention.',
      body: 'A compact briefing body.',
      citedEmailIds: ['mail-1'],
      diveInPrompts: [],
      mood: MezaMood.warm,
    );
    final envelope = MessageEnvelope(
      id: 'mail-1',
      accountId: 'acct-1',
      threadId: 'thread-1',
      messageUid: 'uid-1',
      subject: 'Partnership next steps',
      bodyPreview: 'Please review the draft terms and send your thoughts.',
      fromAddress: 'alex@example.com',
      fromDomain: 'example.com',
      fromDisplay: 'Alex Morgan',
      isOutbound: false,
      unread: true,
      hasAttachments: false,
      sentAtMs: DateTime(2026, 5, 1, 9, 30).millisecondsSinceEpoch,
      serverSeq: 7,
      authDkim: 1,
      authSpf: 1,
      authDmarc: 1,
    );

    await tester.pumpWidget(
      ProviderScope(
        child: MaterialApp(
          home: EmailExplorationView(card: card, envelopes: [envelope]),
        ),
      ),
    );

    expect(find.text('Two inbox items need attention'), findsOneWidget);
    expect(find.text('Partnership next steps'), findsOneWidget);
    expect(find.text('Alex Morgan'), findsOneWidget);
    expect(find.text('Auth passed'), findsOneWidget);
  });
}
