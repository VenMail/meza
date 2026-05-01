/// Intent handler for alias learning commands.
///
/// Handles voice commands like:
/// - "Call Susan Mom"
/// - "Susan is Mom"
/// - "Remember Susan Pierce is Mom"
/// - "Mom is Susan Pierce"
///
/// Updates the user's alias for a contact, which affects:
/// - Voice digest ("2 notes from Mom")
/// - UI display names
/// - Outreach drafts
library;

import '../contacts/contact_sync_service.dart';

/// Parsed alias command.
class AliasCommand {
  const AliasCommand({
    required this.targetName,
    required this.alias,
  });

  /// The person's name/email (what we're aliasing FROM).
  final String targetName;

  /// The alias to apply (what we're aliasing TO).
  final String alias;
}

/// Handler for alias-related voice intents.
class AliasIntentHandler {
  AliasIntentHandler({required ContactSyncService contactSync})
      : _contactSync = contactSync;

  final ContactSyncService _contactSync;

  /// Try to parse and handle an alias command.
  /// Returns true if the command was handled, false if not an alias command.
  Future<bool> handle(String text) async {
    final command = _parseCommand(text);
    if (command == null) return false;

    // Find the person by name
    final profile = await _contactSync.findByName(command.targetName);
    if (profile == null) {
      // Person not found - could be a new sender not in contacts yet
      // We could store this as a "pending alias" to apply when we see the email
      return false;
    }

    // Set the alias
    await _contactSync.setAlias(profile.personId, command.alias);

    return true;
  }

  /// Generate a confirmation message for setting an alias.
  String getConfirmationMessage(String alias, String? displayName) {
    final name = displayName ?? 'them';
    return "Got it. I'll call $name '$alias' now.";
  }

  /// Parse potential alias commands from text.
  /// Returns null if not a recognizable alias command.
  AliasCommand? _parseCommand(String text) {
    final lower = text.toLowerCase().trim();

    // Pattern: "Call [Name] [Alias]"
    // e.g., "Call Susan Mom"
    final callPattern = RegExp(
      r'^call\s+(\S+(?:\s+\S+)?)\s+(\S+)$',
      caseSensitive: false,
    );
    final callMatch = callPattern.firstMatch(lower);
    if (callMatch != null) {
      return AliasCommand(
        targetName: _titleCase(callMatch.group(1)!),
        alias: _titleCase(callMatch.group(2)!),
      );
    }

    // Pattern: "[Name] is [Alias]"
    // e.g., "Susan is Mom", "Susan Pierce is Mom"
    final isPattern = RegExp(
      r'^(\S+(?:\s+\S+)?)\s+is\s+(\S+)$',
      caseSensitive: false,
    );
    final isMatch = isPattern.firstMatch(lower);
    if (isMatch != null) {
      return AliasCommand(
        targetName: _titleCase(isMatch.group(1)!),
        alias: _titleCase(isMatch.group(2)!),
      );
    }

    // Pattern: "Remember [Name] is [Alias]"
    // e.g., "Remember Susan is Mom"
    final rememberPattern = RegExp(
      r'^remember\s+(\S+(?:\s+\S+)?)\s+is\s+(\S+)$',
      caseSensitive: false,
    );
    final rememberMatch = rememberPattern.firstMatch(lower);
    if (rememberMatch != null) {
      return AliasCommand(
        targetName: _titleCase(rememberMatch.group(1)!),
        alias: _titleCase(rememberMatch.group(2)!),
      );
    }

    // Pattern: "[Alias] is [Name]" (reverse)
    // e.g., "Mom is Susan"
    final reversePattern = RegExp(
      r'^(\S+)\s+is\s+(\S+(?:\s+\S+)?)$',
      caseSensitive: false,
    );
    final reverseMatch = reversePattern.firstMatch(lower);
    if (reverseMatch != null) {
      final first = reverseMatch.group(1)!;
      final second = reverseMatch.group(2)!;

      // Heuristic: if first is a single word and second is longer,
      // likely "Alias is Name" format
      if (first.split(' ').length == 1 &&
          second.split(' ').length >= 1 &&
          !_looksLikeEmail(second)) {
        return AliasCommand(
          targetName: _titleCase(second),
          alias: _titleCase(first),
        );
      }
    }

    return null;
  }

  /// Convert string to title case.
  String _titleCase(String s) {
    if (s.isEmpty) return s;
    return s.split(' ').map((word) {
      if (word.isEmpty) return word;
      return word[0].toUpperCase() + word.substring(1).toLowerCase();
    }).join(' ');
  }

  /// Check if string looks like an email address.
  bool _looksLikeEmail(String s) {
    return s.contains('@') && s.contains('.');
  }

  /// Check if text is likely an alias command (for intent routing).
  bool isAliasCommand(String text) {
    final lower = text.toLowerCase().trim();
    return lower.startsWith('call ') ||
        lower.startsWith('remember ') ||
        (lower.contains(' is ') && !lower.contains('@'));
  }
}
