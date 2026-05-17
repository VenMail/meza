// Tier 2 / Tier 3 mail exploration surfaces.
//
// Tier 2 — [EmailDetailView]: sender identity (name + email + timezone +
// sent date), Tovbase enrichment (bio, trust tier, online profile links),
// a 300-char summary of the body, and a Meza-drafted recommended reply.
// Surfaces a "See full email" affordance that pushes Tier 3.
//
// Tier 3 — [EmailFullView]: complete body text + attachment list.
// Pulls on demand from `/v1/mail/messages/:id` so we don't bloat the
// envelope store.
//
// Both tiers render even when the gateway is offline — stored envelope
// fields (from_address, sent_at_ms, body_preview) drive a minimal view
// and the Tovbase block collapses to the plain email.

import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../api/gateway_client.dart';
import '../api/providers.dart';
import '../design/palette.dart';
import '../design/typography.dart';
import '../mail/mail_store.dart';
import 'briefing_model.dart' hide RecommendedAction, RecommendedActionKind;
import 'conversation_view.dart';
import 'recommended_action_card.dart';

class EmailDetailView extends ConsumerStatefulWidget {
  const EmailDetailView({
    super.key,
    required this.envelope,
    this.card,
  });

  final MessageEnvelope envelope;
  final BriefingCard? card;

  @override
  ConsumerState<EmailDetailView> createState() => _EmailDetailViewState();
}

class _EmailDetailViewState extends ConsumerState<EmailDetailView> {
  Future<Map<String, dynamic>?>? _enrichFuture;
  Future<GatewayActionPlan?>? _replyFuture;
  bool?
      _unreadOverride; // Local state to reflect mark read/unread changes immediately

  @override
  void initState() {
    super.initState();
    final client = ref.read(gatewayClientProvider);
    _enrichFuture = client.tovEnrich(email: widget.envelope.fromAddress);

    final userId = ref.read(currentUserIdProvider);
    _replyFuture = client.plannerThreadDraft(
      userId: userId,
      accountId: widget.envelope.accountId,
      messageId: widget.envelope.id,
      threadId: widget.envelope.threadId,
      intent: 'Draft a 2-3 sentence reply to the sender.',
      tone: 'natural and relationship-aware',
    );
  }

  @override
  Widget build(BuildContext context) {
    final env = widget.envelope;
    final summary = _summary(env.bodyPreview);
    return Scaffold(
      backgroundColor: MezaColors.surfaceVoid,
      appBar: AppBar(
        backgroundColor: MezaColors.surfaceVoid,
        elevation: 0,
        iconTheme: const IconThemeData(color: MezaColors.inkPrimary),
        title: Text(
          env.subject.isEmpty ? '(no subject)' : env.subject,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: MezaTypography.labelLarge.copyWith(
            color: MezaColors.inkPrimary,
            fontWeight: FontWeight.w600,
          ),
        ),
      ),
      body: ListView(
        padding: const EdgeInsets.fromLTRB(20, 12, 20, 24),
        children: [
          _SenderHeader(envelope: env, enrichFuture: _enrichFuture),
          const SizedBox(height: 20),
          _ActionBar(
            envelope: env,
            isUnread: _unreadOverride ?? env.unread,
            onToggleRead: (bool newUnread) {
              setState(() {
                _unreadOverride = newUnread;
              });
            },
          ),
          const SizedBox(height: 20),
          const _SectionLabel(label: 'Summary'),
          const SizedBox(height: 6),
          Text(
            summary,
            style: MezaTypography.bodyLarge.copyWith(
              color: MezaColors.inkPrimary,
              height: 1.45,
            ),
          ),
          const SizedBox(height: 20),
          const _SectionLabel(label: 'Recommended reply'),
          const SizedBox(height: 6),
          _RecommendedReplyCard(
            envelope: env,
            replyFuture: _replyFuture,
            card: widget.card,
          ),
          const SizedBox(height: 28),
          _FullEmailButton(envelope: env),
        ],
      ),
    );
  }

  String _summary(String preview) {
    final trimmed = preview.trim();
    if (trimmed.length <= 300) return trimmed;
    final cut = trimmed.substring(0, 300);
    final lastSpace = cut.lastIndexOf(' ');
    return '${lastSpace > 200 ? cut.substring(0, lastSpace) : cut}…';
  }
}

class _SenderHeader extends StatelessWidget {
  const _SenderHeader({required this.envelope, required this.enrichFuture});

  final MessageEnvelope envelope;
  final Future<Map<String, dynamic>?>? enrichFuture;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.fromLTRB(18, 16, 18, 16),
      decoration: BoxDecoration(
        color: MezaColors.surfaceRaised,
        borderRadius: BorderRadius.circular(18),
        border: Border.all(color: MezaColors.inkSubtle.withValues(alpha: 0.15)),
      ),
      child: FutureBuilder<Map<String, dynamic>?>(
        future: enrichFuture,
        builder: (context, snap) {
          final enr = snap.data;
          final name = (enr?['display_name'] as String?) ?? '';
          final trustScore = (enr?['trust_score'] as int?) ?? 0;
          final tier = (enr?['tier'] as String?) ?? '';
          final profileUrl = enr?['profile_url'] as String?;
          final profiles = ((enr?['profiles'] as List?) ?? const [])
              .whereType<Map<dynamic, dynamic>>()
              .map((m) => m.cast<String, dynamic>())
              .toList();
          final loading = snap.connectionState == ConnectionState.waiting;

          return Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          name.isNotEmpty ? name : envelope.fromAddress,
                          style: MezaTypography.labelLarge.copyWith(
                            color: MezaColors.inkPrimary,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                        if (name.isNotEmpty) ...[
                          const SizedBox(height: 2),
                          Text(
                            envelope.fromAddress,
                            style: MezaTypography.labelSmall.copyWith(
                              color: MezaColors.inkMuted,
                            ),
                          ),
                        ],
                      ],
                    ),
                  ),
                  if (!loading && (tier.isNotEmpty || trustScore > 0))
                    _TrustBadge(tier: tier, score: trustScore),
                ],
              ),
              const SizedBox(height: 10),
              Row(
                children: [
                  const Icon(Icons.schedule,
                      size: 13, color: MezaColors.inkMuted),
                  const SizedBox(width: 5),
                  Text(
                    _formatDateTime(envelope.sentAtMs),
                    style: MezaTypography.labelSmall.copyWith(
                      color: MezaColors.inkMuted,
                    ),
                  ),
                  const SizedBox(width: 12),
                  const Icon(Icons.public,
                      size: 13, color: MezaColors.inkMuted),
                  const SizedBox(width: 5),
                  Text(
                    _timezoneLabel(),
                    style: MezaTypography.labelSmall.copyWith(
                      color: MezaColors.inkMuted,
                    ),
                  ),
                ],
              ),
              if (profileUrl != null && profileUrl.isNotEmpty) ...[
                const SizedBox(height: 10),
                InkWell(
                  onTap: () async {
                    await Clipboard.setData(ClipboardData(text: profileUrl));
                    if (context.mounted) {
                      ScaffoldMessenger.of(context).showSnackBar(
                        const SnackBar(
                          content: Text('Trustgate link copied'),
                          duration: Duration(seconds: 2),
                        ),
                      );
                    }
                  },
                  child: Row(
                    children: [
                      const Icon(Icons.link,
                          size: 13, color: MezaColors.accentEmber),
                      const SizedBox(width: 4),
                      Flexible(
                        child: Text(
                          profileUrl,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: MezaTypography.labelSmall.copyWith(
                            color: MezaColors.accentEmber,
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ],
              if (profiles.isNotEmpty) ...[
                const SizedBox(height: 10),
                Wrap(
                  spacing: 8,
                  runSpacing: 6,
                  children: profiles
                      .take(6)
                      .map((p) => _PlatformChip(profile: p))
                      .toList(),
                ),
              ],
              if (loading) ...[
                const SizedBox(height: 10),
                Text(
                  'Looking up Trustgate identity…',
                  style: MezaTypography.labelSmall.copyWith(
                    color: MezaColors.inkMuted,
                    fontStyle: FontStyle.italic,
                  ),
                ),
              ],
            ],
          );
        },
      ),
    );
  }

  String _formatDateTime(int ms) {
    final dt = DateTime.fromMillisecondsSinceEpoch(ms).toLocal();
    final mm = dt.month.toString().padLeft(2, '0');
    final dd = dt.day.toString().padLeft(2, '0');
    final hh = dt.hour.toString().padLeft(2, '0');
    final mi = dt.minute.toString().padLeft(2, '0');
    return '${dt.year}-$mm-$dd · $hh:$mi';
  }

  String _timezoneLabel() {
    final offset = DateTime.now().timeZoneOffset;
    final sign = offset.isNegative ? '-' : '+';
    final h = offset.inHours.abs().toString().padLeft(2, '0');
    final m = (offset.inMinutes.abs() % 60).toString().padLeft(2, '0');
    final name = DateTime.now().timeZoneName;
    return '$name (UTC$sign$h:$m)';
  }
}

class _TrustBadge extends StatelessWidget {
  const _TrustBadge({required this.tier, required this.score});

  final String tier;
  final int score;

  /// Score floor below which the numeric value adds noise rather than
  /// signal — we hide the count and lean on the tier word.
  static const int _showScoreFloor = 30;

  @override
  Widget build(BuildContext context) {
    final color = _tierColor(tier);
    final word = (tier.isEmpty ? 'unknown' : tier).toLowerCase();
    final showScore = score >= _showScoreFloor;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
      decoration: BoxDecoration(
        // Subtler — hairline border, no fill. Lets the badge sit
        // alongside the sender name without competing for visual
        // weight. Apple Mail's "verified" treatment is the reference.
        borderRadius: BorderRadius.circular(999),
        border: Border.all(color: color.withValues(alpha: 0.35), width: 0.5),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Container(
            width: 6,
            height: 6,
            decoration: BoxDecoration(
              shape: BoxShape.circle,
              color: color.withValues(alpha: 0.85),
            ),
          ),
          const SizedBox(width: 6),
          Text(
            word,
            style: MezaTypography.labelSmall.copyWith(
              color: color,
              fontWeight: FontWeight.w600,
              letterSpacing: 0.4,
            ),
          ),
          if (showScore) ...[
            const SizedBox(width: 6),
            Text(
              '·',
              style: MezaTypography.labelSmall.copyWith(
                color: MezaColors.inkSubtle,
              ),
            ),
            const SizedBox(width: 6),
            Text(
              '$score',
              style: MezaTypography.labelSmall.copyWith(
                color: MezaColors.inkMuted,
                fontWeight: FontWeight.w500,
                fontFeatures: const [FontFeature.tabularFigures()],
              ),
            ),
          ],
        ],
      ),
    );
  }

  Color _tierColor(String tier) {
    switch (tier.toLowerCase()) {
      case 'trusted':
      case 'verified':
        return MezaColors.accentEmerald;
      case 'known':
        return MezaColors.accentEmber;
      case 'unknown':
        return MezaColors.inkMuted;
      case 'risky':
      case 'blocked':
        return MezaColors.accentEmber.withValues(alpha: 0.95);
      default:
        return MezaColors.inkMuted;
    }
  }
}

class _PlatformChip extends StatelessWidget {
  const _PlatformChip({required this.profile});

  final Map<String, dynamic> profile;

  @override
  Widget build(BuildContext context) {
    final platform = (profile['platform'] as String?) ?? '';
    final handle = (profile['handle'] as String?) ?? '';
    final verified = (profile['is_verified'] as bool?) ?? false;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
      decoration: BoxDecoration(
        color: MezaColors.surfaceOverlay,
        borderRadius: BorderRadius.circular(999),
        border: Border.all(
          color: MezaColors.inkSubtle.withValues(alpha: 0.2),
          width: 0.5,
        ),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Text(
            platform,
            style: MezaTypography.labelSmall.copyWith(
              color: MezaColors.inkMuted,
              fontWeight: FontWeight.w600,
            ),
          ),
          const SizedBox(width: 4),
          Text(
            handle,
            style: MezaTypography.labelSmall.copyWith(
              color: MezaColors.inkPrimary,
            ),
          ),
          if (verified) ...[
            const SizedBox(width: 4),
            const Icon(Icons.verified, size: 12, color: MezaColors.accentEmber),
          ],
        ],
      ),
    );
  }
}

class _ActionBar extends ConsumerWidget {
  const _ActionBar({
    required this.envelope,
    required this.isUnread,
    required this.onToggleRead,
  });
  final MessageEnvelope envelope;
  final bool isUnread;
  final ValueChanged<bool> onToggleRead;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    return Row(
      children: [
        _ActionButton(
          icon: isUnread ? Icons.mark_email_read : Icons.mark_email_unread,
          label: isUnread ? 'Mark read' : 'Mark unread',
          onTap: () => _toggleRead(context, ref),
        ),
        const SizedBox(width: 12),
        _ActionButton(
          icon: Icons.archive_outlined,
          label: 'Archive',
          onTap: () => _archive(context, ref),
        ),
      ],
    );
  }

  Future<void> _toggleRead(BuildContext context, WidgetRef ref) async {
    HapticFeedback.mediumImpact();
    final storeAsync = ref.read(mailStoreProvider);
    final store = storeAsync.asData?.value;
    if (store == null) return;

    final messenger = ScaffoldMessenger.of(context);
    final newReadState = isUnread; // if currently unread, mark as read (true)
    try {
      await store.markRead(
        messageId: envelope.id,
        read: newReadState, // true = mark read, false = mark unread
        nowMs: DateTime.now().millisecondsSinceEpoch,
      );
      if (newReadState) {
        await _ackActed(ref);
      }
      // Update local state to reflect the toggle
      onToggleRead(!isUnread);
      messenger.showSnackBar(
        SnackBar(
          content: Text(isUnread ? 'Mark read queued' : 'Mark unread queued'),
          duration: const Duration(seconds: 2),
        ),
      );
    } catch (e) {
      messenger.showSnackBar(
        SnackBar(
          content: Text('Failed to update: $e'),
          duration: const Duration(seconds: 2),
        ),
      );
    }
  }

  Future<void> _archive(BuildContext context, WidgetRef ref) async {
    HapticFeedback.mediumImpact();
    final storeAsync = ref.read(mailStoreProvider);
    final store = storeAsync.asData?.value;
    if (store == null) return;

    final messenger = ScaffoldMessenger.of(context);
    try {
      await store.archive(
        messageId: envelope.id,
        nowMs: DateTime.now().millisecondsSinceEpoch,
      );
      await _ackActed(ref);
      messenger.showSnackBar(
        SnackBar(
          content: const Text('Archive queued'),
          duration: const Duration(seconds: 2),
          action: SnackBarAction(
            label: 'Undo',
            onPressed: () async {
              await store.undoArchive(messageId: envelope.id);
            },
          ),
        ),
      );
    } catch (e) {
      messenger.showSnackBar(
        SnackBar(
          content: Text('Failed to archive: $e'),
          duration: const Duration(seconds: 2),
        ),
      );
    }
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
}

class _ActionButton extends StatelessWidget {
  const _ActionButton({
    required this.icon,
    required this.label,
    required this.onTap,
  });

  final IconData icon;
  final String label;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(12),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 10),
        decoration: BoxDecoration(
          color: MezaColors.surfaceRaised,
          borderRadius: BorderRadius.circular(12),
          border: Border.all(
            color: MezaColors.inkSubtle.withValues(alpha: 0.15),
            width: 0.5,
          ),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(icon, size: 18, color: MezaColors.inkPrimary),
            const SizedBox(width: 8),
            Text(
              label,
              style: MezaTypography.labelMedium.copyWith(
                color: MezaColors.inkPrimary,
                fontWeight: FontWeight.w500,
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _SectionLabel extends StatelessWidget {
  const _SectionLabel({required this.label});
  final String label;

  @override
  Widget build(BuildContext context) {
    return Text(
      label.toUpperCase(),
      style: MezaTypography.labelSmall.copyWith(
        color: MezaColors.accentEmber,
        letterSpacing: 2,
        fontWeight: FontWeight.w600,
      ),
    );
  }
}

class _RecommendedReplyCard extends StatefulWidget {
  const _RecommendedReplyCard({
    required this.envelope,
    required this.replyFuture,
    required this.card,
  });

  final MessageEnvelope envelope;
  final Future<GatewayActionPlan?>? replyFuture;
  final BriefingCard? card;

  @override
  State<_RecommendedReplyCard> createState() => _RecommendedReplyCardState();
}

class _RecommendedReplyCardState extends State<_RecommendedReplyCard> {
  bool _skipped = false;

  @override
  Widget build(BuildContext context) {
    if (_skipped) {
      return Text(
        'Reply suggestion skipped.',
        style: MezaTypography.bodyLarge.copyWith(
          color: MezaColors.inkMuted,
          fontStyle: FontStyle.italic,
        ),
      );
    }

    if (widget.replyFuture == null) {
      return Text(
        'No planner draft available yet.',
        style: MezaTypography.bodyLarge.copyWith(
          color: MezaColors.inkMuted,
          fontStyle: FontStyle.italic,
        ),
      );
    }

    return FutureBuilder<GatewayActionPlan?>(
      future: widget.replyFuture,
      builder: (context, snap) {
        if (snap.connectionState == ConnectionState.waiting) {
          return Row(
            children: [
              const SizedBox(
                width: 14,
                height: 14,
                child: CircularProgressIndicator(strokeWidth: 1.5),
              ),
              const SizedBox(width: 8),
              Text(
                'Meza is drafting a reply…',
                style: MezaTypography.bodyLarge.copyWith(
                  color: MezaColors.inkMuted,
                  fontStyle: FontStyle.italic,
                ),
              ),
            ],
          );
        }

        final record = snap.data;
        final text = (record?.plan.draft ?? '').trim();
        if (text.isEmpty) {
          return Text(
            'No reply draft available. Ask Meza to try again from the briefing card.',
            style: MezaTypography.bodyLarge.copyWith(
              color: MezaColors.inkMuted,
              fontStyle: FontStyle.italic,
            ),
          );
        }

        return RecommendedActionCard(
          action: RecommendedAction(
            kind: _replyActionKind(record?.plan),
            verbLabel: _replyVerbLabel(record?.plan),
            bodyDraft: text,
            rationale: record?.plan.reasoningSummary ??
                'Drafted from cited thread context.',
            confidence: _cardConfidence(record?.plan.confidence),
          ),
          onSend: (body) async {
            final messenger = ScaffoldMessenger.of(context);
            try {
              await _queuePlan(record, body);
              await _ackActed();
              if (mounted) {
                messenger.showSnackBar(
                  const SnackBar(content: Text('Reply queued for sending')),
                );
              }
            } catch (e) {
              if (mounted) {
                messenger.showSnackBar(
                  SnackBar(content: Text('Failed to queue reply: $e')),
                );
              }
            }
          },
          onEdit: () {
            // Open conversation view with pre-filled reply
            Navigator.of(context).push(
              MaterialPageRoute<void>(
                builder: (_) => ConversationView(
                  subject: widget.envelope.subject,
                  initialDraft: text,
                  participants: [
                    ConversationParticipant(
                      address: widget.envelope.fromAddress,
                      displayName: widget.envelope.fromAddress,
                    ),
                  ],
                  messages: [
                    ConversationMessage(
                      id: widget.envelope.id,
                      fromAddress: widget.envelope.fromAddress,
                      fromDisplay: widget.envelope.fromAddress,
                      sentAt: DateTime.fromMillisecondsSinceEpoch(
                          widget.envelope.sentAtMs),
                      body: widget.envelope.bodyPreview,
                      isOutbound: false,
                    ),
                  ],
                  onSendReply: (
                      {required String body,
                      required List<String> recipients}) async {
                    await _queuePlan(record, body, recipients: recipients);
                    await _ackActed();
                  },
                ),
              ),
            );
          },
          onSkip: () {
            setState(() => _skipped = true);
            // Signal to recommendation engine for learning
            final container = ProviderScope.containerOf(context);
            final client = container.read(gatewayClientProvider);
            final userId = container.read(currentUserIdProvider);
            if (userId.isNotEmpty) {
              client.analyticsFeedback(
                userId: userId,
                action: 'skip_reply_recommendation',
                contextJson:
                    '{"message_id": "${widget.envelope.id}", "from": "${widget.envelope.fromAddress}"}',
              );
            }
          },
        );
      },
    );
  }

  Future<void> _queuePlan(
    GatewayActionPlan? record,
    String body, {
    List<String>? recipients,
  }) async {
    final container = ProviderScope.containerOf(context);
    final store = await container.read(mailStoreProvider.future);
    final client = container.read(gatewayClientProvider);
    final userId = container.read(currentUserIdProvider);
    final now = DateTime.now().millisecondsSinceEpoch;
    final plan = record?.plan;
    final ops = plan?.providerOps ?? const <ProviderOpPlan>[];
    final requestedRecipients = _cleanRecipients(recipients);
    final requestedOp =
        requestedRecipients.length > 1 ? 'send_reply_all' : 'send_reply';
    final op = ops.firstWhere(
      (op) =>
          op.provider == 'mail' &&
          (op.op == requestedOp ||
              (requestedRecipients.isEmpty && _isReplyOp(op.op))),
      orElse: () => ProviderOpPlan(
        provider: 'mail',
        op: requestedOp,
        payload: <String, dynamic>{
          'message_id': widget.envelope.id,
          'thread_id': widget.envelope.threadId,
          'subject': widget.envelope.subject,
          'to': widget.envelope.fromAddress,
        },
      ),
    );
    final payload = Map<String, dynamic>.from(op.payload);
    payload['body'] = body;
    payload['message_id'] = payload['message_id'] ?? widget.envelope.id;
    payload['thread_id'] = payload['thread_id'] ?? widget.envelope.threadId;
    payload['subject'] = payload['subject'] ?? widget.envelope.subject;
    if (requestedRecipients.isNotEmpty) {
      payload['recipients'] = requestedRecipients;
      payload['to'] = requestedRecipients.length == 1
          ? requestedRecipients.single
          : requestedRecipients;
    }
    if (record != null) {
      payload['action_plan_id'] = record.plan.id;
      if (record.plannerRunId != null) {
        payload['planner_run_id'] = record.plannerRunId;
      }
      payload['risk'] = record.plan.risk;
      payload['confidence'] = _confidenceScore(record.plan.confidence);
      payload['citations'] = record.plan.citations;
    }
    await store.enqueueOutbound(
      accountId: record?.accountId ?? widget.envelope.accountId,
      op: op.op,
      payloadJson: jsonEncode(payload),
      idempotencyKey:
          '${record?.plan.id ?? 'reply_${widget.envelope.id}'}_${op.op}_$now',
      nowMs: now,
    );
    if (record != null && userId.isNotEmpty) {
      await client.actionPlanFeedback(
        userId: userId,
        actionPlanId: record.plan.id,
        feedbackState: 'approved',
      );
    }
  }

  RecommendedActionKind _replyActionKind(ActionPlan? plan) {
    return _plannedReplyOp(plan) == 'send_reply_all'
        ? RecommendedActionKind.replyAll
        : RecommendedActionKind.reply;
  }

  String _replyVerbLabel(ActionPlan? plan) {
    return _plannedReplyOp(plan) == 'send_reply_all'
        ? 'Reply all'
        : 'Reply to ${widget.envelope.fromAddress}';
  }

  String _plannedReplyOp(ActionPlan? plan) {
    final ops = plan?.providerOps ?? const <ProviderOpPlan>[];
    for (final op in ops) {
      if (op.provider == 'mail' && _isReplyOp(op.op)) return op.op;
    }
    return 'send_reply';
  }

  bool _isReplyOp(String op) => op == 'send_reply' || op == 'send_reply_all';

  List<String> _cleanRecipients(List<String>? recipients) {
    if (recipients == null) return const [];
    final seen = <String>{};
    final out = <String>[];
    for (final recipient in recipients) {
      final clean = recipient.trim();
      if (clean.isEmpty) continue;
      if (seen.add(clean.toLowerCase())) out.add(clean);
    }
    return out;
  }

  RecommendationConfidence _cardConfidence(RecommendedConfidence? confidence) =>
      switch (confidence) {
        RecommendedConfidence.high => RecommendationConfidence.high,
        RecommendedConfidence.medium => RecommendationConfidence.medium,
        RecommendedConfidence.low => RecommendationConfidence.low,
        null => RecommendationConfidence.medium,
      };

  double _confidenceScore(RecommendedConfidence confidence) =>
      switch (confidence) {
        RecommendedConfidence.high => 0.9,
        RecommendedConfidence.medium => 0.65,
        RecommendedConfidence.low => 0.35,
      };

  Future<void> _ackActed() async {
    try {
      final container = ProviderScope.containerOf(context);
      final client = container.read(gatewayClientProvider);
      final userId = container.read(currentUserIdProvider);
      await client.ackBriefedItems(
        userId: userId,
        emailIds: [widget.envelope.id],
      );
    } catch (_) {}
  }
}

class _FullEmailButton extends ConsumerWidget {
  const _FullEmailButton({required this.envelope});
  final MessageEnvelope envelope;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    return InkWell(
      borderRadius: BorderRadius.circular(14),
      onTap: () => Navigator.of(context).push(
        MaterialPageRoute<void>(
          builder: (_) => EmailFullView(envelope: envelope),
        ),
      ),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 14),
        decoration: BoxDecoration(
          color: MezaColors.accentEmber.withValues(alpha: 0.14),
          borderRadius: BorderRadius.circular(14),
          border: Border.all(
            color: MezaColors.accentEmber.withValues(alpha: 0.35),
            width: 0.5,
          ),
        ),
        child: Row(
          children: [
            const Icon(Icons.mail_outline,
                size: 16, color: MezaColors.accentEmber),
            const SizedBox(width: 8),
            Expanded(
              child: Text(
                'Read the full email',
                style: MezaTypography.labelLarge.copyWith(
                  color: MezaColors.accentEmber,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ),
            const Icon(Icons.arrow_forward,
                size: 16, color: MezaColors.accentEmber),
          ],
        ),
      ),
    );
  }
}

// ── Tier 3 ────────────────────────────────────────────────────────────

class EmailFullView extends ConsumerStatefulWidget {
  const EmailFullView({super.key, required this.envelope});

  final MessageEnvelope envelope;

  @override
  ConsumerState<EmailFullView> createState() => _EmailFullViewState();
}

class _EmailFullViewState extends ConsumerState<EmailFullView> {
  Future<Map<String, dynamic>?>? _fetchFuture;

  @override
  void initState() {
    super.initState();
    _fetchFuture = _fetchFullMessage();
  }

  Future<Map<String, dynamic>?> _fetchFullMessage() async {
    final client = ref.read(gatewayClientProvider);
    final userId = ref.read(currentUserIdProvider);
    final primary = await client.mailMessage(
      userId: userId,
      messageId: widget.envelope.id,
    );
    if (_hasFetchedBody(primary)) return primary;

    // Older local caches can hold a synthetic local id while the provider
    // body endpoint expects the Gmail/IMAP uid. Try that before giving up so
    // "Read full email" remains useful across cache migrations.
    final uid = widget.envelope.messageUid.trim();
    if (uid.isNotEmpty && uid != widget.envelope.id) {
      final byUid = await client.mailMessage(userId: userId, messageId: uid);
      if (_hasFetchedBody(byUid)) return byUid;
    }
    return primary;
  }

  bool _hasFetchedBody(Map<String, dynamic>? data) {
    final text = ((data?['body_text'] as String?) ?? '').trim();
    final html = ((data?['body_html'] as String?) ?? '').trim();
    return text.isNotEmpty || html.isNotEmpty;
  }

  void _retry() {
    setState(() => _fetchFuture = _fetchFullMessage());
  }

  @override
  Widget build(BuildContext context) {
    final env = widget.envelope;
    return Scaffold(
      backgroundColor: MezaColors.surfaceVoid,
      appBar: AppBar(
        backgroundColor: MezaColors.surfaceVoid,
        elevation: 0,
        iconTheme: const IconThemeData(color: MezaColors.inkPrimary),
        title: Text(
          env.subject.isEmpty ? '(no subject)' : env.subject,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: MezaTypography.labelLarge.copyWith(
            color: MezaColors.inkPrimary,
            fontWeight: FontWeight.w600,
          ),
        ),
      ),
      body: FutureBuilder<Map<String, dynamic>?>(
        future: _fetchFuture,
        builder: (context, snap) {
          if (snap.connectionState == ConnectionState.waiting) {
            return const Center(
                child: CircularProgressIndicator(strokeWidth: 2));
          }
          final data = snap.data;
          final bodyText = ((data?['body_text'] as String?) ?? '').trim();
          final bodyHtml = ((data?['body_html'] as String?) ?? '').trim();
          final attachments = ((data?['attachments'] as List?) ?? const [])
              .whereType<Map<dynamic, dynamic>>()
              .map((m) => m.cast<String, dynamic>())
              .toList();
          final headers = ((data?['headers'] as Map?) ?? const {})
              .map((key, value) => MapEntry('$key', value));
          final body = bodyText.isNotEmpty
              ? bodyText
              : (bodyHtml.isNotEmpty
                  ? _htmlToPlain(bodyHtml)
                  : env.bodyPreview);
          final fullBodyUnavailable = bodyText.isEmpty && bodyHtml.isEmpty;
          return ListView(
            padding: const EdgeInsets.fromLTRB(20, 12, 20, 24),
            children: [
              Text(
                '${env.fromAddress}  ·  ${_formatDate(env.sentAtMs)}',
                style: MezaTypography.labelSmall.copyWith(
                  color: MezaColors.inkMuted,
                ),
              ),
              const SizedBox(height: 16),
              _ExpandedActionGrid(envelope: env),
              if (fullBodyUnavailable) ...[
                const SizedBox(height: 12),
                _PreviewOnlyNotice(onRetry: _retry),
              ],
              const SizedBox(height: 12),
              SelectableText(
                body.isEmpty ? '(no body)' : body,
                style: MezaTypography.bodyLarge.copyWith(
                  color: MezaColors.inkPrimary,
                  height: 1.55,
                ),
              ),
              const SizedBox(height: 24),
              const _SectionLabel(label: 'Mail headers'),
              const SizedBox(height: 8),
              _HeaderTable(headers: headers),
              if (attachments.isNotEmpty) ...[
                const SizedBox(height: 24),
                const _SectionLabel(label: 'Attachments'),
                const SizedBox(height: 8),
                ...attachments.map((a) => _AttachmentRow(att: a)),
              ],
            ],
          );
        },
      ),
    );
  }

  static String _htmlToPlain(String input) {
    // Reader-view sanitiser. We never render the source HTML — this
    // path produces plain text only. Steps in order so a malicious
    // sender can't smuggle markup past us:
    //
    //   1. Drop entire `<script>` and `<style>` blocks (regex won't
    //      catch their content via the per-tag strip alone — content
    //      inside these tags is text, not tags).
    //   2. Drop HTML comments and CDATA so embedded `<![CDATA[<…>]]>`
    //      can't slip through.
    //   3. Replace block-level tags with a newline before stripping
    //      so paragraph breaks survive into the reader view.
    //   4. Strip every remaining tag.
    //   5. Decode the most common named + numeric entities.
    //   6. Collapse runs of whitespace.
    var s = input;
    s = s.replaceAll(
      RegExp(r'<(script|style)\b[^>]*>[\s\S]*?</\1>',
          caseSensitive: false, multiLine: true),
      ' ',
    );
    s = s.replaceAll(RegExp(r'<!--[\s\S]*?-->', multiLine: true), ' ');
    s = s.replaceAll(RegExp(r'<!\[CDATA\[[\s\S]*?\]\]>', multiLine: true), ' ');
    s = s.replaceAll(
      RegExp(
        r'</(p|div|li|tr|h[1-6]|br|blockquote|article|section|header|footer|table|ul|ol)\s*>',
        caseSensitive: false,
      ),
      '\n',
    );
    s = s.replaceAll(RegExp(r'<br\s*/?>', caseSensitive: false), '\n');
    s = s.replaceAll(RegExp(r'<[^>]+>'), ' ');
    s = _decodeEntities(s);
    s = s.replaceAll(RegExp(r'[ \t]+'), ' ');
    s = s.replaceAll(RegExp(r'\n{3,}'), '\n\n');
    return s.trim();
  }

  static String _decodeEntities(String s) {
    const named = <String, String>{
      'amp': '&',
      'lt': '<',
      'gt': '>',
      'quot': '"',
      'apos': "'",
      'nbsp': ' ',
      'mdash': '—',
      'ndash': '–',
      'hellip': '…',
      'lsquo': '‘',
      'rsquo': '’',
      'ldquo': '“',
      'rdquo': '”',
      'bull': '•',
      'copy': '©',
      'reg': '®',
      'trade': '™',
    };
    return s.replaceAllMapped(RegExp(r'&(#x?[0-9a-fA-F]+|[a-zA-Z]+);'), (m) {
      final body = m.group(1)!;
      if (body.startsWith('#x') || body.startsWith('#X')) {
        final n = int.tryParse(body.substring(2), radix: 16);
        if (n != null && n >= 0x20 && n <= 0x10FFFF) {
          return String.fromCharCode(n);
        }
      } else if (body.startsWith('#')) {
        final n = int.tryParse(body.substring(1));
        if (n != null && n >= 0x20 && n <= 0x10FFFF) {
          return String.fromCharCode(n);
        }
      }
      return named[body.toLowerCase()] ?? m.group(0)!;
    });
  }

  static String _formatDate(int ms) {
    final dt = DateTime.fromMillisecondsSinceEpoch(ms).toLocal();
    final mm = dt.month.toString().padLeft(2, '0');
    final dd = dt.day.toString().padLeft(2, '0');
    return '${dt.year}-$mm-$dd';
  }
}

class _PreviewOnlyNotice extends StatelessWidget {
  const _PreviewOnlyNotice({required this.onRetry});

  final VoidCallback onRetry;

  @override
  Widget build(BuildContext context) {
    return Container(
      decoration: BoxDecoration(
        color: MezaColors.surfaceOverlay,
        borderRadius: BorderRadius.circular(12),
        border: Border.all(
          color: MezaColors.accentEmber.withValues(alpha: 0.24),
        ),
      ),
      padding: const EdgeInsets.all(12),
      child: Row(
        children: [
          const Icon(
            Icons.info_outline_rounded,
            size: 18,
            color: MezaColors.accentEmber,
          ),
          const SizedBox(width: 10),
          Expanded(
            child: Text(
              'Showing cached preview. Meza could not fetch the provider body yet.',
              style: MezaTypography.bodySmall.copyWith(
                color: MezaColors.inkMuted,
                height: 1.3,
              ),
            ),
          ),
          TextButton(
            onPressed: onRetry,
            child: const Text('Retry'),
          ),
        ],
      ),
    );
  }
}

class _ExpandedActionGrid extends ConsumerWidget {
  const _ExpandedActionGrid({required this.envelope});
  final MessageEnvelope envelope;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    return Wrap(
      spacing: 10,
      runSpacing: 10,
      children: [
        _ActionButton(
          icon: Icons.forward_outlined,
          label: 'Forward',
          onTap: () => _forward(context, ref),
        ),
        _ActionButton(
          icon: Icons.notifications_active_outlined,
          label: 'Remind',
          onTap: () => _createTask(context, ref, 'reminder'),
        ),
        _ActionButton(
          icon: Icons.low_priority_outlined,
          label: 'Follow up',
          onTap: () => _createTask(context, ref, 'follow_up'),
        ),
        _ActionButton(
          icon: Icons.event_available_outlined,
          label: 'Propose time',
          onTap: () => _proposeTime(context, ref),
        ),
        _ActionButton(
          icon: Icons.snooze_outlined,
          label: 'Snooze',
          onTap: () => _snooze(context, ref),
        ),
        if (envelope.unread)
          _ActionButton(
            icon: Icons.mark_email_read_outlined,
            label: 'Mark read',
            onTap: () => _markRead(context, ref),
          ),
        if ((envelope.unsubscribeUrl ?? '').isNotEmpty)
          _ActionButton(
            icon: Icons.unsubscribe_outlined,
            label: 'Unsubscribe',
            onTap: () => _queue(context, ref, 'unsubscribe'),
          ),
        _ActionButton(
          icon: Icons.archive_outlined,
          label: 'Archive',
          onTap: () => _archive(context, ref),
        ),
      ],
    );
  }

  Future<void> _proposeTime(BuildContext context, WidgetRef ref) async {
    HapticFeedback.mediumImpact();
    final body = await _showProposeTimeDialog(context, envelope);
    if (body == null) return;
    final store = ref.read(mailStoreProvider).asData?.value;
    if (store == null) return;
    final now = DateTime.now().millisecondsSinceEpoch;
    await store.enqueueOutbound(
      accountId: envelope.accountId,
      op: 'propose_time',
      payloadJson: jsonEncode({
        'message_id': envelope.id,
        'thread_id': envelope.threadId,
        'subject': envelope.subject,
        'to': envelope.fromAddress,
        'body': body,
      }),
      idempotencyKey: 'propose_time_${envelope.id}_$now',
      nowMs: now,
    );
    await _ackActed(ref);
    if (!context.mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(
        content: Text('Time proposal queued'),
        duration: Duration(seconds: 2),
      ),
    );
  }

  Future<void> _snooze(BuildContext context, WidgetRef ref) async {
    HapticFeedback.mediumImpact();
    final draft = await _showSnoozeDialog(context);
    if (draft == null) return;
    final store = ref.read(mailStoreProvider).asData?.value;
    if (store == null) return;
    final task = await store.snoozeMessage(
      messageId: envelope.id,
      dueAtMs: draft.dueAtMs,
      note: draft.note,
      nowMs: DateTime.now().millisecondsSinceEpoch,
    );
    if (task == null) return;
    await _ackActed(ref);
    if (!context.mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(
        content: Text('Snooze queued'),
        duration: Duration(seconds: 2),
      ),
    );
  }

  Future<void> _forward(BuildContext context, WidgetRef ref) async {
    HapticFeedback.mediumImpact();
    final draft = await _showForwardDialog(context);
    if (draft == null) return;
    final store = ref.read(mailStoreProvider).asData?.value;
    if (store == null) return;
    final now = DateTime.now().millisecondsSinceEpoch;
    await store.enqueueOutbound(
      accountId: envelope.accountId,
      op: 'forward_to_contact',
      payloadJson: jsonEncode({
        'message_id': envelope.id,
        'thread_id': envelope.threadId,
        'subject': envelope.subject,
        'to': draft.to,
        'body': draft.note,
      }),
      idempotencyKey: 'forward_${envelope.id}_$now',
      nowMs: now,
    );
    await _ackActed(ref);
    if (!context.mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(
        content: Text('Forward queued'),
        duration: Duration(seconds: 2),
      ),
    );
  }

  Future<void> _createTask(
    BuildContext context,
    WidgetRef ref,
    String initialType,
  ) async {
    HapticFeedback.mediumImpact();
    final draft = await _showTaskDialog(context, initialType);
    if (draft == null) return;
    final store = ref.read(mailStoreProvider).asData?.value;
    if (store == null) return;
    final now = DateTime.now().millisecondsSinceEpoch;
    final task = await store.createMailTask(
      messageId: envelope.id,
      taskType: draft.taskType,
      title: draft.title,
      note: draft.note,
      dueAtMs: draft.dueAtMs,
      nowMs: now,
    );
    if (task == null) return;
    await _ackActed(ref);
    if (!context.mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text(
          draft.taskType == 'follow_up'
              ? 'Follow-up reminder queued'
              : 'Reminder queued',
        ),
        duration: const Duration(seconds: 2),
      ),
    );
  }

  Future<void> _markRead(BuildContext context, WidgetRef ref) async {
    HapticFeedback.mediumImpact();
    final store = ref.read(mailStoreProvider).asData?.value;
    if (store == null) return;
    await store.markRead(
      messageId: envelope.id,
      read: true,
      nowMs: DateTime.now().millisecondsSinceEpoch,
    );
    await _ackActed(ref);
    if (!context.mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(
        content: Text('Mark read queued'),
        duration: Duration(seconds: 2),
      ),
    );
  }

  Future<void> _queue(BuildContext context, WidgetRef ref, String op) async {
    HapticFeedback.mediumImpact();
    final store = ref.read(mailStoreProvider).asData?.value;
    if (store == null) return;
    final now = DateTime.now().millisecondsSinceEpoch;
    await store.enqueueOutbound(
      accountId: envelope.accountId,
      op: op,
      payloadJson:
          '{"message_id":"${_escapeJson(envelope.id)}","thread_id":"${_escapeJson(envelope.threadId)}","subject":"${_escapeJson(envelope.subject)}"}',
      idempotencyKey: '${op}_${envelope.id}_$now',
      nowMs: now,
    );
    await _ackActed(ref);
    if (!context.mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text(_queuedLabel(op)),
        duration: const Duration(seconds: 2),
      ),
    );
  }

  Future<void> _archive(BuildContext context, WidgetRef ref) async {
    HapticFeedback.mediumImpact();
    final store = ref.read(mailStoreProvider).asData?.value;
    if (store == null) return;
    await store.archive(
      messageId: envelope.id,
      nowMs: DateTime.now().millisecondsSinceEpoch,
    );
    await _ackActed(ref);
    if (!context.mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(
        content: Text('Archive queued'),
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
    } catch (_) {}
  }

  String _queuedLabel(String op) {
    return switch (op) {
      'unsubscribe' => 'Unsubscribe queued',
      _ => 'Action queued',
    };
  }
}

class _ForwardDraft {
  const _ForwardDraft({required this.to, required this.note});
  final String to;
  final String note;
}

class _MailTaskDraft {
  const _MailTaskDraft({
    required this.taskType,
    required this.title,
    required this.note,
    required this.dueAtMs,
  });
  final String taskType;
  final String title;
  final String note;
  final int dueAtMs;
}

class _SnoozeDraft {
  const _SnoozeDraft({required this.dueAtMs, required this.note});
  final int dueAtMs;
  final String note;
}

class _DueOption {
  const _DueOption(this.label, this.duration);
  final String label;
  final Duration duration;
}

const _dueOptions = [
  _DueOption('Later today', Duration(hours: 4)),
  _DueOption('Tomorrow', Duration(days: 1)),
  _DueOption('Next week', Duration(days: 7)),
];

Future<String?> _showProposeTimeDialog(
  BuildContext context,
  MessageEnvelope envelope,
) async {
  final controller = TextEditingController(
    text:
        '${envelope.effectiveDisplayName}, happy to find time. Does tomorrow afternoon work?',
  );
  try {
    return await showDialog<String>(
      context: context,
      builder: (dialogContext) => AlertDialog(
        backgroundColor: MezaColors.surfaceRaised,
        title: Text(
          'Propose time',
          style: MezaTypography.titleMedium.copyWith(
            color: MezaColors.inkPrimary,
            fontWeight: FontWeight.w700,
          ),
        ),
        content: TextField(
          controller: controller,
          minLines: 4,
          maxLines: 7,
          decoration: const InputDecoration(labelText: 'Reply'),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(dialogContext).pop(),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () {
              final body = controller.text.trim();
              if (body.isEmpty) return;
              Navigator.of(dialogContext).pop(body);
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

Future<_ForwardDraft?> _showForwardDialog(BuildContext context) async {
  final toController = TextEditingController();
  final noteController = TextEditingController();
  String? error;
  try {
    return await showDialog<_ForwardDraft>(
      context: context,
      builder: (dialogContext) => StatefulBuilder(
        builder: (context, setState) {
          return AlertDialog(
            backgroundColor: MezaColors.surfaceRaised,
            title: Text(
              'Forward email',
              style: MezaTypography.titleMedium.copyWith(
                color: MezaColors.inkPrimary,
                fontWeight: FontWeight.w700,
              ),
            ),
            content: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                TextField(
                  controller: toController,
                  keyboardType: TextInputType.emailAddress,
                  decoration: InputDecoration(
                    labelText: 'Recipient',
                    errorText: error,
                  ),
                ),
                const SizedBox(height: 10),
                TextField(
                  controller: noteController,
                  minLines: 2,
                  maxLines: 4,
                  decoration: const InputDecoration(
                    labelText: 'Note',
                  ),
                ),
              ],
            ),
            actions: [
              TextButton(
                onPressed: () => Navigator.of(dialogContext).pop(),
                child: const Text('Cancel'),
              ),
              FilledButton(
                onPressed: () {
                  final to = toController.text.trim();
                  if (!to.contains('@')) {
                    setState(() => error = 'Enter a valid recipient');
                    return;
                  }
                  Navigator.of(dialogContext).pop(
                    _ForwardDraft(to: to, note: noteController.text.trim()),
                  );
                },
                child: const Text('Queue'),
              ),
            ],
          );
        },
      ),
    );
  } finally {
    toController.dispose();
    noteController.dispose();
  }
}

Future<_SnoozeDraft?> _showSnoozeDialog(BuildContext context) async {
  final noteController = TextEditingController();
  var due = _dueOptions[1];
  try {
    return await showDialog<_SnoozeDraft>(
      context: context,
      builder: (dialogContext) => StatefulBuilder(
        builder: (context, setState) {
          return AlertDialog(
            backgroundColor: MezaColors.surfaceRaised,
            title: Text(
              'Snooze',
              style: MezaTypography.titleMedium.copyWith(
                color: MezaColors.inkPrimary,
                fontWeight: FontWeight.w700,
              ),
            ),
            content: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                DropdownButtonFormField<_DueOption>(
                  initialValue: due,
                  decoration: const InputDecoration(labelText: 'Until'),
                  items: _dueOptions
                      .map(
                        (option) => DropdownMenuItem(
                          value: option,
                          child: Text(option.label),
                        ),
                      )
                      .toList(growable: false),
                  onChanged: (value) {
                    if (value != null) {
                      setState(() => due = value);
                    }
                  },
                ),
                const SizedBox(height: 10),
                TextField(
                  controller: noteController,
                  minLines: 2,
                  maxLines: 4,
                  decoration: const InputDecoration(labelText: 'Note'),
                ),
              ],
            ),
            actions: [
              TextButton(
                onPressed: () => Navigator.of(dialogContext).pop(),
                child: const Text('Cancel'),
              ),
              FilledButton(
                onPressed: () {
                  final dueAt = DateTime.now().add(due.duration);
                  Navigator.of(dialogContext).pop(
                    _SnoozeDraft(
                      dueAtMs: dueAt.millisecondsSinceEpoch,
                      note: noteController.text.trim(),
                    ),
                  );
                },
                child: const Text('Queue'),
              ),
            ],
          );
        },
      ),
    );
  } finally {
    noteController.dispose();
  }
}

Future<_MailTaskDraft?> _showTaskDialog(
  BuildContext context,
  String initialType,
) async {
  final titleController = TextEditingController();
  final noteController = TextEditingController();
  var taskType = initialType;
  var due = _dueOptions[1];
  try {
    return await showDialog<_MailTaskDraft>(
      context: context,
      builder: (dialogContext) => StatefulBuilder(
        builder: (context, setState) {
          return AlertDialog(
            backgroundColor: MezaColors.surfaceRaised,
            title: Text(
              taskType == 'follow_up' ? 'Follow up' : 'Reminder',
              style: MezaTypography.titleMedium.copyWith(
                color: MezaColors.inkPrimary,
                fontWeight: FontWeight.w700,
              ),
            ),
            content: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                DropdownButtonFormField<String>(
                  initialValue: taskType,
                  decoration: const InputDecoration(labelText: 'Type'),
                  items: const [
                    DropdownMenuItem(
                      value: 'reminder',
                      child: Text('Reminder'),
                    ),
                    DropdownMenuItem(
                      value: 'follow_up',
                      child: Text('Follow-up'),
                    ),
                  ],
                  onChanged: (value) {
                    if (value != null) {
                      setState(() => taskType = value);
                    }
                  },
                ),
                const SizedBox(height: 10),
                DropdownButtonFormField<_DueOption>(
                  initialValue: due,
                  decoration: const InputDecoration(labelText: 'When'),
                  items: _dueOptions
                      .map(
                        (option) => DropdownMenuItem(
                          value: option,
                          child: Text(option.label),
                        ),
                      )
                      .toList(growable: false),
                  onChanged: (value) {
                    if (value != null) {
                      setState(() => due = value);
                    }
                  },
                ),
                const SizedBox(height: 10),
                TextField(
                  controller: titleController,
                  decoration: const InputDecoration(labelText: 'Title'),
                ),
                const SizedBox(height: 10),
                TextField(
                  controller: noteController,
                  minLines: 2,
                  maxLines: 4,
                  decoration: const InputDecoration(labelText: 'Note'),
                ),
              ],
            ),
            actions: [
              TextButton(
                onPressed: () => Navigator.of(dialogContext).pop(),
                child: const Text('Cancel'),
              ),
              FilledButton(
                onPressed: () {
                  final dueAt = DateTime.now().add(due.duration);
                  Navigator.of(dialogContext).pop(
                    _MailTaskDraft(
                      taskType: taskType,
                      title: titleController.text.trim(),
                      note: noteController.text.trim(),
                      dueAtMs: dueAt.millisecondsSinceEpoch,
                    ),
                  );
                },
                child: const Text('Queue'),
              ),
            ],
          );
        },
      ),
    );
  } finally {
    titleController.dispose();
    noteController.dispose();
  }
}

class _HeaderTable extends StatelessWidget {
  const _HeaderTable({required this.headers});
  final Map<String, Object?> headers;

  @override
  Widget build(BuildContext context) {
    final entries = headers.entries
        .where((entry) => entry.value != null && '${entry.value}'.isNotEmpty)
        .toList();
    if (entries.isEmpty) {
      return Text(
        'No headers available.',
        style: MezaTypography.bodyMedium.copyWith(color: MezaColors.inkMuted),
      );
    }
    return Container(
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: MezaColors.surfaceRaised,
        borderRadius: BorderRadius.circular(12),
        border: Border.all(
          color: MezaColors.inkSubtle.withValues(alpha: 0.15),
          width: 0.5,
        ),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          for (final entry in entries.take(24)) ...[
            Text(
              entry.key,
              style: MezaTypography.labelSmall.copyWith(
                color: MezaColors.inkMuted,
                fontWeight: FontWeight.w600,
              ),
            ),
            const SizedBox(height: 3),
            SelectableText(
              '${entry.value}',
              style: MezaTypography.bodyMedium.copyWith(
                color: MezaColors.inkPrimary,
                height: 1.35,
              ),
            ),
            const SizedBox(height: 10),
          ],
        ],
      ),
    );
  }
}

String _escapeJson(String s) =>
    s.replaceAll(r'\', r'\\').replaceAll('"', r'\"').replaceAll('\n', r'\n');

class _AttachmentRow extends ConsumerStatefulWidget {
  const _AttachmentRow({required this.att});
  final Map<String, dynamic> att;

  @override
  ConsumerState<_AttachmentRow> createState() => _AttachmentRowState();
}

class _AttachmentRowState extends ConsumerState<_AttachmentRow> {
  bool _isDownloading = false;
  double _progress = 0.0;
  String? _error;

  @override
  Widget build(BuildContext context) {
    final filename = (widget.att['filename'] as String?) ?? '(file)';
    final contentType = (widget.att['content_type'] as String?) ?? '';
    final size = (widget.att['size_bytes'] as int?) ?? 0;
    final attachmentId = widget.att['id'] as String?;

    return Container(
      margin: const EdgeInsets.only(bottom: 8),
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
      decoration: BoxDecoration(
        color: MezaColors.surfaceOverlay,
        borderRadius: BorderRadius.circular(12),
        border: Border.all(
          color: MezaColors.inkSubtle.withValues(alpha: 0.15),
        ),
      ),
      child: Row(
        children: [
          _buildLeadingIcon(),
          const SizedBox(width: 10),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  filename,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: MezaTypography.bodyLarge.copyWith(
                    color: MezaColors.inkPrimary,
                  ),
                ),
                if (_error != null)
                  Text(
                    _error!,
                    style: MezaTypography.labelSmall.copyWith(
                      color: MezaColors.accentEmber,
                    ),
                  )
                else if (_isDownloading)
                  _buildProgressIndicator(size)
                else if (contentType.isNotEmpty || size > 0)
                  Text(
                    [contentType, _formatSize(size)]
                        .where((s) => s.isNotEmpty)
                        .join(' · '),
                    style: MezaTypography.labelSmall.copyWith(
                      color: MezaColors.inkMuted,
                    ),
                  ),
              ],
            ),
          ),
          if (attachmentId != null && !_isDownloading)
            IconButton(
              icon: const Icon(
                Icons.download_rounded,
                size: 18,
                color: MezaColors.accentEmber,
              ),
              onPressed: () => _startDownload(attachmentId),
              padding: EdgeInsets.zero,
              constraints: const BoxConstraints(minWidth: 32, minHeight: 32),
            ),
        ],
      ),
    );
  }

  Widget _buildLeadingIcon() {
    if (_isDownloading) {
      return SizedBox(
        width: 16,
        height: 16,
        child: CircularProgressIndicator(
          strokeWidth: 2,
          value: _progress > 0 ? _progress : null,
          color: MezaColors.accentEmber,
        ),
      );
    }
    return const Icon(Icons.attachment, size: 16, color: MezaColors.inkMuted);
  }

  Widget _buildProgressIndicator(int totalBytes) {
    final percent = (_progress * 100).toInt();
    final downloaded = (totalBytes * _progress).toInt();
    final progressText = totalBytes > 0
        ? '${_formatSize(downloaded)} / ${_formatSize(totalBytes)} ($percent%)'
        : 'Downloading...';

    return Row(
      children: [
        Expanded(
          child: ClipRRect(
            borderRadius: BorderRadius.circular(2),
            child: LinearProgressIndicator(
              value: _progress,
              backgroundColor: MezaColors.surfaceRaised,
              color: MezaColors.accentEmber,
              minHeight: 3,
            ),
          ),
        ),
        const SizedBox(width: 8),
        Text(
          progressText,
          style: MezaTypography.labelSmall.copyWith(
            color: MezaColors.inkMuted,
            fontFeatures: const [FontFeature.tabularFigures()],
          ),
        ),
      ],
    );
  }

  Future<void> _startDownload(String attachmentId) async {
    setState(() {
      _isDownloading = true;
      _progress = 0.0;
      _error = null;
    });

    final client = ref.read(gatewayClientProvider);
    final userId = ref.read(currentUserIdProvider);

    try {
      await for (final progress in client.downloadAttachment(
        userId: userId,
        attachmentId: attachmentId,
      )) {
        if (mounted) {
          setState(() => _progress = progress);
        }
      }
    } on GatewayException catch (e) {
      if (mounted) {
        setState(() => _error = 'Download failed: ${e.message}');
      }
    } catch (e) {
      if (mounted) {
        setState(() => _error = 'Download failed');
      }
    } finally {
      if (mounted) {
        setState(() => _isDownloading = false);
      }
    }
  }

  String _formatSize(int bytes) {
    if (bytes <= 0) return '';
    const units = ['B', 'KB', 'MB', 'GB'];
    double v = bytes.toDouble();
    int u = 0;
    while (v >= 1024 && u < units.length - 1) {
      v /= 1024;
      u++;
    }
    return '${v.toStringAsFixed(u == 0 ? 0 : 1)} ${units[u]}';
  }
}
