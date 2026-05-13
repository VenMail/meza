// Venmail OTP sign-in flow.
//
// Two-step bottom sheet:
//   Step 1 — user enters their Venmail email → gateway POSTs request-otp
//   Step 2 — user enters the 6-digit code from email → gateway POSTs verify-otp
//
// Returns VenmailSignInResult on success, null on cancel/error.

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../api/gateway_client.dart';
import '../design/palette.dart';
import '../design/typography.dart';

class VenmailSignInResult {
  final String token;
  final String email;
  final String name;

  const VenmailSignInResult({
    required this.token,
    required this.email,
    required this.name,
  });
}

Future<VenmailSignInResult?> showVenmailSignInSheet(
  BuildContext context,
  GatewayClient gateway,
) {
  return showModalBottomSheet<VenmailSignInResult>(
    context: context,
    isScrollControlled: true,
    backgroundColor: MezaColors.surfaceVoid,
    shape: const RoundedRectangleBorder(
      borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
    ),
    builder: (_) => _VenmailSignInSheet(gateway: gateway),
  );
}

class _VenmailSignInSheet extends StatefulWidget {
  const _VenmailSignInSheet({required this.gateway});
  final GatewayClient gateway;

  @override
  State<_VenmailSignInSheet> createState() => _VenmailSignInSheetState();
}

enum _Step { email, otp }

class _VenmailSignInSheetState extends State<_VenmailSignInSheet> {
  _Step _step = _Step.email;

  final _emailCtrl = TextEditingController();
  final _otpCtrl = TextEditingController();
  final _emailKey = GlobalKey<FormState>();

  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _emailCtrl.dispose();
    _otpCtrl.dispose();
    super.dispose();
  }

  Future<void> _sendCode() async {
    if (!(_emailKey.currentState?.validate() ?? false)) return;
    setState(() {
      _busy = true;
      _error = null;
    });

    try {
      final ok = await widget.gateway.venMailRequestOtp(
        email: _emailCtrl.text.trim(),
      );

      if (!mounted) return;
      if (ok) {
        setState(() {
          _busy = false;
          _step = _Step.otp;
        });
      } else {
        setState(() {
          _busy = false;
          _error = 'No Venmail account found for that email.';
        });
      }
    } on GatewayException catch (e) {
      if (!mounted) return;
      final message = e.status == 404
          ? 'No Venmail account found for that email.'
          : e.status == 0
              ? 'Could not reach Venmail. Check the backend connection and try again.'
              : 'Venmail sign-in is unavailable right now. Try again in a moment.';
      setState(() {
        _busy = false;
        _error = message;
      });
    } catch (_) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _error =
            'Venmail sign-in is unavailable right now. Try again in a moment.';
      });
    }
  }

  Future<void> _verifyCode() async {
    final otp = _otpCtrl.text.trim();
    if (otp.length != 6) return;

    setState(() {
      _busy = true;
      _error = null;
    });

    final tokens = await widget.gateway.venMailVerifyOtp(
      email: _emailCtrl.text.trim(),
      otp: otp,
    );

    if (!mounted) return;
    if (tokens != null) {
      Navigator.of(context).pop(
        VenmailSignInResult(
          token: tokens.token,
          email: tokens.email,
          name: tokens.name,
        ),
      );
    } else {
      setState(() {
        _busy = false;
        _error = 'Incorrect code — check your email and try again.';
        _otpCtrl.clear();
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
        initialChildSize: 0.55,
        minChildSize: 0.4,
        maxChildSize: 0.75,
        builder: (_, scrollCtrl) => ListView(
          controller: scrollCtrl,
          padding: const EdgeInsets.fromLTRB(24, 18, 24, 32),
          children: [
            _handle(),
            const SizedBox(height: 16),
            if (_step == _Step.email) _emailStep() else _otpStep(),
          ],
        ),
      ),
    );
  }

  Widget _emailStep() {
    return Form(
      key: _emailKey,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(
            'Login with Venmail',
            style: MezaTypography.displaySmall.copyWith(
              color: MezaColors.inkPrimary,
            ),
            textAlign: TextAlign.center,
          ),
          const SizedBox(height: 8),
          Text(
            'Enter your Venmail email. We\'ll send a one-time code.',
            style:
                MezaTypography.bodyLarge.copyWith(color: MezaColors.inkMuted),
            textAlign: TextAlign.center,
          ),
          const SizedBox(height: 24),
          TextFormField(
            controller: _emailCtrl,
            keyboardType: TextInputType.emailAddress,
            autofocus: true,
            textInputAction: TextInputAction.done,
            onFieldSubmitted: (_) => _busy ? null : _sendCode(),
            autocorrect: false,
            enableSuggestions: false,
            style:
                MezaTypography.bodyLarge.copyWith(color: MezaColors.inkPrimary),
            validator: (v) =>
                (v == null || !v.contains('@')) ? 'Enter a valid email' : null,
            decoration: InputDecoration(
              labelText: 'Venmail email',
              filled: true,
              fillColor: MezaColors.surfaceRaised,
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
          ),
          if (_error != null) ...[
            const SizedBox(height: 10),
            Text(
              _error!,
              style: MezaTypography.bodyLarge.copyWith(
                color: MezaColors.accentEmber,
              ),
              textAlign: TextAlign.center,
            ),
          ],
          const SizedBox(height: 18),
          ElevatedButton(
            onPressed: _busy ? null : _sendCode,
            style: ElevatedButton.styleFrom(
              backgroundColor: MezaColors.accentEmber,
              foregroundColor: MezaColors.inkPrimary,
              padding: const EdgeInsets.symmetric(vertical: 16),
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(16),
              ),
            ),
            child: _busy
                ? const SizedBox(
                    width: 20,
                    height: 20,
                    child: CircularProgressIndicator(
                        strokeWidth: 2, color: Colors.white),
                  )
                : Text(
                    'Send Code',
                    style: MezaTypography.labelLarge.copyWith(
                      color: MezaColors.inkPrimary,
                    ),
                  ),
          ),
          TextButton(
            onPressed: () => Navigator.of(context).pop(null),
            child: Text(
              'Cancel',
              style:
                  MezaTypography.bodyLarge.copyWith(color: MezaColors.inkMuted),
            ),
          ),
        ],
      ),
    );
  }

  Widget _otpStep() {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text(
          'Check your email',
          style: MezaTypography.displaySmall.copyWith(
            color: MezaColors.inkPrimary,
          ),
          textAlign: TextAlign.center,
        ),
        const SizedBox(height: 8),
        Text(
          'Enter the 6-digit code sent to ${_emailCtrl.text.trim()}',
          style: MezaTypography.bodyLarge.copyWith(color: MezaColors.inkMuted),
          textAlign: TextAlign.center,
        ),
        const SizedBox(height: 24),
        TextField(
          controller: _otpCtrl,
          autofocus: true,
          keyboardType: TextInputType.number,
          textAlign: TextAlign.center,
          maxLength: 6,
          inputFormatters: [FilteringTextInputFormatter.digitsOnly],
          style: MezaTypography.displaySmall.copyWith(
            color: MezaColors.inkPrimary,
            letterSpacing: 10,
          ),
          decoration: InputDecoration(
            counterText: '',
            filled: true,
            fillColor: MezaColors.surfaceRaised,
            hintText: '000000',
            hintStyle: MezaTypography.displaySmall.copyWith(
              color: MezaColors.inkSubtle.withValues(alpha: 0.4),
              letterSpacing: 10,
            ),
            border: OutlineInputBorder(
              borderRadius: BorderRadius.circular(12),
              borderSide: BorderSide(
                color: MezaColors.inkSubtle.withValues(alpha: 0.2),
              ),
            ),
          ),
          onChanged: (v) {
            if (v.length == 6 && !_busy) _verifyCode();
          },
        ),
        if (_error != null) ...[
          const SizedBox(height: 10),
          Text(
            _error!,
            style: MezaTypography.bodyLarge.copyWith(
              color: MezaColors.accentEmber,
            ),
            textAlign: TextAlign.center,
          ),
        ],
        const SizedBox(height: 18),
        ElevatedButton(
          onPressed: (_busy || _otpCtrl.text.length != 6) ? null : _verifyCode,
          style: ElevatedButton.styleFrom(
            backgroundColor: MezaColors.accentEmber,
            foregroundColor: MezaColors.inkPrimary,
            padding: const EdgeInsets.symmetric(vertical: 16),
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(16),
            ),
          ),
          child: _busy
              ? const SizedBox(
                  width: 20,
                  height: 20,
                  child: CircularProgressIndicator(
                      strokeWidth: 2, color: Colors.white),
                )
              : Text(
                  'Verify',
                  style: MezaTypography.labelLarge.copyWith(
                    color: MezaColors.inkPrimary,
                  ),
                ),
        ),
        const SizedBox(height: 6),
        Row(
          mainAxisAlignment: MainAxisAlignment.center,
          children: [
            Text(
              "Didn't get it? ",
              style:
                  MezaTypography.bodyLarge.copyWith(color: MezaColors.inkMuted),
            ),
            TextButton(
              onPressed: _busy
                  ? null
                  : () {
                      setState(() {
                        _step = _Step.email;
                        _otpCtrl.clear();
                        _error = null;
                      });
                    },
              child: Text(
                'Resend',
                style: MezaTypography.bodyLarge.copyWith(
                  color: MezaColors.accentEmber,
                ),
              ),
            ),
          ],
        ),
        TextButton(
          onPressed: () => Navigator.of(context).pop(null),
          child: Text(
            'Cancel',
            style:
                MezaTypography.bodyLarge.copyWith(color: MezaColors.inkMuted),
          ),
        ),
      ],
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
}
