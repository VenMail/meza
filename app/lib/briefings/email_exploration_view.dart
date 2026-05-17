import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../api/providers.dart';
import '../design/palette.dart';
import '../design/typography.dart';
import '../mail/mail_store.dart';
import 'briefing_model.dart' as briefing;
import 'email_detail_view.dart';
import 'email_summary_card.dart';
import 'recommended_action_card.dart' as action_card;

class EmailExplorationView extends ConsumerWidget {
  const EmailExplorationView({
    super.key,
    required this.card,
    required this.envelopes,
  });

  final briefing.BriefingCard card;
  final List<MessageEnvelope> envelopes;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    return Scaffold(
      backgroundColor: MezaColors.surfaceVoid,
      appBar: AppBar(
        backgroundColor: MezaColors.surfaceVoid,
        elevation: 0,
        iconTheme: const IconThemeData(color: MezaColors.inkPrimary),
        title: Text(
          card.category.label,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: MezaTypography.labelLarge.copyWith(
            color: MezaColors.inkPrimary,
            fontWeight: FontWeight.w600,
          ),
        ),
      ),
      body: ListView(
        padding: const EdgeInsets.fromLTRB(0, 8, 0, 28),
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(20, 0, 20, 12),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  card.headline,
                  style: MezaTypography.titleLarge.copyWith(
                    color: MezaColors.inkPrimary,
                    fontWeight: FontWeight.w600,
                    height: 1.2,
                  ),
                ),
                const SizedBox(height: 6),
                Text(
                  '${envelopes.length} cited email${envelopes.length == 1 ? '' : 's'}',
                  style: MezaTypography.labelMedium.copyWith(
                    color: MezaColors.inkMuted,
                  ),
                ),
              ],
            ),
          ),
          for (final envelope in envelopes) ...[
            _EmailExplorationItem(
              card: card,
              envelope: envelope,
              recommendedAction: _actionFor(envelope),
            ),
          ],
        ],
      ),
    );
  }

  briefing.RecommendedAction? _actionFor(MessageEnvelope envelope) {
    final recommended = card.recommendedAction;
    if (recommended == null) return null;
    if (!_supportedRecommendation(recommended.kind)) return null;
    final targetIds =
        recommended.actionPlan?.citations ?? card.evidenceEmailIds;
    if (targetIds.isEmpty || targetIds.first == envelope.id) {
      return recommended;
    }
    return null;
  }

  bool _supportedRecommendation(briefing.RecommendedActionKind kind) {
    return switch (kind) {
      briefing.RecommendedActionKind.snooze ||
      briefing.RecommendedActionKind.forwardTo =>
        false,
      _ => true,
    };
  }
}

class _EmailExplorationItem extends ConsumerWidget {
  const _EmailExplorationItem({
    required this.card,
    required this.envelope,
    required this.recommendedAction,
  });

  final briefing.BriefingCard card;
  final MessageEnvelope envelope;
  final briefing.RecommendedAction? recommendedAction;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final atom = _atomFor(envelope.id);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        EmailSummaryCard(
          model: _summaryModel(atom),
          onTap: () => _openDetail(context),
          onLongPress: () => _openDetail(context),
        ),
        _EnvelopeMetaStrip(envelope: envelope),
        if (recommendedAction != null)
          action_card.RecommendedActionCard(
            action: _toActionCard(recommendedAction!),
            onSend: (body) => _queueRecommendedAction(
              context,
              ref,
              body: body,
            ),
            onEdit: () => _editRecommendedAction(context, ref),
            onSkip: () => _skipAction(context),
          ),
      ],
    );
  }

  EmailSummaryViewModel _summaryModel(briefing.NamedAtom? atom) {
    final geo = envelope.geo;
    return EmailSummaryViewModel(
      id: envelope.id,
      displayName: envelope.effectiveDisplayName,
      address: envelope.fromAddress,
      subject: envelope.subject.isEmpty ? '(no subject)' : envelope.subject,
      summary: _summary300(envelope.bodyPreview),
      sentAt: DateTime.fromMillisecondsSinceEpoch(envelope.sentAtMs).toLocal(),
      unread: envelope.unread,
      hasAttachments: envelope.hasAttachments,
      geo: geo == null
          ? null
          : briefing.GeoTag(country: geo.country, city: geo.city),
      authState: switch (envelope.authVerdict) {
        1 => AuthState.pass,
        -1 => AuthState.fail,
        _ => AuthState.unknown,
      },
      reasonTier: atom?.reasonTier,
      namedAtomClause: atom?.atom,
    );
  }

  briefing.NamedAtom? _atomFor(String messageId) {
    for (final bucket in card.dayBuckets) {
      for (final atom in bucket.namedAtoms) {
        if (atom.mailId == messageId) return atom;
      }
    }
    return null;
  }

  void _openDetail(BuildContext context) {
    HapticFeedback.selectionClick();
    Navigator.of(context).push(MaterialPageRoute<void>(
      builder: (_) => EmailDetailView(envelope: envelope, card: card),
    ));
  }

  Future<void> _queueRecommendedAction(
    BuildContext context,
    WidgetRef ref, {
    required String body,
  }) async {
    final action = recommendedAction;
    if (action == null) return;
    final store = ref.read(mailStoreProvider).asData?.value;
    if (store == null) return;
    final now = DateTime.now().millisecondsSinceEpoch;
    final op = _opFor(action.kind);
    final payloadMap = <String, Object?>{
      ...?_providerPayloadFor(action, op),
    };
    payloadMap.putIfAbsent('message_id', () => envelope.id);
    payloadMap.putIfAbsent('thread_id', () => envelope.threadId);
    payloadMap.putIfAbsent('subject', () => envelope.subject);
    payloadMap.putIfAbsent('to', () => envelope.fromAddress);
    payloadMap['body'] = body;
    final payload = jsonEncode(payloadMap);

    switch (action.kind) {
      case briefing.RecommendedActionKind.archive:
        await store.archive(messageId: envelope.id, nowMs: now);
      case briefing.RecommendedActionKind.markDone:
        await store.markRead(messageId: envelope.id, read: true, nowMs: now);
      case briefing.RecommendedActionKind.reply:
      case briefing.RecommendedActionKind.replyAll:
      case briefing.RecommendedActionKind.decline:
      case briefing.RecommendedActionKind.acceptMeeting:
      case briefing.RecommendedActionKind.proposeTime:
      case briefing.RecommendedActionKind.snooze:
      case briefing.RecommendedActionKind.unsubscribe:
      case briefing.RecommendedActionKind.forwardTo:
        await store.enqueueOutbound(
          accountId: envelope.accountId,
          op: op,
          payloadJson: payload,
          idempotencyKey: '${op}_${envelope.id}_$now',
          nowMs: now,
        );
    }
    await _ackActed(ref);

    if (!context.mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(
        content: Text('Action queued'),
        duration: Duration(seconds: 2),
      ),
    );
  }

  Future<void> _editRecommendedAction(
    BuildContext context,
    WidgetRef ref,
  ) async {
    final action = recommendedAction;
    if (action == null) return;
    final body = await _showEditBodyDialog(context, action);
    if (body == null) return;
    if (!context.mounted) return;
    await _queueRecommendedAction(context, ref, body: body);
  }

  void _skipAction(BuildContext context) {
    HapticFeedback.selectionClick();
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(
        content: Text('Skipped for this briefing'),
        duration: Duration(seconds: 2),
      ),
    );
  }

  Future<void> _ackActed(WidgetRef ref) async {
    try {
      final client = ref.read(gatewayClientProvider);
      final userId = ref.read(currentUserIdProvider);
      await client.ackBriefedItems(
        userId: userId,
        emailIds: [envelope.id],
      );
    } catch (_) {
      // Local action already landed; ack only improves future briefing dedup.
    }
  }

  String _opFor(briefing.RecommendedActionKind kind) {
    return switch (kind) {
      briefing.RecommendedActionKind.reply => 'send_reply',
      briefing.RecommendedActionKind.replyAll => 'send_reply_all',
      briefing.RecommendedActionKind.decline => 'send_reply',
      briefing.RecommendedActionKind.acceptMeeting => 'accept_meeting',
      briefing.RecommendedActionKind.proposeTime => 'propose_time',
      briefing.RecommendedActionKind.snooze => 'snooze',
      briefing.RecommendedActionKind.unsubscribe => 'unsubscribe',
      briefing.RecommendedActionKind.forwardTo => 'forward_to_contact',
      briefing.RecommendedActionKind.archive => 'archive',
      briefing.RecommendedActionKind.markDone => 'mark_read',
    };
  }

  Map<String, dynamic>? _providerPayloadFor(
    briefing.RecommendedAction action,
    String op,
  ) {
    final providerOps = action.actionPlan?.providerOps;
    if (providerOps == null || providerOps.isEmpty) return null;
    for (final providerOp in providerOps) {
      if (providerOp.provider == 'mail' && providerOp.op == op) {
        return providerOp.payload;
      }
    }
    return null;
  }
}

Future<String?> _showEditBodyDialog(
  BuildContext context,
  briefing.RecommendedAction action,
) async {
  final controller = TextEditingController(text: action.bodyDraft ?? '');
  try {
    return await showDialog<String>(
      context: context,
      builder: (dialogContext) => AlertDialog(
        backgroundColor: MezaColors.surfaceRaised,
        title: Text(
          action.verbLabel.isEmpty ? 'Edit action' : action.verbLabel,
          style: MezaTypography.titleMedium.copyWith(
            color: MezaColors.inkPrimary,
            fontWeight: FontWeight.w700,
          ),
        ),
        content: TextField(
          controller: controller,
          autofocus: true,
          minLines: 4,
          maxLines: 8,
          decoration: const InputDecoration(labelText: 'Message'),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(dialogContext).pop(),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () {
              Navigator.of(dialogContext).pop(controller.text.trim());
            },
            child: const Text('Queue'),
          ),
        ],
      ),
    );
  } finally {
    controller.dispose();
  }
}

class _EnvelopeMetaStrip extends StatelessWidget {
  const _EnvelopeMetaStrip({required this.envelope});
  final MessageEnvelope envelope;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(36, 0, 36, 8),
      child: Wrap(
        spacing: 10,
        runSpacing: 6,
        children: [
          _MetaChip(icon: Icons.schedule, label: _dateLabel(envelope.sentAtMs)),
          _MetaChip(icon: Icons.public, label: _timezoneLabel()),
          _MetaChip(icon: Icons.verified_user_outlined, label: _authLabel()),
          if (envelope.isBulk)
            const _MetaChip(icon: Icons.campaign, label: 'Bulk'),
        ],
      ),
    );
  }

  String _dateLabel(int ms) {
    final dt = DateTime.fromMillisecondsSinceEpoch(ms).toLocal();
    final month = dt.month.toString().padLeft(2, '0');
    final day = dt.day.toString().padLeft(2, '0');
    final hour = dt.hour.toString().padLeft(2, '0');
    final minute = dt.minute.toString().padLeft(2, '0');
    return '${dt.year}-$month-$day $hour:$minute';
  }

  String _timezoneLabel() {
    final offset = DateTime.now().timeZoneOffset;
    final sign = offset.isNegative ? '-' : '+';
    final abs = offset.abs();
    final hours = abs.inHours.toString().padLeft(2, '0');
    final minutes = (abs.inMinutes % 60).toString().padLeft(2, '0');
    return 'UTC$sign$hours:$minutes';
  }

  String _authLabel() {
    return switch (envelope.authVerdict) {
      1 => 'Auth passed',
      -1 => 'Auth failed',
      _ => 'Auth unknown',
    };
  }
}

class _MetaChip extends StatelessWidget {
  const _MetaChip({required this.icon, required this.label});
  final IconData icon;
  final String label;

  @override
  Widget build(BuildContext context) {
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Icon(icon, size: 13, color: MezaColors.inkMuted),
        const SizedBox(width: 4),
        Text(
          label,
          style: MezaTypography.labelSmall.copyWith(
            color: MezaColors.inkMuted,
            fontWeight: FontWeight.w500,
          ),
        ),
      ],
    );
  }
}

action_card.RecommendedAction _toActionCard(briefing.RecommendedAction action) {
  return action_card.RecommendedAction(
    kind: _toActionKind(action.kind),
    verbLabel: action.verbLabel,
    bodyDraft: action.bodyDraft,
    rationale: action.rationale,
    confidence: _toConfidence(action.confidence),
  );
}

action_card.RecommendedActionKind _toActionKind(
  briefing.RecommendedActionKind kind,
) {
  return switch (kind) {
    briefing.RecommendedActionKind.reply =>
      action_card.RecommendedActionKind.reply,
    briefing.RecommendedActionKind.replyAll =>
      action_card.RecommendedActionKind.replyAll,
    briefing.RecommendedActionKind.decline =>
      action_card.RecommendedActionKind.decline,
    briefing.RecommendedActionKind.acceptMeeting =>
      action_card.RecommendedActionKind.acceptMeeting,
    briefing.RecommendedActionKind.proposeTime =>
      action_card.RecommendedActionKind.proposeTime,
    briefing.RecommendedActionKind.archive =>
      action_card.RecommendedActionKind.archive,
    briefing.RecommendedActionKind.snooze =>
      action_card.RecommendedActionKind.snooze,
    briefing.RecommendedActionKind.unsubscribe =>
      action_card.RecommendedActionKind.unsubscribe,
    briefing.RecommendedActionKind.forwardTo =>
      action_card.RecommendedActionKind.forwardTo,
    briefing.RecommendedActionKind.markDone =>
      action_card.RecommendedActionKind.markDone,
  };
}

action_card.RecommendationConfidence _toConfidence(
  briefing.RecommendedConfidence confidence,
) {
  return switch (confidence) {
    briefing.RecommendedConfidence.high =>
      action_card.RecommendationConfidence.high,
    briefing.RecommendedConfidence.medium =>
      action_card.RecommendationConfidence.medium,
    briefing.RecommendedConfidence.low =>
      action_card.RecommendationConfidence.low,
  };
}

String _summary300(String value) {
  final compact = value.trim().replaceAll(RegExp(r'\s+'), ' ');
  if (compact.length <= 300) return compact;
  final cut = compact.substring(0, 300);
  final lastSpace = cut.lastIndexOf(' ');
  return '${lastSpace > 220 ? cut.substring(0, lastSpace) : cut}...';
}
