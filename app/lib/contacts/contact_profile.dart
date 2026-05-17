/// Contact profile and email-to-person mapping models.
///
/// Privacy: All contact data stays on-device. Email hashes (SHA256) are used
/// for lookup, never plaintext emails in indexes.
library;

import 'dart:convert';

import 'package:crypto/crypto.dart' show sha256;
import 'package:meta/meta.dart' show immutable;

/// A person in the user's life, linked to contact data and aliases.
@immutable
class ContactProfile {
  const ContactProfile({
    required this.personId,
    this.displayName,
    this.userAlias,
    this.emailAddresses = const [],
    this.phoneNumbers = const [],
    required this.createdAt,
    required this.updatedAt,
  });

  /// UUID, minted on-device. Stable across syncs.
  final String personId;

  /// Name from phone contact (e.g., "Susan Pierce").
  final String? displayName;

  /// User-defined alias (e.g., "Mom"). Takes precedence over displayName.
  final String? userAlias;

  /// Email addresses associated with this person.
  final List<String> emailAddresses;

  /// Phone numbers (optional, for future matching).
  final List<String> phoneNumbers;

  final DateTime createdAt;
  final DateTime updatedAt;

  /// The effective name to display (alias wins, then contact name).
  String? get effectiveName => userAlias ?? displayName;

  Map<String, dynamic> toJson() => {
        'person_id': personId,
        'display_name': displayName,
        'user_alias': userAlias,
        'emails': jsonEncode(emailAddresses),
        'phone_numbers': jsonEncode(phoneNumbers),
        'created_at': createdAt.millisecondsSinceEpoch,
        'updated_at': updatedAt.millisecondsSinceEpoch,
      };

  factory ContactProfile.fromJson(Map<String, dynamic> j) {
    return ContactProfile(
      personId: j['person_id'] as String,
      displayName: j['display_name'] as String?,
      userAlias: j['user_alias'] as String?,
      emailAddresses: _parseStringList(j['emails']),
      phoneNumbers: _parseStringList(j['phone_numbers']),
      createdAt: DateTime.fromMillisecondsSinceEpoch(j['created_at'] as int),
      updatedAt: DateTime.fromMillisecondsSinceEpoch(j['updated_at'] as int),
    );
  }

  ContactProfile copyWith({
    String? displayName,
    String? userAlias,
    List<String>? emailAddresses,
    List<String>? phoneNumbers,
    DateTime? updatedAt,
  }) {
    return ContactProfile(
      personId: personId,
      displayName: displayName ?? this.displayName,
      userAlias: userAlias ?? this.userAlias,
      emailAddresses: emailAddresses ?? this.emailAddresses,
      phoneNumbers: phoneNumbers ?? this.phoneNumbers,
      createdAt: createdAt,
      updatedAt: updatedAt ?? this.updatedAt,
    );
  }

  static List<String> _parseStringList(dynamic value) {
    if (value == null) return const [];
    if (value is String) {
      try {
        final decoded = jsonDecode(value) as List<dynamic>;
        return decoded.cast<String>();
      } catch (_) {
        return const [];
      }
    }
    return const [];
  }
}

/// Email-to-person mapping with source tracking for transparency.
@immutable
class EmailPersonMapping {
  const EmailPersonMapping({
    required this.emailHash,
    required this.personId,
    required this.source,
  });

  /// SHA256 hash of normalized email address.
  final String emailHash;

  /// References ContactProfile.personId
  final String personId;

  /// How this mapping was created: 'contact_sync', 'user_alias', 'inferred'
  final String source;

  Map<String, dynamic> toJson() => {
        'email_hash': emailHash,
        'person_id': personId,
        'source': source,
      };

  factory EmailPersonMapping.fromJson(Map<String, dynamic> j) {
    return EmailPersonMapping(
      emailHash: j['email_hash'] as String,
      personId: j['person_id'] as String,
      source: j['source'] as String,
    );
  }
}

/// Utility for email normalization and hashing.
class EmailHasher {
  /// Normalize email for consistent matching.
  /// - Lowercase
  /// - Remove +tags (e.g., user+tag@gmail.com → user@gmail.com)
  /// - Remove Gmail dots (e.g., j.doe@gmail.com → jdoe@gmail.com)
  static String normalize(String email) {
    final normalized = email.toLowerCase().trim();

    // Extract local part and domain
    final atIndex = normalized.lastIndexOf('@');
    if (atIndex == -1) return normalized;

    var local = normalized.substring(0, atIndex);
    final domain = normalized.substring(atIndex + 1);

    // Remove +tag
    final plusIndex = local.indexOf('+');
    if (plusIndex != -1) {
      local = local.substring(0, plusIndex);
    }

    // Remove dots for Gmail
    if (domain == 'gmail.com' || domain == 'googlemail.com') {
      local = local.replaceAll('.', '');
    }

    return '$local@$domain';
  }

  /// Generate SHA256 hash of normalized email.
  static String hash(String email) {
    final normalized = normalize(email);
    final bytes = utf8.encode(normalized);
    final hash = sha256.convert(bytes);
    return hash.toString();
  }
}
