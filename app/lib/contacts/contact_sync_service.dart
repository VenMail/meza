/// Contact sync service: syncs phone contacts, resolves emails to persons.
///
/// Privacy-first design:
/// - All contact data stays on-device in SQLite
/// - Email addresses are hashed (SHA256) for lookup
/// - No plaintext contact data uploaded to server
/// - User can revoke permission anytime; graceful degradation
library;

import 'dart:async';

import 'package:flutter_contacts/flutter_contacts.dart';
import 'package:permission_handler/permission_handler.dart';
import 'package:uuid/uuid.dart';

import '../mail/mail_store.dart';
import 'contact_profile.dart';

/// Service for syncing phone contacts and resolving sender emails to persons.
class ContactSyncService {
  ContactSyncService({required MailStore mailStore}) : _mailStore = mailStore;

  final MailStore _mailStore;
  final _uuid = const Uuid();

  /// Request contact permission and sync if granted.
  /// Returns true if permission granted and sync completed.
  Future<bool> requestAndSync() async {
    final status = await Permission.contacts.request();
    if (status.isGranted) {
      await syncContacts();
      return true;
    }
    return false;
  }

  /// Check if contact permission is granted.
  Future<bool> hasPermission() async {
    final status = await Permission.contacts.status;
    return status.isGranted;
  }

  /// Sync phone contacts into local profiles.
  /// Extracts emails and creates email->person mappings.
  Future<void> syncContacts() async {
    if (!await hasPermission()) return;

    // Fetch contacts with email addresses
    final contacts = await FlutterContacts.getContacts(
      withProperties: true,
      withPhoto: false,
    );

    final now = DateTime.now();

    for (final contact in contacts) {
      // Skip contacts without emails
      if (contact.emails.isEmpty) continue;

      // Generate deterministic personId from contact ID
      // This ensures the same contact gets the same personId across syncs
      final personId = _uuid.v5(
        Namespace.oid.value,
        'contact:${contact.id}',
      );

      // Extract emails with explicit type handling
      final emails = <String>[];
      for (final email in contact.emails) {
        final address = email.address?.trim().toLowerCase();
        if (address != null && address.isNotEmpty) {
          emails.add(address);
        }
      }

      // Extract phone numbers (for future matching)
      final phones = <String>[];
      for (final phone in contact.phones) {
        final number = phone.number?.replaceAll(RegExp(r'[^\d+]'), '');
        if (number != null && number.isNotEmpty) {
          phones.add(number);
        }
      }

      // Build display name from contact name
      final displayName = _buildDisplayName(contact);

      // Check if profile exists
      final existing = await _mailStore.getContactProfile(personId);

      final profile = ContactProfile(
        personId: personId,
        displayName: displayName,
        userAlias: existing?.userAlias, // Preserve user-defined alias
        emailAddresses: emails,
        phoneNumbers: phones,
        createdAt: existing?.createdAt ?? now,
        updatedAt: now,
      );

      // Save profile
      await _mailStore.upsertContactProfile(profile);

      // Create email->person mappings
      for (final email in emails) {
        final mapping = EmailPersonMapping(
          emailHash: EmailHasher.hash(email),
          personId: personId,
          source: 'contact_sync',
        );
        await _mailStore.upsertEmailMapping(mapping);
      }
    }
  }

  /// Build display name from contact name parts.
  String? _buildDisplayName(dynamic contact) {
    final name = contact.name;
    if (name == null) return null;

    final first = name.first as String?;
    final last = name.last as String?;

    final parts = <String>[
      if (first != null && first.isNotEmpty) first,
      if (last != null && last.isNotEmpty) last,
    ];

    if (parts.isEmpty) return null;
    return parts.join(' ');
  }

  /// Resolve email address to person ID.
  /// Returns null if email not associated with any known person.
  Future<String?> resolveEmail(String email) async {
    return await _mailStore.lookupPersonByEmail(email);
  }

  /// Get display name for a person ID.
  /// Returns alias if set, else contact display name, else fallback.
  Future<String> getDisplayName(
    String personId, {
    String? fallback,
  }) async {
    final profile = await _mailStore.getContactProfile(personId);
    return profile?.effectiveName ??
        fallback ??
        'Unknown';
  }

  /// Get full contact profile for a person ID.
  Future<ContactProfile?> getProfile(String personId) async {
    return await _mailStore.getContactProfile(personId);
  }

  /// Set user-defined alias for a person.
  /// e.g., setAlias(personId, 'Mom')
  Future<void> setAlias(String personId, String alias) async {
    await _mailStore.setUserAlias(personId, alias);
  }

  /// Clear user-defined alias.
  Future<void> clearAlias(String personId) async {
    await _mailStore.setUserAlias(personId, null);
  }

  /// Find person by display name or alias (fuzzy match).
  /// Used for alias commands like "Call Susan Mom".
  Future<ContactProfile?> findByName(String name) async {
    final normalized = name.toLowerCase().trim();
    final profiles = await _mailStore.getAllContactProfiles();

    // Exact match on alias
    for (final p in profiles) {
      if (p.userAlias?.toLowerCase() == normalized) return p;
    }

    // Exact match on display name
    for (final p in profiles) {
      if (p.displayName?.toLowerCase() == normalized) return p;
    }

    // Contains match on display name
    for (final p in profiles) {
      final display = p.displayName?.toLowerCase() ?? '';
      if (display.contains(normalized) || normalized.contains(display)) {
        return p;
      }
    }

    return null;
  }

  /// Get all contact profiles (for management UI).
  Future<List<ContactProfile>> getAllProfiles() async {
    return await _mailStore.getAllContactProfiles();
  }

  /// Delete a contact profile and all mappings.
  Future<void> deleteProfile(String personId) async {
    await _mailStore.deleteContactProfile(personId);
  }

  /// Check if any contacts have been synced.
  Future<bool> hasSyncedContacts() async {
    final profiles = await _mailStore.getAllContactProfiles();
    return profiles.isNotEmpty;
  }

  /// Count of synced contacts.
  Future<int> getContactCount() async {
    final profiles = await _mailStore.getAllContactProfiles();
    return profiles.length;
  }
}
