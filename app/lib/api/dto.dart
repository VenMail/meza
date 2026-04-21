/// Dart DTOs mirroring the Rust gateway's wire shapes.
///
/// Keep these in lockstep with `core/proto/src/` and the gateway
/// handlers. A mismatch here shows up as an HTTP 400 or a silent field
/// drop at runtime — both painful. When a Rust type changes, the test
/// in `test/api/dto_test.dart` that round-trips sample JSON should be
/// updated to match.
library;

/// Envelope returned by the nudge scheduler. Server sends `null` on no-nudge.
class NudgeCandidate {
  NudgeCandidate({
    required this.personId,
    required this.closeness,
    required this.cadence,
    required this.gapClass,
    required this.copy,
  });

  final String personId;
  final ClosenessScore closeness;
  final Cadence cadence;
  final String gapClass;
  final String copy;

  factory NudgeCandidate.fromJson(Map<String, dynamic> j) {
    return NudgeCandidate(
      personId: _unwrapId(j['person']),
      closeness: ClosenessScore.fromJson(
        (j['closeness'] as Map).cast<String, dynamic>(),
      ),
      cadence: Cadence.fromJson((j['cadence'] as Map).cast<String, dynamic>()),
      gapClass: j['gap_class'] as String,
      copy: j['copy'] as String,
    );
  }
}

/// Closeness breakdown from the relationships engine.
class ClosenessScore {
  const ClosenessScore({
    required this.value,
    required this.recency,
    required this.depth,
    required this.reciprocity,
    required this.consistency,
  });

  final double value;
  final double recency;
  final double depth;
  final double reciprocity;
  final double consistency;

  factory ClosenessScore.fromJson(Map<String, dynamic> j) {
    return ClosenessScore(
      value: _asDouble(j['value']),
      recency: _asDouble(j['recency']),
      depth: _asDouble(j['depth']),
      reciprocity: _asDouble(j['reciprocity']),
      consistency: _asDouble(j['consistency']),
    );
  }

  Map<String, dynamic> toJson() => <String, dynamic>{
        'value': value,
        'recency': recency,
        'depth': depth,
        'reciprocity': reciprocity,
        'consistency': consistency,
      };
}

/// Learned cadence + current gap.
class Cadence {
  const Cadence({
    required this.medianGapDays,
    required this.lastGapDays,
    required this.samples,
  });

  final double medianGapDays;
  final double lastGapDays;
  final int samples;

  factory Cadence.fromJson(Map<String, dynamic> j) {
    return Cadence(
      medianGapDays: _asDouble(j['median_gap_days']),
      lastGapDays: _asDouble(j['last_gap_days']),
      samples: (j['samples'] as num).toInt(),
    );
  }
}

/// Outreach draft lifecycle states. Wire strings must match
/// `DraftStatus` in `core/outreach/src/draft.rs`.
enum DraftStatus {
  pendingReview,
  approved,
  sent,
  discarded,
  failed;

  String toWire() => switch (this) {
        DraftStatus.pendingReview => 'pending_review',
        DraftStatus.approved => 'approved',
        DraftStatus.sent => 'sent',
        DraftStatus.discarded => 'discarded',
        DraftStatus.failed => 'failed',
      };

  static DraftStatus fromWire(String s) {
    return switch (s) {
      'pending_review' => DraftStatus.pendingReview,
      'approved' => DraftStatus.approved,
      'sent' => DraftStatus.sent,
      'discarded' => DraftStatus.discarded,
      'failed' => DraftStatus.failed,
      _ => throw StateError('unknown DraftStatus: $s'),
    };
  }

  bool get isTerminal =>
      this == DraftStatus.sent ||
      this == DraftStatus.discarded ||
      this == DraftStatus.failed;
}

/// Outreach draft.
class Draft {
  Draft({
    required this.id,
    required this.userId,
    required this.personId,
    required this.consentGrant,
    required this.status,
    required this.body,
    required this.firstContact,
    required this.createdAtUnix,
    this.finishedAtUnix,
    this.error,
  });

  final String id;
  final String userId;
  final String personId;
  final String consentGrant;
  final DraftStatus status;
  final String body;
  final bool firstContact;
  final int createdAtUnix;
  final int? finishedAtUnix;
  final String? error;

  /// Rust wraps `Uuid` newtypes like `DraftId(pub Uuid)` which serde
  /// serializes as a wrapped scalar: either a bare string `"..."` or a
  /// single-field object `{"0":"..."}` depending on the wrapper's derive
  /// macros. We accept both shapes defensively.
  factory Draft.fromJson(Map<String, dynamic> j) {
    return Draft(
      id: _unwrapId(j['id']),
      userId: _unwrapId(j['user']),
      personId: _unwrapId(j['person']),
      consentGrant: _unwrapId(j['consent_grant']),
      status: DraftStatus.fromWire(j['status'] as String),
      body: j['body'] as String,
      firstContact: j['first_contact'] as bool,
      createdAtUnix: (j['created_at_unix'] as num).toInt(),
      finishedAtUnix: j['finished_at_unix'] == null
          ? null
          : (j['finished_at_unix'] as num).toInt(),
      error: j['error'] as String?,
    );
  }
}

/// Unwrap `{"0": "<uuid>"}`-style tuple-struct serialization into just
/// the UUID string. Also passes through plain string ids.
String _unwrapId(Object? v) {
  if (v is String) return v;
  if (v is Map) {
    final m = v.cast<String, dynamic>();
    final inner = m['0'];
    if (inner is String) return inner;
  }
  return v.toString();
}

/// Check-in plan returned by `/v1/checkin/plan`.
class CheckinPlan {
  const CheckinPlan({
    required this.opener,
    required this.targetDurationSecs,
    required this.openMicAfterOpener,
  });

  final String opener;
  final int targetDurationSecs;
  final bool openMicAfterOpener;

  factory CheckinPlan.fromJson(Map<String, dynamic> j) {
    return CheckinPlan(
      opener: j['opener'] as String,
      targetDurationSecs: (j['target_duration_secs'] as num).toInt(),
      openMicAfterOpener: j['open_mic_after_opener'] as bool,
    );
  }

  bool get isSilent => opener == 'user_leads' || targetDurationSecs == 0;
}

/// Resurface pick — the memory the server decided to surface.
class ResurfacePick {
  const ResurfacePick({
    required this.memoryId,
    required this.ageDays,
    required this.score,
  });

  final String memoryId;
  final double ageDays;
  final double score;

  factory ResurfacePick.fromJson(Map<String, dynamic> j) {
    return ResurfacePick(
      memoryId: _unwrapId(j['memory_id']),
      ageDays: _asDouble(j['age_days']),
      score: _asDouble(j['score']),
    );
  }
}

double _asDouble(Object? v) {
  if (v is num) return v.toDouble();
  throw StateError('expected num, got $v');
}
