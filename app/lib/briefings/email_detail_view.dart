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
  Future<String?>? _replyFuture;
  bool?
      _unreadOverride; // Local state to reflect mark read/unread changes immediately

  @override
  void initState() {
    super.initState();
    final client = ref.read(gatewayClientProvider);
    _enrichFuture = client.tovEnrich(email: widget.envelope.fromAddress);

    final card = widget.card;
    if (card != null) {
      final userId = ref.read(currentUserIdProvider);
      _replyFuture = client.askAboutCard(
        userId: userId,
        card: card,
        question:
            'Draft a 2-3 sentence reply to the sender of ${widget.envelope.fromAddress}. '
            'Match the tone of their message.',
      );
    }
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
        iconTheme: IconThemeData(color: MezaColors.inkPrimary),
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
          _SectionLabel(label: 'Summary'),
          const SizedBox(height: 6),
          Text(
            summary,
            style: MezaTypography.bodyLarge.copyWith(
              color: MezaColors.inkPrimary,
              height: 1.45,
            ),
          ),
          const SizedBox(height: 20),
          _SectionLabel(label: 'Recommended reply'),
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
    return (lastSpace > 200 ? cut.substring(0, lastSpace) : cut) + '…';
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
                  Icon(Icons.schedule, size: 13, color: MezaColors.inkMuted),
                  const SizedBox(width: 5),
                  Text(
                    _formatDateTime(envelope.sentAtMs),
                    style: MezaTypography.labelSmall.copyWith(
                      color: MezaColors.inkMuted,
                    ),
                  ),
                  const SizedBox(width: 12),
                  Icon(Icons.public, size: 13, color: MezaColors.inkMuted),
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
                      Icon(Icons.link, size: 13, color: MezaColors.accentEmber),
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
            Icon(Icons.verified, size: 12, color: MezaColors.accentEmber),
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
      // Update local state to reflect the toggle
      onToggleRead(!isUnread);
      messenger.showSnackBar(
        SnackBar(
          content: Text(isUnread ? 'Marked as read' : 'Marked as unread'),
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
      messenger.showSnackBar(
        SnackBar(
          content: const Text('Archived'),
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
  final Future<String?>? replyFuture;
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
        'Dive in from a briefing card to get a drafted reply.',
        style: MezaTypography.bodyLarge.copyWith(
          color: MezaColors.inkMuted,
          fontStyle: FontStyle.italic,
        ),
      );
    }

    return FutureBuilder<String?>(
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

        final text = (snap.data ?? '').trim();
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
            kind: RecommendedActionKind.reply,
            verbLabel: 'Reply to ${widget.envelope.fromAddress}',
            bodyDraft: text,
            rationale:
                'Drafted based on the message context and your relationship history.',
            confidence: RecommendationConfidence.high,
          ),
          onSend: (body) async {
            // Navigate to conversation view with the drafted reply
            final messenger = ScaffoldMessenger.of(context);
            try {
              // Queue the reply via mail store
              final store = await MailStore.open();
              await store.enqueueOutbound(
                accountId: widget.envelope.accountId,
                op: 'send_reply',
                payloadJson:
                    '{"thread_id":"${widget.envelope.threadId}","body":"${_jsonEscape(body)}"}',
                idempotencyKey:
                    'reply_${widget.envelope.id}_${DateTime.now().millisecondsSinceEpoch}',
                nowMs: DateTime.now().millisecondsSinceEpoch,
              );
              await store.close();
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
                    final store = await MailStore.open();
                    await store.enqueueOutbound(
                      accountId: widget.envelope.accountId,
                      op: 'send_reply',
                      payloadJson:
                          '{"thread_id":"${widget.envelope.threadId}","body":"${_jsonEscape(body)}"}',
                      idempotencyKey:
                          'reply_${widget.envelope.id}_${DateTime.now().millisecondsSinceEpoch}',
                      nowMs: DateTime.now().millisecondsSinceEpoch,
                    );
                    await store.close();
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

  static String _jsonEscape(String s) =>
      s.replaceAll(r'\', r'\\').replaceAll('"', r'\"').replaceAll('\n', r'\n');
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
            Icon(Icons.mail_outline, size: 16, color: MezaColors.accentEmber),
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
            Icon(Icons.arrow_forward, size: 16, color: MezaColors.accentEmber),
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
    final client = ref.read(gatewayClientProvider);
    final userId = ref.read(currentUserIdProvider);
    _fetchFuture = client.mailMessage(
      userId: userId,
      messageId: widget.envelope.id,
    );
  }

  @override
  Widget build(BuildContext context) {
    final env = widget.envelope;
    return Scaffold(
      backgroundColor: MezaColors.surfaceVoid,
      appBar: AppBar(
        backgroundColor: MezaColors.surfaceVoid,
        elevation: 0,
        iconTheme: IconThemeData(color: MezaColors.inkPrimary),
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
              const SizedBox(height: 12),
              SelectableText(
                body.isEmpty ? '(no body)' : body,
                style: MezaTypography.bodyLarge.copyWith(
                  color: MezaColors.inkPrimary,
                  height: 1.55,
                ),
              ),
              const SizedBox(height: 24),
              _SectionLabel(label: 'Mail headers'),
              const SizedBox(height: 8),
              _HeaderTable(headers: headers),
              if (attachments.isNotEmpty) ...[
                const SizedBox(height: 24),
                _SectionLabel(label: 'Attachments'),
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
          icon: Icons.forward,
          label: 'Forward',
          onTap: () => _queue(context, ref, 'forward_to_contact'),
        ),
        _ActionButton(
          icon: Icons.event_available,
          label: 'Schedule',
          onTap: () => _queue(context, ref, 'schedule_meeting'),
        ),
        _ActionButton(
          icon: Icons.task_alt,
          label: 'Task',
          onTap: () => _queue(context, ref, 'convert_to_task'),
        ),
        _ActionButton(
          icon: Icons.archive_outlined,
          label: 'Archive',
          onTap: () => _archive(context, ref),
        ),
      ],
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
    if (!context.mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(
        content: Text('Archived'),
        duration: Duration(seconds: 2),
      ),
    );
  }

  String _queuedLabel(String op) {
    return switch (op) {
      'forward_to_contact' => 'Forward queued',
      'schedule_meeting' => 'Meeting action queued',
      'convert_to_task' => 'Task queued',
      _ => 'Action queued',
    };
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
              icon: Icon(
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
    return Icon(Icons.attachment, size: 16, color: MezaColors.inkMuted);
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
