import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/briefings/conversation_view.dart';

void main() {
  testWidgets('composer starts with the supplied draft and sends reply-all',
      (tester) async {
    String? sentBody;
    List<String>? sentRecipients;

    await tester.pumpWidget(_host(ConversationView(
      subject: 'Proposal',
      initialDraft: 'Looks good to me.',
      participants: const [
        ConversationParticipant(
          address: 'ada@example.com',
          displayName: 'Ada',
        ),
        ConversationParticipant(
          address: 'ben@example.com',
          displayName: 'Ben',
        ),
      ],
      messages: [
        ConversationMessage(
          id: 'm1',
          fromAddress: 'ada@example.com',
          fromDisplay: 'Ada',
          sentAt: DateTime(2026, 5, 16, 10),
          body: 'Can you review?',
        ),
      ],
      onSendReply: ({required body, required recipients}) async {
        sentBody = body;
        sentRecipients = recipients;
      },
    )));

    expect(find.text('Looks good to me.'), findsOneWidget);

    await tester.tap(find.byIcon(Icons.arrow_upward));
    await tester.pumpAndSettle();

    expect(sentBody, 'Looks good to me.');
    expect(sentRecipients, ['ada@example.com', 'ben@example.com']);
  });

  testWidgets('composer can switch from reply-all to private reply',
      (tester) async {
    String? sentBody;
    List<String>? sentRecipients;

    await tester.pumpWidget(_host(ConversationView(
      subject: 'Proposal',
      initialDraft: 'Private note.',
      participants: const [
        ConversationParticipant(
          address: 'ada@example.com',
          displayName: 'Ada',
        ),
        ConversationParticipant(
          address: 'ben@example.com',
          displayName: 'Ben',
        ),
      ],
      messages: [
        ConversationMessage(
          id: 'm1',
          fromAddress: 'ada@example.com',
          fromDisplay: 'Ada',
          sentAt: DateTime(2026, 5, 16, 10),
          body: 'Can you review?',
        ),
        ConversationMessage(
          id: 'm2',
          fromAddress: 'ben@example.com',
          fromDisplay: 'Ben',
          sentAt: DateTime(2026, 5, 16, 11),
          body: 'Looping in here.',
        ),
      ],
      onSendReply: ({required body, required recipients}) async {
        sentBody = body;
        sentRecipients = recipients;
      },
    )));

    await tester.tap(find.textContaining('Replying to all'));
    await tester.pump();
    await tester.tap(find.byIcon(Icons.arrow_upward));
    await tester.pumpAndSettle();

    expect(sentBody, 'Private note.');
    expect(sentRecipients, ['ben@example.com']);
  });
}

Widget _host(Widget child) => MaterialApp(home: child);
