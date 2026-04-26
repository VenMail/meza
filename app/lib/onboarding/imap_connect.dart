// IMAP connect form.
//
// Shown when the user picks "Other mailbox (IMAP)" in onboarding.
// Collects email + host + port + username + password + TLS flag,
// POSTs to `/v1/mail/accounts/add_imap`. Credentials are encrypted
// at rest on the gateway using AES-GCM + the deployment master key.
// No plaintext password ever leaves this device except over TLS to
// the gateway.

import 'package:flutter/material.dart';

import '../api/gateway_client.dart';
import '../design/palette.dart';
import '../design/typography.dart';

/// Pre-filled values passed back when the form is re-opened after a
/// failed connection attempt. Only cleared when the user taps Cancel.
class ImapInitialValues {
  final String email;
  final String host;
  final String port;
  final bool tls;
  final String username;
  final String password;

  const ImapInitialValues({
    required this.email,
    required this.host,
    required this.port,
    required this.tls,
    required this.username,
    required this.password,
  });
}

class ImapConnectResult {
  final String email;
  final String host;
  final int port;
  final bool tls;
  final String username;
  final String password;

  const ImapConnectResult({
    required this.email,
    required this.host,
    required this.port,
    required this.tls,
    required this.username,
    required this.password,
  });

  ImapInitialValues toInitialValues() => ImapInitialValues(
        email: email,
        host: host,
        port: port.toString(),
        tls: tls,
        username: username,
        password: password,
      );
}

/// Show the IMAP form as a modal bottom sheet. Returns null on
/// cancel, or the filled credentials on submit.
///
/// Pass [initial] to pre-fill the form after a failed attempt.
Future<ImapConnectResult?> showImapConnectSheet(
  BuildContext context, {
  ImapInitialValues? initial,
  GatewayClient? gateway,
}) {
  return showModalBottomSheet<ImapConnectResult>(
    context: context,
    isScrollControlled: true,
    backgroundColor: MezaColors.surfaceVoid,
    shape: const RoundedRectangleBorder(
      borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
    ),
    builder: (_) => _ImapConnectForm(initial: initial, gateway: gateway),
  );
}

class _ImapConnectForm extends StatefulWidget {
  const _ImapConnectForm({this.initial, this.gateway});

  final ImapInitialValues? initial;
  final GatewayClient? gateway;

  @override
  State<_ImapConnectForm> createState() => _ImapConnectFormState();
}

class _ImapConnectFormState extends State<_ImapConnectForm> {
  final _formKey = GlobalKey<FormState>();
  late final _email    = TextEditingController(text: widget.initial?.email    ?? '');
  late final _host     = TextEditingController(text: widget.initial?.host     ?? '');
  late final _port     = TextEditingController(text: widget.initial?.port     ?? '993');
  late final _username = TextEditingController(text: widget.initial?.username ?? '');
  late final _password = TextEditingController(text: widget.initial?.password ?? '');
  late bool _tls = widget.initial?.tls ?? true;
  bool _obscure = true;

  // Test Connection state
  int  _testFailures = 0;
  bool _testBusy = false;
  String? _testError;
  bool _testOk = false;

  @override
  void dispose() {
    _email.dispose();
    _host.dispose();
    _port.dispose();
    _username.dispose();
    _password.dispose();
    super.dispose();
  }

  /// Infer host from email on blur. Covers the 8-ish common providers
  /// most users actually have without needing to copy-paste from a
  /// docs page.
  void _autofillHost() {
    final email = _email.text.trim();
    if (email.isEmpty || !email.contains('@')) return;
    if (_host.text.isNotEmpty) return;
    if (_username.text.isEmpty) _username.text = email;
    final domain = email.split('@').last.toLowerCase();
    final guess = _imapHostForDomain(domain);
    if (guess != null) _host.text = guess;
  }

  static String? _imapHostForDomain(String domain) {
    const map = <String, String>{
      'fastmail.com': 'imap.fastmail.com',
      'fastmail.fm':  'imap.fastmail.com',
      'icloud.com':   'imap.mail.me.com',
      'me.com':       'imap.mail.me.com',
      'mac.com':      'imap.mail.me.com',
      'yahoo.com':    'imap.mail.yahoo.com',
      'aol.com':      'imap.aol.com',
      'zoho.com':     'imap.zoho.com',
      'gmx.com':      'imap.gmx.com',
      'gmx.net':      'imap.gmx.net',
      'mail.com':     'imap.mail.com',
      'protonmail.com': 'imap.protonmail.ch',
      'proton.me':      'imap.protonmail.ch',
      'hey.com':        'imap.hey.com',
    };
    return map[domain];
  }

  Future<void> _testConnection() async {
    if (_testFailures >= 2) {
      // "Clear" behaviour
      _email.clear();
      _host.clear();
      _port.text = '993';
      _username.clear();
      _password.clear();
      setState(() {
        _tls = true;
        _testFailures = 0;
        _testError = null;
        _testOk = false;
      });
      return;
    }

    if (!(_formKey.currentState?.validate() ?? false)) return;

    final gw = widget.gateway;
    if (gw == null) {
      setState(() {
        _testError = 'Test unavailable (no gateway client).';
        _testOk = false;
      });
      return;
    }

    setState(() {
      _testBusy = true;
      _testError = null;
      _testOk = false;
    });

    final result = await gw.mailAccountTestImap(
      host: _host.text.trim(),
      port: int.tryParse(_port.text.trim()) ?? 993,
      tls: _tls,
      username: _username.text.trim(),
      password: _password.text,
    );

    if (!mounted) return;
    if (result.ok) {
      setState(() {
        _testBusy = false;
        _testOk = true;
        _testError = null;
        _testFailures = 0;
      });
    } else {
      setState(() {
        _testBusy = false;
        _testOk = false;
        _testFailures++;
        _testError = result.error ?? 'Connection failed.';
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final bottom = MediaQuery.of(context).viewInsets.bottom;
    return Padding(
      padding: EdgeInsets.only(bottom: bottom),
      child: DraggableScrollableSheet(
        expand: false,
        initialChildSize: 0.9,
        minChildSize: 0.6,
        maxChildSize: 0.95,
        builder: (_, scrollCtrl) => Form(
          key: _formKey,
          child: ListView(
            controller: scrollCtrl,
            padding: const EdgeInsets.fromLTRB(24, 18, 24, 32),
            children: [
              _handle(),
              const SizedBox(height: 12),
              Text(
                'Connect an IMAP mailbox',
                style: MezaTypography.displaySmall.copyWith(
                  color: MezaColors.inkPrimary,
                ),
                textAlign: TextAlign.center,
              ),
              const SizedBox(height: 6),
              Text(
                'Your password is encrypted before it leaves. We never see the plaintext after handoff.',
                style: MezaTypography.bodyLarge.copyWith(
                  color: MezaColors.inkMuted,
                ),
                textAlign: TextAlign.center,
              ),
              const SizedBox(height: 22),
              _field(
                label: 'Email address',
                controller: _email,
                keyboardType: TextInputType.emailAddress,
                onEditingComplete: _autofillHost,
                validator: (v) => (v == null || !v.contains('@'))
                    ? 'Enter a full email address'
                    : null,
              ),
              const SizedBox(height: 12),
              _field(
                label: 'IMAP host',
                controller: _host,
                hintText: 'imap.fastmail.com',
                validator: (v) => (v == null || v.trim().isEmpty)
                    ? 'Host is required'
                    : null,
              ),
              const SizedBox(height: 12),
              Row(
                children: [
                  Expanded(
                    child: _field(
                      label: 'Port',
                      controller: _port,
                      keyboardType: TextInputType.number,
                      validator: (v) {
                        final n = int.tryParse(v ?? '');
                        if (n == null || n < 1 || n > 65535) {
                          return '1–65535';
                        }
                        return null;
                      },
                    ),
                  ),
                  const SizedBox(width: 12),
                  Expanded(
                    child: Row(
                      children: [
                        Switch(
                          value: _tls,
                          onChanged: (v) => setState(() => _tls = v),
                        ),
                        Text(
                          'TLS',
                          style: MezaTypography.bodyLarge.copyWith(
                            color: MezaColors.inkPrimary,
                          ),
                        ),
                      ],
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 12),
              _field(
                label: 'Username',
                controller: _username,
                hintText: 'usually your email',
                validator: (v) => (v == null || v.isEmpty)
                    ? 'Username is required'
                    : null,
              ),
              const SizedBox(height: 12),
              _field(
                label: 'Password',
                controller: _password,
                obscureText: _obscure,
                suffix: IconButton(
                  icon: Icon(
                    _obscure ? Icons.visibility : Icons.visibility_off,
                    color: MezaColors.inkMuted,
                  ),
                  onPressed: () => setState(() => _obscure = !_obscure),
                ),
                validator: (v) => (v == null || v.isEmpty)
                    ? 'Password is required'
                    : null,
              ),
              const SizedBox(height: 16),

              // Test Connection / Clear button
              if (widget.gateway != null) ...[
                OutlinedButton(
                  onPressed: _testBusy ? null : _testConnection,
                  style: OutlinedButton.styleFrom(
                    padding: const EdgeInsets.symmetric(vertical: 14),
                    foregroundColor: _testFailures >= 2
                        ? MezaColors.inkMuted
                        : MezaColors.accentEmber,
                    side: BorderSide(
                      color: _testFailures >= 2
                          ? MezaColors.inkSubtle
                          : MezaColors.accentEmber.withValues(alpha: 0.6),
                    ),
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(12),
                    ),
                  ),
                  child: _testBusy
                      ? const SizedBox(
                          width: 18,
                          height: 18,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        )
                      : Text(
                          _testFailures >= 2 ? 'Clear' : 'Test Connection',
                          style: MezaTypography.labelLarge,
                        ),
                ),
                if (_testOk) ...[
                  const SizedBox(height: 6),
                  Row(
                    mainAxisAlignment: MainAxisAlignment.center,
                    children: [
                      const Icon(Icons.check_circle_outline,
                          color: Colors.green, size: 16),
                      const SizedBox(width: 6),
                      Text(
                        'Connection successful',
                        style: MezaTypography.bodyLarge
                            .copyWith(color: Colors.green),
                      ),
                    ],
                  ),
                ],
                if (_testError != null) ...[
                  const SizedBox(height: 6),
                  Text(
                    _testError!,
                    style: MezaTypography.bodyLarge.copyWith(
                      color: MezaColors.accentEmber,
                    ),
                    textAlign: TextAlign.center,
                  ),
                  if (_testFailures >= 2)
                    Padding(
                      padding: const EdgeInsets.only(top: 4),
                      child: Text(
                        'Tap "Clear" to start over.',
                        style: MezaTypography.labelSmall.copyWith(
                          color: MezaColors.inkSubtle,
                        ),
                        textAlign: TextAlign.center,
                      ),
                    ),
                ],
                const SizedBox(height: 12),
              ],

              ElevatedButton(
                onPressed: _submit,
                style: ElevatedButton.styleFrom(
                  backgroundColor: MezaColors.accentEmber,
                  foregroundColor: MezaColors.inkPrimary,
                  padding: const EdgeInsets.symmetric(vertical: 16),
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(16),
                  ),
                ),
                child: Text(
                  'Connect',
                  style: MezaTypography.labelLarge.copyWith(
                    color: MezaColors.inkPrimary,
                  ),
                ),
              ),
              TextButton(
                onPressed: () => Navigator.of(context).pop(null),
                child: Text(
                  'Cancel',
                  style: MezaTypography.bodyLarge.copyWith(
                    color: MezaColors.inkMuted,
                  ),
                ),
              ),
              const SizedBox(height: 16),
              Text(
                'Tip: Gmail / Outlook / Yahoo require an app password — '
                'generate one in your mail provider settings.',
                style: MezaTypography.labelSmall.copyWith(
                  color: MezaColors.inkSubtle,
                ),
                textAlign: TextAlign.center,
              ),
            ],
          ),
        ),
      ),
    );
  }

  void _submit() {
    if (!(_formKey.currentState?.validate() ?? false)) return;
    Navigator.of(context).pop(
      ImapConnectResult(
        email: _email.text.trim(),
        host: _host.text.trim(),
        port: int.tryParse(_port.text.trim()) ?? 993,
        tls: _tls,
        username: _username.text.trim(),
        password: _password.text,
      ),
    );
  }

  Widget _handle() => Center(
        child: Container(
          width: 42,
          height: 4,
          decoration: BoxDecoration(
            color: MezaColors.inkSubtle.withValues(alpha: 0.4),
            borderRadius: BorderRadius.circular(2),
          ),
        ),
      );

  Widget _field({
    required String label,
    required TextEditingController controller,
    String? hintText,
    TextInputType? keyboardType,
    bool obscureText = false,
    Widget? suffix,
    VoidCallback? onEditingComplete,
    String? Function(String?)? validator,
  }) {
    return TextFormField(
      controller: controller,
      keyboardType: keyboardType,
      obscureText: obscureText,
      onEditingComplete: onEditingComplete,
      validator: validator,
      autocorrect: false,
      enableSuggestions: false,
      style: MezaTypography.bodyLarge.copyWith(color: MezaColors.inkPrimary),
      decoration: InputDecoration(
        labelText: label,
        hintText: hintText,
        filled: true,
        fillColor: MezaColors.surfaceRaised,
        suffixIcon: suffix,
        labelStyle: MezaTypography.labelSmall.copyWith(
          color: MezaColors.inkMuted,
        ),
        border: OutlineInputBorder(
          borderRadius: BorderRadius.circular(12),
          borderSide: BorderSide(
            color: MezaColors.inkSubtle.withValues(alpha: 0.2),
          ),
        ),
      ),
    );
  }
}
