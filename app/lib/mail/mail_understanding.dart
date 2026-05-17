import 'mail_store.dart';

enum MailInsightKind {
  ask,
  promise,
  deadline,
  decision,
  opportunity,
  friction,
}

class MailInsight {
  const MailInsight({
    required this.kind,
    required this.title,
    required this.detail,
    required this.why,
    required this.citation,
    required this.envelope,
    required this.matchedPhrase,
    required this.confidence,
  });

  final MailInsightKind kind;
  final String title;
  final String detail;
  final String why;
  final String citation;
  final MessageEnvelope envelope;
  final String matchedPhrase;
  final double confidence;

  bool get needsUserReview =>
      kind == MailInsightKind.ask || kind == MailInsightKind.deadline;
}

class RelationshipUnderstanding {
  const RelationshipUnderstanding({
    required this.openAsks,
    required this.promises,
    required this.deadlines,
    required this.decisions,
    required this.friction,
    required this.toneGuidance,
    required this.toneBasis,
    required this.toneConfidence,
  });

  final List<MailInsight> openAsks;
  final List<MailInsight> promises;
  final List<MailInsight> deadlines;
  final List<MailInsight> decisions;
  final List<MailInsight> friction;
  final String toneGuidance;
  final String toneBasis;
  final double toneConfidence;

  bool get hasActionableContext =>
      openAsks.isNotEmpty ||
      promises.isNotEmpty ||
      deadlines.isNotEmpty ||
      decisions.isNotEmpty ||
      friction.isNotEmpty;
}

List<MailInsight> inferMailInsights(
  Iterable<MessageEnvelope> source, {
  Set<MailInsightKind>? kinds,
  int limit = 12,
}) {
  final messages = source.toList(growable: false)
    ..sort((a, b) => b.sentAtMs.compareTo(a.sentAtMs));
  final results = <MailInsight>[];
  final seen = <String>{};
  for (final message in messages) {
    for (final insight in _classifyMessage(message)) {
      if (kinds != null && !kinds.contains(insight.kind)) continue;
      final key =
          '${insight.kind.name}:${message.threadId}:${insight.matchedPhrase}';
      if (!seen.add(key)) continue;
      results.add(insight);
    }
  }
  results.sort(_compareInsights);
  return results.take(limit).toList(growable: false);
}

RelationshipUnderstanding inferRelationshipUnderstanding(
  Iterable<MessageEnvelope> source, {
  int limit = 8,
}) {
  final messages = source.toList(growable: false)
    ..sort((a, b) => b.sentAtMs.compareTo(a.sentAtMs));
  final insights = inferMailInsights(messages, limit: limit * 3);
  return RelationshipUnderstanding(
    openAsks: _takeKind(insights, MailInsightKind.ask, limit),
    promises: _takeKind(insights, MailInsightKind.promise, limit),
    deadlines: _takeKind(insights, MailInsightKind.deadline, limit),
    decisions: _takeKind(insights, MailInsightKind.decision, limit),
    friction: _takeKind(insights, MailInsightKind.friction, limit),
    toneGuidance: _toneGuidance(messages),
    toneBasis: _toneBasis(messages),
    toneConfidence: _toneConfidence(messages),
  );
}

List<MailInsight> _takeKind(
  List<MailInsight> insights,
  MailInsightKind kind,
  int limit,
) {
  return insights.where((i) => i.kind == kind).take(limit).toList(
        growable: false,
      );
}

List<MailInsight> _classifyMessage(MessageEnvelope message) {
  final text = _mailText(message);
  if (text.isEmpty) return const [];
  if (_isAutomatedNotice(message, text)) return const [];
  final insights = <MailInsight>[];
  final ask = _firstMatch(text, _askPhrases);
  if (ask != null && !message.isOutbound && !message.isBulk) {
    insights.add(_insight(
      message,
      MailInsightKind.ask,
      'Possible ask from ${_senderLabel(message)}',
      'A recent message appears to ask for your input or action.',
      'The cached thread contains request language.',
      ask,
      0.72,
    ));
  }

  final deadline = _firstMatch(text, _deadlinePhrases);
  if (deadline != null && !message.isBulk) {
    insights.add(_insight(
      message,
      MailInsightKind.deadline,
      'Time-sensitive thread',
      'This thread mentions timing, a deadline, or a due date.',
      'The cached message contains deadline or urgency language.',
      deadline,
      0.76,
    ));
  }

  final promise = _firstMatch(text, _promisePhrases);
  if (promise != null && message.isOutbound) {
    insights.add(_insight(
      message,
      MailInsightKind.promise,
      'You may have promised a follow-up',
      'An outbound message sounds like a commitment you made.',
      'The cached sent message contains commitment language.',
      promise,
      0.68,
    ));
  }

  final decision = _firstMatch(text, _decisionPhrases);
  if (decision != null && !message.isBulk) {
    insights.add(_insight(
      message,
      MailInsightKind.decision,
      'Decision or approval mentioned',
      'This thread appears to record a decision, approval, or next direction.',
      'The cached message contains decision language.',
      decision,
      0.66,
    ));
  }

  final opportunity = _firstMatch(text, _opportunityPhrases);
  if (opportunity != null && !message.isBulk) {
    insights.add(_insight(
      message,
      MailInsightKind.opportunity,
      'Opportunity signal',
      'This message may relate to a deal, intro, hiring, funding, or press.',
      'The cached message contains opportunity language.',
      opportunity,
      0.7,
    ));
  }

  final friction = _firstMatch(text, _frictionPhrases);
  if (friction != null && !message.isBulk) {
    insights.add(_insight(
      message,
      MailInsightKind.friction,
      'Friction or risk signal',
      'This thread may need a careful tone or faster handling.',
      'The cached message contains urgency, delay, blocker, or concern language.',
      friction,
      0.64,
    ));
  }

  return insights;
}

MailInsight _insight(
  MessageEnvelope message,
  MailInsightKind kind,
  String title,
  String detail,
  String why,
  String matchedPhrase,
  double confidence,
) {
  return MailInsight(
    kind: kind,
    title: title,
    detail: detail,
    why: '$why Matched "$matchedPhrase".',
    citation: _citation(message),
    envelope: message,
    matchedPhrase: matchedPhrase,
    confidence: confidence,
  );
}

int _compareInsights(MailInsight a, MailInsight b) {
  final p = _kindPriority(a.kind).compareTo(_kindPriority(b.kind));
  if (p != 0) return p;
  final unread = (b.envelope.unread ? 1 : 0).compareTo(
    a.envelope.unread ? 1 : 0,
  );
  if (unread != 0) return unread;
  return b.envelope.sentAtMs.compareTo(a.envelope.sentAtMs);
}

int _kindPriority(MailInsightKind kind) {
  return switch (kind) {
    MailInsightKind.deadline => 0,
    MailInsightKind.ask => 1,
    MailInsightKind.promise => 2,
    MailInsightKind.friction => 3,
    MailInsightKind.decision => 4,
    MailInsightKind.opportunity => 5,
  };
}

String _toneGuidance(List<MessageEnvelope> messages) {
  if (messages.isEmpty) {
    return 'No tone guidance yet. Use a clear, neutral reply until more cited context exists.';
  }
  final counts = _toneCounts(messages);
  final direct = counts['direct'] ?? 0;
  final warm = counts['warm'] ?? 0;
  final formal = counts['formal'] ?? 0;
  final urgent = counts['urgent'] ?? 0;
  if (urgent > 0) {
    return 'Lead with the answer, acknowledge urgency, and avoid extra flourish.';
  }
  if (formal >= warm && formal >= direct && formal > 0) {
    return 'Use a polished, professional tone with explicit next steps.';
  }
  if (direct >= warm && direct > 0) {
    return 'Keep it concise, concrete, and action-oriented.';
  }
  if (warm > 0) {
    return 'Use a warm collaborative tone, but keep commitments explicit.';
  }
  return 'Use a neutral, concise tone and avoid assuming personal history.';
}

String _toneBasis(List<MessageEnvelope> messages) {
  if (messages.isEmpty) {
    return 'No cached messages for this relationship yet.';
  }
  final counts = _toneCounts(messages);
  final signals = counts.entries
      .where((e) => e.value > 0)
      .map((e) => '${e.key}: ${e.value}')
      .join(', ');
  final cited = messages.take(2).map(_citation).join(' | ');
  if (signals.isEmpty) {
    return 'Based only on recent cached messages: $cited';
  }
  return 'Heuristic signals from recent cached messages ($signals). Citations: $cited';
}

double _toneConfidence(List<MessageEnvelope> messages) {
  if (messages.isEmpty) return 0;
  final signalCount =
      _toneCounts(messages).values.fold<int>(0, (a, b) => a + b);
  return (0.35 + signalCount * 0.08).clamp(0.35, 0.78).toDouble();
}

Map<String, int> _toneCounts(List<MessageEnvelope> messages) {
  final counts = <String, int>{
    'direct': 0,
    'warm': 0,
    'formal': 0,
    'urgent': 0,
  };
  for (final m in messages.take(10)) {
    final text = _mailText(m);
    if (_firstMatch(text, _directTonePhrases) != null) {
      counts['direct'] = counts['direct']! + 1;
    }
    if (_firstMatch(text, _warmTonePhrases) != null) {
      counts['warm'] = counts['warm']! + 1;
    }
    if (_firstMatch(text, _formalTonePhrases) != null) {
      counts['formal'] = counts['formal']! + 1;
    }
    if (_firstMatch(text, _frictionPhrases) != null ||
        _firstMatch(text, _deadlinePhrases) != null) {
      counts['urgent'] = counts['urgent']! + 1;
    }
  }
  return counts;
}

String _mailText(MessageEnvelope message) {
  return [
    message.subject,
    message.bodyPreview,
  ].where((s) => s.trim().isNotEmpty).join(' ').toLowerCase();
}

bool _isAutomatedNotice(MessageEnvelope message, String text) {
  if (message.isBulk ||
      message.listId != null ||
      message.unsubscribeUrl != null) {
    return true;
  }
  final address = message.fromAddress.trim().toLowerCase();
  final local = address.contains('@') ? address.split('@').first : address;
  final domain = address.contains('@') ? address.split('@').last : '';

  // These notices often contain phrases like "confirm", "today", or "issue".
  // Treating them as relationship work is what made command-center cards noisy.
  const blockedLocalFragments = [
    'no-reply',
    'noreply',
    'donotreply',
    'do-not-reply',
    'notification',
    'alert',
    'security',
    'accounts',
    'account',
    'mailer-daemon',
    'postmaster',
  ];
  if (blockedLocalFragments.any(local.contains)) return true;

  const blockedDomainFragments = [
    'accounts.google.com',
    'google.com',
    'googlemail.com',
    'mail.instagram.com',
    'facebookmail.com',
    'twitter.com',
    'x.com',
    'linkedin.com',
  ];
  if (blockedDomainFragments
      .any((d) => domain == d || domain.endsWith('.$d'))) {
    return true;
  }

  const automatedTextSignals = [
    'new login',
    'sign-in',
    'signin',
    'signed in',
    'login alert',
    'security alert',
    'verification code',
    'verify your',
    'password reset',
    'two-factor',
    '2fa',
    'one-time code',
    'otp',
    'unusual activity',
    'suspicious activity',
    'was this you',
    "wasn't you",
    'if this was you',
    'if you did not',
  ];
  return automatedTextSignals.any(text.contains);
}

String? _firstMatch(String text, List<String> phrases) {
  for (final phrase in phrases) {
    if (text.contains(phrase)) return phrase;
  }
  return null;
}

String _senderLabel(MessageEnvelope m) {
  final display = m.resolvedDisplayName ?? m.fromDisplay;
  if (display != null && display.trim().isNotEmpty) return display.trim();
  if (m.fromAddress.contains('@')) return m.fromAddress.split('@').first;
  return m.fromAddress.isEmpty ? 'Unknown sender' : m.fromAddress;
}

String _subjectOrPreview(MessageEnvelope m) {
  final subject = m.subject.trim();
  if (subject.isNotEmpty) return subject;
  final preview = m.bodyPreview.trim();
  return preview.isEmpty ? '(no subject)' : preview;
}

String _citation(MessageEnvelope message) {
  return '${_senderLabel(message)}: ${_subjectOrPreview(message)}';
}

const _askPhrases = [
  'can you',
  'could you',
  'would you',
  'are you able',
  'please review',
  'please confirm',
  'please send',
  'need you to',
  'need your',
  'let me know',
  'share your',
  'send over',
  'take a look',
  'thoughts?',
  'your thoughts',
  'approval',
  'approve',
  'confirm',
];

const _promisePhrases = [
  'i will',
  "i'll",
  'i can send',
  'i can share',
  'i can get',
  'i will send',
  'i will follow',
  'i will review',
  'i will get',
  'i will circle back',
  'i will take care',
  'i owe you',
];

const _deadlinePhrases = [
  'deadline',
  'due ',
  'due:',
  'by eod',
  'eod',
  'by tomorrow',
  'tomorrow',
  'today',
  'this week',
  'next week',
  'before friday',
  'by friday',
  'urgent',
  'asap',
  'time-sensitive',
  'time sensitive',
];

const _decisionPhrases = [
  'approved',
  'approval',
  'confirmed',
  'decided',
  'decision',
  'we agreed',
  'we decided',
  "let's proceed",
  'proceed with',
  'go ahead',
  'green light',
  'signed off',
];

const _opportunityPhrases = [
  'opportunity',
  'proposal',
  'partnership',
  'funding',
  'grant',
  'interview',
  'offer',
  'invite',
  'intro',
  'application',
  'contract',
  'sponsor',
  'press',
];

const _frictionPhrases = [
  'blocked',
  'blocker',
  'delay',
  'delayed',
  'sorry for',
  'apologies',
  'issue',
  'problem',
  'concern',
  'escalate',
  'escalation',
  'missed',
  'not working',
  'unfortunately',
  'urgent',
  'asap',
];

const _directTonePhrases = [
  'quick',
  'brief',
  'tl;dr',
  'short version',
  'bottom line',
  'just need',
];

const _warmTonePhrases = [
  'thanks',
  'thank you',
  'appreciate',
  'happy to',
  'great to',
  'hope you',
];

const _formalTonePhrases = [
  'dear ',
  'regards',
  'sincerely',
  'following up',
  'per our',
  'attached',
];
