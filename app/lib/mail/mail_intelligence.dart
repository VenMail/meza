import 'dart:convert';

const String mailIntelClassifierVersion = 'deterministic-v2.0.0';

class MailIntelligenceInput {
  const MailIntelligenceInput({
    required this.id,
    required this.accountId,
    required this.threadId,
    required this.subject,
    required this.bodyPreview,
    required this.fromAddress,
    required this.fromDomain,
    required this.fromDisplay,
    required this.isOutbound,
    required this.unread,
    required this.folder,
    required this.sentAtMs,
    required this.serverSeq,
    required this.personId,
    required this.resolvedDisplayName,
    required this.authDkim,
    required this.authSpf,
    required this.authDmarc,
    required this.isBulk,
    required this.listId,
    required this.unsubscribeUrl,
  });

  final String id;
  final String accountId;
  final String threadId;
  final String subject;
  final String bodyPreview;
  final String fromAddress;
  final String fromDomain;
  final String? fromDisplay;
  final bool isOutbound;
  final bool unread;
  final String folder;
  final int sentAtMs;
  final int serverSeq;
  final String? personId;
  final String? resolvedDisplayName;
  final int authDkim;
  final int authSpf;
  final int authDmarc;
  final bool isBulk;
  final String? listId;
  final String? unsubscribeUrl;
}

class MailClassification {
  const MailClassification({
    required this.messageId,
    required this.threadId,
    required this.accountId,
    required this.sourceHash,
    required this.classifierVersion,
    required this.category,
    required this.actionState,
    required this.urgency,
    required this.importanceScore,
    required this.confidence,
    required this.reasonCodes,
    required this.evidence,
    required this.citations,
    required this.updatedAtMs,
  });

  final String messageId;
  final String threadId;
  final String accountId;
  final String sourceHash;
  final String classifierVersion;
  final String category;
  final String actionState;
  final String urgency;
  final int importanceScore;
  final double confidence;
  final List<String> reasonCodes;
  final List<String> evidence;
  final List<Map<String, Object?>> citations;
  final int updatedAtMs;
}

class SenderIdentity {
  const SenderIdentity({
    required this.senderKey,
    required this.email,
    required this.displayName,
    required this.domain,
    required this.identityKind,
    required this.canonicalEntityId,
    required this.roleType,
    required this.confidence,
    required this.reasonCodes,
    required this.updatedAtMs,
  });

  final String senderKey;
  final String email;
  final String displayName;
  final String domain;
  final String identityKind;
  final String? canonicalEntityId;
  final String roleType;
  final double confidence;
  final List<String> reasonCodes;
  final int updatedAtMs;
}

class ThreadState {
  const ThreadState({
    required this.threadId,
    required this.accountId,
    required this.sourceHash,
    required this.classifierVersion,
    required this.openLoopOwner,
    required this.requestType,
    required this.resolvedState,
    required this.dueAtMs,
    required this.latestMessageAtMs,
    required this.latestEvidenceMessageId,
    required this.evidence,
    required this.confidence,
    required this.updatedAtMs,
  });

  final String threadId;
  final String accountId;
  final String sourceHash;
  final String classifierVersion;
  final String openLoopOwner;
  final String requestType;
  final String resolvedState;
  final int? dueAtMs;
  final int latestMessageAtMs;
  final String? latestEvidenceMessageId;
  final List<String> evidence;
  final double confidence;
  final int updatedAtMs;
}

class MailRelationshipProfile {
  const MailRelationshipProfile({
    required this.entityId,
    required this.entityKind,
    required this.label,
    required this.email,
    required this.domain,
    required this.closeness,
    required this.reciprocity,
    required this.tone,
    required this.messageCount,
    required this.openCount,
    required this.lastSeenMs,
    required this.citations,
    required this.updatedAtMs,
  });

  final String entityId;
  final String entityKind;
  final String label;
  final String email;
  final String domain;
  final double closeness;
  final double reciprocity;
  final String tone;
  final int messageCount;
  final int openCount;
  final int lastSeenMs;
  final List<Map<String, Object?>> citations;
  final int updatedAtMs;
}

class ProjectCluster {
  const ProjectCluster({
    required this.projectId,
    required this.label,
    required this.status,
    required this.confidence,
    required this.messageCount,
    required this.lastSeenMs,
    required this.participants,
    required this.citations,
    required this.updatedAtMs,
  });

  final String projectId;
  final String label;
  final String status;
  final double confidence;
  final int messageCount;
  final int lastSeenMs;
  final List<String> participants;
  final List<Map<String, Object?>> citations;
  final int updatedAtMs;
}

class MailIntelligenceResult {
  const MailIntelligenceResult({
    required this.classification,
    required this.senderIdentity,
    required this.threadState,
    required this.relationshipProfile,
    required this.projectCluster,
  });

  final MailClassification classification;
  final SenderIdentity senderIdentity;
  final ThreadState threadState;
  final MailRelationshipProfile? relationshipProfile;
  final ProjectCluster? projectCluster;
}

class ClassifiedMessage<T> {
  const ClassifiedMessage({
    required this.envelope,
    required this.classification,
    required this.senderIdentity,
    required this.threadState,
  });

  final T envelope;
  final MailClassification classification;
  final SenderIdentity? senderIdentity;
  final ThreadState? threadState;
}

MailIntelligenceResult classifyMailIntelligence(
  MailIntelligenceInput input, {
  required String senderKey,
  required int nowMs,
}) {
  final local = _localPart(input.fromAddress);
  final domain = _domain(input);
  final text = '${input.subject} ${input.bodyPreview}'.toLowerCase();
  final reasons = <String>[];

  final hasListSignal = input.isBulk ||
      _present(input.listId) ||
      _present(input.unsubscribeUrl) ||
      domain.contains('mailchimp') ||
      domain.contains('beehiiv') ||
      domain.contains('substack') ||
      local.contains('newsletter') ||
      local.contains('digest');
  final isGoogleAlert =
      domain.endsWith('google.com') && local.contains('googlealerts');
  final roleType = _roleType(local, domain, text);
  final isRole = roleType != 'none';
  final isAuthFailed =
      input.authDkim < 0 || input.authSpf < 0 || input.authDmarc < 0;
  final automation = hasListSignal ||
      isGoogleAlert ||
      isRole ||
      _automatedText(text) ||
      domain.endsWith('google.com') ||
      domain.endsWith('googlemail.com');

  if (hasListSignal) reasons.add('list_or_bulk_header');
  if (isGoogleAlert) reasons.add('google_alert_service');
  if (isRole) reasons.add('role_account_$roleType');
  if (isAuthFailed) reasons.add('auth_failed_suppress_relationship');
  if (_automatedText(text)) reasons.add('automated_text_signal');

  final identityKind = _identityKind(
    isGoogleAlert: isGoogleAlert,
    hasListSignal: hasListSignal,
    isRole: isRole,
    roleType: roleType,
    hasPersonId: _present(input.personId),
    fromDisplay: input.resolvedDisplayName ?? input.fromDisplay,
    local: local,
  );

  final category = _categoryFor(
    identityKind: identityKind,
    roleType: roleType,
    hasListSignal: hasListSignal,
    text: text,
    domain: domain,
    personId: input.personId,
    isOutbound: input.isOutbound,
  );

  final ask = _requestType(text);
  final actionableHumanAsk = !input.isOutbound &&
      input.unread &&
      input.folder == 'inbox' &&
      !automation &&
      !isAuthFailed &&
      ask != 'none';
  final actionState = actionableHumanAsk
      ? 'needs_user'
      : _canClear(category, identityKind, roleType, input, text)
          ? 'can_clear'
          : _waitingOnOtherParty(input, text)
              ? 'waiting_on_them'
              : 'FYI';
  final openLoopOwner = actionableHumanAsk
      ? 'user'
      : actionState == 'waiting_on_them'
          ? 'other_party'
          : 'none';
  final confidence = _confidence(
    automation: automation,
    actionableHumanAsk: actionableHumanAsk,
    hasListSignal: hasListSignal,
    isRole: isRole,
    hasPersonId: _present(input.personId),
  );
  if (actionableHumanAsk) reasons.add('cited_human_request');
  if (actionState == 'can_clear') reasons.add('safe_to_clear_candidate');

  final sourceHash = stableMailIntelHash([
    input.id,
    input.threadId,
    input.subject,
    input.bodyPreview,
    input.fromAddress,
    input.fromDomain,
    input.folder,
    input.unread.toString(),
    input.isBulk.toString(),
    input.listId ?? '',
    input.unsubscribeUrl ?? '',
    input.authDkim.toString(),
    input.authSpf.toString(),
    input.authDmarc.toString(),
  ]);
  final evidence = _evidence(input, ask, hasListSignal, isRole, roleType);
  final citations = [
    <String, Object?>{
      'message_id': input.id,
      'thread_id': input.threadId,
      'sent_at': input.sentAtMs,
      'unread': input.unread,
      'reason_codes': reasons,
    },
  ];
  final senderLabel = _senderLabel(input);
  final classification = MailClassification(
    messageId: input.id,
    threadId: input.threadId,
    accountId: input.accountId,
    sourceHash: sourceHash,
    classifierVersion: mailIntelClassifierVersion,
    category: category,
    actionState: actionState,
    urgency: _urgency(text),
    importanceScore: _importance(actionState, category, input, text),
    confidence: confidence,
    reasonCodes: reasons.isEmpty ? const ['default_direct_mail'] : reasons,
    evidence: evidence,
    citations: citations,
    updatedAtMs: nowMs,
  );
  final identity = SenderIdentity(
    senderKey: senderKey,
    email: input.fromAddress,
    displayName: senderLabel,
    domain: domain,
    identityKind: identityKind,
    canonicalEntityId: identityKind == 'person'
        ? (input.personId ?? 'person:$senderKey')
        : 'org:$domain',
    roleType: roleType,
    confidence: confidence,
    reasonCodes: reasons.isEmpty ? const ['sender_observed'] : reasons,
    updatedAtMs: nowMs,
  );
  final thread = ThreadState(
    threadId: input.threadId,
    accountId: input.accountId,
    sourceHash: sourceHash,
    classifierVersion: mailIntelClassifierVersion,
    openLoopOwner: openLoopOwner,
    requestType: actionableHumanAsk ? ask : 'none',
    resolvedState: actionState == 'needs_user' ? 'open' : 'none',
    dueAtMs: null,
    latestMessageAtMs: input.sentAtMs,
    latestEvidenceMessageId: actionableHumanAsk ? input.id : null,
    evidence: evidence,
    confidence: actionableHumanAsk ? confidence : 0.9,
    updatedAtMs: nowMs,
  );

  final relationship = identityKind == 'person' && !input.isOutbound
      ? MailRelationshipProfile(
          entityId: identity.canonicalEntityId ?? 'person:$senderKey',
          entityKind: 'person',
          label: senderLabel,
          email: input.fromAddress,
          domain: domain,
          closeness: input.personId == null ? 0.45 : 0.75,
          reciprocity: 0.5,
          tone: 'unknown',
          messageCount: 1,
          openCount: input.unread ? 1 : 0,
          lastSeenMs: input.sentAtMs,
          citations: citations,
          updatedAtMs: nowMs,
        )
      : null;
  final project = _projectCandidate(input, identity, classification, nowMs);
  return MailIntelligenceResult(
    classification: classification,
    senderIdentity: identity,
    threadState: thread,
    relationshipProfile: relationship,
    projectCluster: project,
  );
}

String stableMailIntelHash(Iterable<String> parts) {
  // Keep this intentionally inside JavaScript's exact integer range. This
  // source hash is a dirty-check key, not a cryptographic digest, and web
  // release builds must be able to recompute it deterministically.
  var hash = 0x1fffffff;
  for (final codeUnit in parts.join('\u001f').codeUnits) {
    hash = ((hash * 31) + codeUnit) & 0x1fffffff;
  }
  return hash.toRadixString(16).padLeft(8, '0');
}

String protectedJson(Object? value) => jsonEncode(value);

bool _present(String? value) => value != null && value.trim().isNotEmpty;

String _localPart(String email) {
  final lower = email.trim().toLowerCase();
  final at = lower.indexOf('@');
  return at <= 0 ? lower : lower.substring(0, at);
}

String _domain(MailIntelligenceInput input) {
  if (input.fromDomain.trim().isNotEmpty) {
    return input.fromDomain.trim().toLowerCase();
  }
  final lower = input.fromAddress.trim().toLowerCase();
  final at = lower.lastIndexOf('@');
  return at < 0 ? '' : lower.substring(at + 1);
}

String _senderLabel(MailIntelligenceInput input) {
  final display = input.resolvedDisplayName ?? input.fromDisplay;
  if (_present(display)) return display!.trim();
  final local = _localPart(input.fromAddress);
  if (local.isEmpty) return 'Unknown sender';
  return local
      .split(RegExp(r'[._+\-]+'))
      .where((p) => p.isNotEmpty)
      .map((p) => p[0].toUpperCase() + p.substring(1))
      .join(' ');
}

String _roleType(String local, String domain, String text) {
  if (_containsAny(local, const ['noreply', 'no-reply', 'donotreply'])) {
    return 'postmaster';
  }
  if (_containsAny(local, const ['support', 'help', 'care', 'service'])) {
    return 'support';
  }
  if (_containsAny(local, const ['marketing', 'newsletter', 'updates'])) {
    return 'marketing';
  }
  if (_promotionalText(text)) return 'marketing';
  if (_containsAny(local, const ['security', 'abuse'])) return 'security';
  if (_containsAny(local, const ['billing', 'accounts', 'invoice'])) {
    return 'billing';
  }
  if (_containsAny(local, const ['sales', 'partnerships'])) return 'sales';
  if (_containsAny(local, const ['info', 'contact', 'hello', 'team'])) {
    return 'info';
  }
  if (_containsAny(local, const ['postmaster', 'mailer-daemon'])) {
    return 'postmaster';
  }
  if (text.contains('unsubscribe')) return 'marketing';
  return 'none';
}

bool _containsAny(String haystack, Iterable<String> needles) =>
    needles.any(haystack.contains);

bool _automatedText(String text) =>
    _containsAny(text, const [
      'verification code',
      'verify your',
      'password reset',
      'security alert',
      'login alert',
      'new login',
      'sign-in',
      'signed in',
      'one-time code',
      'otp',
      'receipt',
      'withdrawal successful',
      'transaction',
      'monitor issue',
      'head request failed',
      'delivery status notification',
    ]) ||
    _promotionalText(text);

bool _promotionalText(String text) => _containsAny(text, const [
      'limited time',
      'claim your',
      'promo code',
      'discount',
      'unsubscribe',
      'reserve your seat',
      'free webinar',
      'learn more',
    ]);

String _identityKind({
  required bool isGoogleAlert,
  required bool hasListSignal,
  required bool isRole,
  required String roleType,
  required bool hasPersonId,
  required String? fromDisplay,
  required String local,
}) {
  if (isGoogleAlert) return 'service';
  if (hasListSignal) return 'newsletter';
  if (roleType == 'postmaster') return 'bot';
  if (isRole) return 'role_account';
  if (hasPersonId) return 'person';
  if (_present(fromDisplay) && !_containsAny(local, const ['team', 'hello'])) {
    return 'person';
  }
  return 'organization';
}

String _categoryFor({
  required String identityKind,
  required String roleType,
  required bool hasListSignal,
  required String text,
  required String domain,
  required String? personId,
  required bool isOutbound,
}) {
  if (hasListSignal || identityKind == 'newsletter') return 'news_interests';
  if (roleType == 'security' ||
      _containsAny(text, const ['password', 'login'])) {
    return 'security';
  }
  if (roleType == 'billing' ||
      _containsAny(text, const ['receipt', 'invoice', 'payment'])) {
    return 'commerce';
  }
  if (roleType == 'support') return 'support';
  if (roleType == 'marketing') return 'news_interests';
  if (identityKind == 'bot' || roleType == 'postmaster') return 'automated';
  if (personId != null &&
      _containsAny(
          domain, const ['gmail.', 'yahoo.', 'outlook.', 'hotmail.'])) {
    return 'personal';
  }
  return 'career';
}

String _requestType(String text) {
  if (_containsAny(
      text, const ['can you review', 'could you review', 'please review'])) {
    return 'review';
  }
  if (_containsAny(text, const ['approve', 'approval', 'sign off'])) {
    return 'approve';
  }
  if (_containsAny(text, const ['schedule', 'meet', 'calendar', 'call'])) {
    return 'schedule';
  }
  if (_containsAny(text, const ['pay ', 'payment due', 'settle'])) {
    return 'pay';
  }
  if (_containsAny(text, const ['decide', 'decision', 'choose'])) {
    return 'decide';
  }
  if (_containsAny(text, const ['blocked', 'unblock', 'waiting on you'])) {
    return 'unblock';
  }
  if (_containsAny(text, const [
    'can you',
    'could you',
    'please send',
    'please confirm',
    'need your',
    'your thoughts',
    'thoughts?',
    'let me know',
    'reply',
  ])) {
    return 'reply';
  }
  return 'none';
}

bool _canClear(
  String category,
  String identityKind,
  String roleType,
  MailIntelligenceInput input,
  String text,
) {
  if (input.isOutbound || input.folder != 'inbox') return false;
  if (identityKind == 'newsletter' || identityKind == 'service') return true;
  if (category == 'automated' || category == 'security') return true;
  if (roleType == 'marketing' || roleType == 'postmaster') return true;
  if (_containsAny(text, const ['receipt', 'withdrawal successful'])) {
    return true;
  }
  return false;
}

bool _waitingOnOtherParty(MailIntelligenceInput input, String text) {
  return input.isOutbound && _requestType(text) != 'none';
}

double _confidence({
  required bool automation,
  required bool actionableHumanAsk,
  required bool hasListSignal,
  required bool isRole,
  required bool hasPersonId,
}) {
  if (hasListSignal || isRole || automation) return 0.94;
  if (actionableHumanAsk) return 0.82;
  if (hasPersonId) return 0.78;
  return 0.62;
}

String _urgency(String text) {
  if (_containsAny(text, const ['today', 'urgent', 'asap', 'by eod'])) {
    return 'high';
  }
  if (_containsAny(text, const ['tomorrow', 'this week', 'deadline'])) {
    return 'medium';
  }
  return 'normal';
}

int _importance(
  String actionState,
  String category,
  MailIntelligenceInput input,
  String text,
) {
  var score = 30;
  if (actionState == 'needs_user') score += 45;
  if (actionState == 'waiting_on_them') score += 25;
  if (category == 'career') score += 10;
  if (input.unread) score += 8;
  if (_urgency(text) == 'high') score += 15;
  if (actionState == 'can_clear') score -= 20;
  return score.clamp(0, 100).toInt();
}

List<String> _evidence(
  MailIntelligenceInput input,
  String requestType,
  bool hasListSignal,
  bool isRole,
  String roleType,
) {
  final out = <String>[];
  if (hasListSignal) out.add('list, bulk, or unsubscribe metadata present');
  if (isRole) out.add('sender local-part matches role account: $roleType');
  if (requestType != 'none') out.add('request phrase detected: $requestType');
  if (input.authDkim < 0 || input.authSpf < 0 || input.authDmarc < 0) {
    out.add('authentication failure suppresses trusted relationship routing');
  }
  return out.isEmpty ? const ['deterministic direct-mail fallback'] : out;
}

ProjectCluster? _projectCandidate(
  MailIntelligenceInput input,
  SenderIdentity identity,
  MailClassification classification,
  int nowMs,
) {
  if (input.isOutbound) return null;
  if (classification.category != 'career') return null;
  if (identity.identityKind == 'newsletter' ||
      identity.identityKind == 'service' ||
      identity.identityKind == 'bot' ||
      identity.identityKind == 'role_account') {
    return null;
  }
  final text = '${input.subject} ${input.bodyPreview}'.toLowerCase();
  if (!_containsAny(text, const [
    'proposal',
    'contract',
    'partnership',
    'client',
    'deal',
    'project',
    'statement of work',
    'sow',
  ])) {
    return null;
  }
  final label = _projectLabel(input.subject, identity.displayName);
  if (_genericProjectLabels.contains(label.toLowerCase())) return null;
  final id = stableMailIntelHash([identity.domain, label.toLowerCase()]);
  return ProjectCluster(
    projectId: id,
    label: label,
    status: 'candidate',
    confidence: 0.66,
    messageCount: 1,
    lastSeenMs: input.sentAtMs,
    participants: [identity.displayName],
    citations: classification.citations,
    updatedAtMs: nowMs,
  );
}

String _projectLabel(String subject, String fallback) {
  final cleaned = subject
      .replaceFirst(RegExp(r'^\s*(re|fwd?):\s*', caseSensitive: false), '')
      .trim();
  final words = cleaned
      .split(RegExp(r'[^A-Za-z0-9]+'))
      .where((w) => w.length > 2)
      .where((w) => !_genericProjectLabels.contains(w.toLowerCase()))
      .take(4)
      .toList(growable: false);
  if (words.isEmpty) return fallback;
  return words
      .map((w) => w[0].toUpperCase() + w.substring(1).toLowerCase())
      .join(' ');
}

const Set<String> _genericProjectLabels = {
  'payment',
  'launch',
  'google',
  'alert',
  'support',
  'receipt',
  'invoice',
  'update',
  'hello',
  'meeting',
  'project',
  'contract',
  'proposal',
  'partnership',
};
