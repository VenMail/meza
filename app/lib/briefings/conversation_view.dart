// ConversationView — Level 3 surface for threads with ≥3 distinct
// responders. Single-responder threads keep the simpler EmailDetailView.
//
// Layout (Apple Mail discipline):
//   * Header strip lists every participant — avatar, name, "last spoke
//     2 h ago", subtle tier dot. Tap a participant to filter the thread
//     to only their replies; tap again to clear.
//   * Body is a chronological list of messages (oldest at top), each
//     rendered with sender label, timestamp, and the inbound text. Quoted
//     reply chains collapse to "Show 3 quoted lines" with a tap to
//     expand.
//   * Composer pinned to the bottom. Reply-to-all is the default;
//     long-press the send button to switch to reply-to-one.
//   * Hairline 1pt rules between sections. No drop shadows.
//
// This widget is purely presentation. Loading the thread, paginating,
// and posting replies are caller responsibilities.

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../design/palette.dart';
import '../design/typography.dart';

@immutable
class ConversationParticipant {
  final String address;
  final String displayName;
  final DateTime? lastSpokeAt;
  final ParticipantTier tier;

  const ConversationParticipant({
    required this.address,
    required this.displayName,
    this.lastSpokeAt,
    this.tier = ParticipantTier.unknown,
  });
}

enum ParticipantTier { close, peer, tracked, unknown }

@immutable
class ConversationMessage {
  final String id;
  final String fromAddress;
  final String fromDisplay;
  final DateTime sentAt;
  final String body;
  final String? quotedTail; // collapsed reply chain text
  final bool isOutbound;

  const ConversationMessage({
    required this.id,
    required this.fromAddress,
    required this.fromDisplay,
    required this.sentAt,
    required this.body,
    this.quotedTail,
    this.isOutbound = false,
  });
}

class ConversationView extends StatefulWidget {
  const ConversationView({
    super.key,
    required this.subject,
    required this.participants,
    required this.messages,
    required this.onSendReply,
    this.replyAllByDefault = true,
    this.initialDraft,
  });

  final String subject;
  final List<ConversationParticipant> participants;
  final List<ConversationMessage> messages;

  /// `recipients` reflects whether the user chose reply-to-all
  /// (everyone in [participants]) or reply-to-one (just the most recent
  /// inbound sender). The host wires this to the outbound queue.
  final Future<void> Function({
    required String body,
    required List<String> recipients,
  }) onSendReply;

  final bool replyAllByDefault;
  final String? initialDraft;

  @override
  State<ConversationView> createState() => _ConversationViewState();
}

class _ConversationViewState extends State<ConversationView> {
  String? _filterAddress;
  bool _replyAll = true;
  late final TextEditingController _composer = TextEditingController();
  bool _sending = false;

  @override
  void initState() {
    super.initState();
    _replyAll = widget.replyAllByDefault;
    final draft = widget.initialDraft?.trim();
    if (draft != null && draft.isNotEmpty) {
      _composer.text = draft;
      _composer.selection = TextSelection.collapsed(offset: draft.length);
    }
  }

  @override
  void dispose() {
    _composer.dispose();
    super.dispose();
  }

  List<ConversationMessage> get _visibleMessages {
    if (_filterAddress == null) return widget.messages;
    return widget.messages
        .where((m) => m.fromAddress == _filterAddress)
        .toList(growable: false);
  }

  String? get _mostRecentInboundAddress {
    for (final m in widget.messages.reversed) {
      if (!m.isOutbound) return m.fromAddress;
    }
    return null;
  }

  Future<void> _send() async {
    final text = _composer.text.trim();
    if (text.isEmpty || _sending) return;
    HapticFeedback.mediumImpact();
    setState(() => _sending = true);
    final recipients = _replyAll
        ? widget.participants
            .map((p) => p.address)
            .toSet()
            .toList(growable: false)
        : [if (_mostRecentInboundAddress != null) _mostRecentInboundAddress!];
    try {
      await widget.onSendReply(body: text, recipients: recipients);
      if (!mounted) return;
      _composer.clear();
    } finally {
      if (mounted) setState(() => _sending = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: MezaColors.surfaceVoid,
      appBar: AppBar(
        backgroundColor: MezaColors.surfaceVoid,
        elevation: 0,
        iconTheme: const IconThemeData(color: MezaColors.inkPrimary),
        title: Text(
          widget.subject.isEmpty ? '(no subject)' : widget.subject,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: MezaTypography.labelLarge.copyWith(
            color: MezaColors.inkPrimary,
            fontWeight: FontWeight.w600,
          ),
        ),
      ),
      body: Column(
        children: [
          _ParticipantStrip(
            participants: widget.participants,
            filterAddress: _filterAddress,
            onTapParticipant: (addr) => setState(() {
              _filterAddress = _filterAddress == addr ? null : addr;
            }),
          ),
          Container(
            height: 0.5,
            color: MezaColors.inkSubtle.withValues(alpha: 0.18),
          ),
          Expanded(
            child: ListView.builder(
              padding: const EdgeInsets.fromLTRB(20, 16, 20, 16),
              itemCount: _visibleMessages.length,
              itemBuilder: (context, i) =>
                  _MessageRow(message: _visibleMessages[i]),
            ),
          ),
          Container(
            height: 0.5,
            color: MezaColors.inkSubtle.withValues(alpha: 0.18),
          ),
          _Composer(
            controller: _composer,
            replyAll: _replyAll,
            recipientCount: widget.participants.length,
            sending: _sending,
            onToggleScope: () {
              HapticFeedback.selectionClick();
              setState(() => _replyAll = !_replyAll);
            },
            onSend: _send,
          ),
        ],
      ),
    );
  }
}

// ── Participant strip ────────────────────────────────────────────────────────

class _ParticipantStrip extends StatelessWidget {
  const _ParticipantStrip({
    required this.participants,
    required this.filterAddress,
    required this.onTapParticipant,
  });

  final List<ConversationParticipant> participants;
  final String? filterAddress;
  final ValueChanged<String> onTapParticipant;

  @override
  Widget build(BuildContext context) {
    return Container(
      height: 80,
      padding: const EdgeInsets.symmetric(vertical: 12),
      child: ListView.separated(
        scrollDirection: Axis.horizontal,
        padding: const EdgeInsets.symmetric(horizontal: 16),
        itemCount: participants.length,
        separatorBuilder: (_, __) => const SizedBox(width: 12),
        itemBuilder: (context, i) {
          final p = participants[i];
          final selected = p.address == filterAddress;
          return _ParticipantChip(
            participant: p,
            selected: selected,
            onTap: () => onTapParticipant(p.address),
          );
        },
      ),
    );
  }
}

class _ParticipantChip extends StatelessWidget {
  const _ParticipantChip({
    required this.participant,
    required this.selected,
    required this.onTap,
  });

  final ConversationParticipant participant;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      onTap: () {
        HapticFeedback.selectionClick();
        onTap();
      },
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
        decoration: BoxDecoration(
          color: selected
              ? MezaColors.accentEmber.withValues(alpha: 0.14)
              : MezaColors.surfaceRaised,
          borderRadius: BorderRadius.circular(999),
          border: Border.all(
            color: selected
                ? MezaColors.accentEmber.withValues(alpha: 0.55)
                : MezaColors.inkSubtle.withValues(alpha: 0.18),
            width: 0.5,
          ),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            _TierDot(tier: participant.tier),
            const SizedBox(width: 8),
            Text(
              participant.displayName.isEmpty
                  ? participant.address
                  : participant.displayName,
              style: MezaTypography.labelMedium.copyWith(
                color: MezaColors.inkPrimary,
                fontWeight: FontWeight.w600,
              ),
            ),
            if (participant.lastSpokeAt != null) ...[
              const SizedBox(width: 8),
              Text(
                _relativeShort(participant.lastSpokeAt!),
                style: MezaTypography.labelSmall.copyWith(
                  color: MezaColors.inkSubtle,
                  letterSpacing: 0.3,
                ),
              ),
            ],
          ],
        ),
      ),
    );
  }

  String _relativeShort(DateTime dt) {
    final diff = DateTime.now().difference(dt);
    if (diff.inMinutes < 60) return '${diff.inMinutes}m';
    if (diff.inHours < 24) return '${diff.inHours}h';
    if (diff.inDays < 7) return '${diff.inDays}d';
    return '${(diff.inDays / 7).floor()}w';
  }
}

class _TierDot extends StatelessWidget {
  const _TierDot({required this.tier});
  final ParticipantTier tier;

  @override
  Widget build(BuildContext context) {
    final color = switch (tier) {
      ParticipantTier.close => MezaColors.accentEmerald,
      ParticipantTier.peer => MezaColors.accentEmber,
      ParticipantTier.tracked => MezaColors.accentStone,
      ParticipantTier.unknown => MezaColors.inkSubtle.withValues(alpha: 0.55),
    };
    return Container(
      width: 6,
      height: 6,
      decoration: BoxDecoration(
        shape: BoxShape.circle,
        color: color,
      ),
    );
  }
}

// ── Message row ──────────────────────────────────────────────────────────────

class _MessageRow extends StatefulWidget {
  const _MessageRow({required this.message});
  final ConversationMessage message;

  @override
  State<_MessageRow> createState() => _MessageRowState();
}

class _MessageRowState extends State<_MessageRow> {
  bool _quotedExpanded = false;

  @override
  Widget build(BuildContext context) {
    final m = widget.message;
    final accent = m.isOutbound
        ? MezaColors.accentEmber.withValues(alpha: 0.18)
        : MezaColors.surfaceRaised;
    final align =
        m.isOutbound ? CrossAxisAlignment.end : CrossAxisAlignment.start;
    return Padding(
      padding: const EdgeInsets.only(bottom: 16),
      child: Column(
        crossAxisAlignment: align,
        children: [
          Row(
            mainAxisAlignment:
                m.isOutbound ? MainAxisAlignment.end : MainAxisAlignment.start,
            children: [
              Text(
                m.fromDisplay.isEmpty ? m.fromAddress : m.fromDisplay,
                style: MezaTypography.labelSmall.copyWith(
                  color: MezaColors.inkMuted,
                  fontWeight: FontWeight.w600,
                  letterSpacing: 0.3,
                ),
              ),
              const SizedBox(width: 8),
              Text(
                _absoluteTime(m.sentAt),
                style: MezaTypography.labelSmall.copyWith(
                  color: MezaColors.inkSubtle,
                ),
              ),
            ],
          ),
          const SizedBox(height: 6),
          Container(
            constraints: const BoxConstraints(maxWidth: 600),
            padding: const EdgeInsets.fromLTRB(14, 10, 14, 10),
            decoration: BoxDecoration(
              color: accent,
              borderRadius: BorderRadius.circular(12),
              border: Border.all(
                color: MezaColors.inkSubtle.withValues(alpha: 0.14),
                width: 0.5,
              ),
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  m.body,
                  style: MezaTypography.bodyMedium.copyWith(
                    color: MezaColors.inkPrimary,
                    height: 1.5,
                  ),
                ),
                if (m.quotedTail != null && m.quotedTail!.isNotEmpty)
                  _quotedSection(m.quotedTail!),
              ],
            ),
          ),
        ],
      ),
    );
  }

  Widget _quotedSection(String tail) {
    return Padding(
      padding: const EdgeInsets.only(top: 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          GestureDetector(
            onTap: () => setState(() => _quotedExpanded = !_quotedExpanded),
            child: Text(
              _quotedExpanded ? 'Hide quoted text ↑' : 'Show quoted text ↓',
              style: MezaTypography.labelSmall.copyWith(
                color: MezaColors.inkMuted,
                fontWeight: FontWeight.w500,
                letterSpacing: 0.4,
              ),
            ),
          ),
          if (_quotedExpanded)
            Padding(
              padding: const EdgeInsets.only(top: 6),
              child: Container(
                padding:
                    const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
                decoration: BoxDecoration(
                  color: MezaColors.surfaceVoid.withValues(alpha: 0.5),
                  borderRadius: BorderRadius.circular(8),
                ),
                child: Text(
                  tail,
                  style: MezaTypography.bodySmall.copyWith(
                    color: MezaColors.inkSubtle,
                    height: 1.45,
                  ),
                ),
              ),
            ),
        ],
      ),
    );
  }

  String _absoluteTime(DateTime dt) {
    final h = dt.hour.toString().padLeft(2, '0');
    final m = dt.minute.toString().padLeft(2, '0');
    return '${dt.year}-${_p(dt.month)}-${_p(dt.day)} · $h:$m';
  }

  String _p(int n) => n.toString().padLeft(2, '0');
}

// ── Composer ─────────────────────────────────────────────────────────────────

class _Composer extends StatelessWidget {
  const _Composer({
    required this.controller,
    required this.replyAll,
    required this.recipientCount,
    required this.sending,
    required this.onToggleScope,
    required this.onSend,
  });

  final TextEditingController controller;
  final bool replyAll;
  final int recipientCount;
  final bool sending;
  final VoidCallback onToggleScope;
  final VoidCallback onSend;

  @override
  Widget build(BuildContext context) {
    return SafeArea(
      top: false,
      child: Container(
        padding: const EdgeInsets.fromLTRB(20, 12, 20, 12),
        color: MezaColors.surfaceVoid,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            GestureDetector(
              onTap: onToggleScope,
              child: Text(
                replyAll
                    ? 'Replying to all $recipientCount participants — tap to reply privately'
                    : 'Replying privately — tap to switch to reply-all',
                style: MezaTypography.labelSmall.copyWith(
                  color: MezaColors.inkMuted,
                  fontWeight: FontWeight.w500,
                  letterSpacing: 0.3,
                ),
              ),
            ),
            const SizedBox(height: 8),
            Row(
              crossAxisAlignment: CrossAxisAlignment.end,
              children: [
                Expanded(
                  child: TextField(
                    controller: controller,
                    maxLines: 5,
                    minLines: 1,
                    enabled: !sending,
                    style: MezaTypography.bodyMedium.copyWith(
                      color: MezaColors.inkPrimary,
                    ),
                    cursorColor: MezaColors.accentEmber,
                    decoration: InputDecoration(
                      hintText: 'Reply…',
                      hintStyle: MezaTypography.bodyMedium.copyWith(
                        color: MezaColors.inkSubtle,
                      ),
                      filled: true,
                      fillColor: MezaColors.surfaceRaised,
                      contentPadding: const EdgeInsets.symmetric(
                        horizontal: 14,
                        vertical: 10,
                      ),
                      border: OutlineInputBorder(
                        borderRadius: BorderRadius.circular(12),
                        borderSide: BorderSide(
                          color: MezaColors.inkSubtle.withValues(alpha: 0.18),
                          width: 0.5,
                        ),
                      ),
                      enabledBorder: OutlineInputBorder(
                        borderRadius: BorderRadius.circular(12),
                        borderSide: BorderSide(
                          color: MezaColors.inkSubtle.withValues(alpha: 0.18),
                          width: 0.5,
                        ),
                      ),
                      focusedBorder: OutlineInputBorder(
                        borderRadius: BorderRadius.circular(12),
                        borderSide: BorderSide(
                          color: MezaColors.accentEmber.withValues(alpha: 0.55),
                          width: 0.8,
                        ),
                      ),
                    ),
                  ),
                ),
                const SizedBox(width: 10),
                _SendButton(loading: sending, onPressed: onSend),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _SendButton extends StatelessWidget {
  const _SendButton({required this.loading, required this.onPressed});
  final bool loading;
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) {
    return SizedBox(
      width: 44,
      height: 44,
      child: ElevatedButton(
        onPressed: loading ? null : onPressed,
        style: ElevatedButton.styleFrom(
          backgroundColor: MezaColors.accentEmber,
          foregroundColor: MezaColors.surfaceVoid,
          padding: EdgeInsets.zero,
          elevation: 0,
          shape:
              RoundedRectangleBorder(borderRadius: BorderRadius.circular(12)),
        ),
        child: loading
            ? const SizedBox(
                width: 16,
                height: 16,
                child: CircularProgressIndicator(strokeWidth: 1.6),
              )
            : const Icon(Icons.arrow_upward,
                size: 20, color: MezaColors.surfaceVoid),
      ),
    );
  }
}
