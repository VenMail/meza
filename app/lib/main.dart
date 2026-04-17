import 'package:flutter/material.dart';
import 'design/tokens.dart';
import 'companion/companion_view.dart';
import 'onboarding/voice_picker.dart';

void main() {
  runApp(const MezaamApp());
}

class MezaamApp extends StatelessWidget {
  const MezaamApp({super.key});

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'Mezaam',
      debugShowCheckedModeBanner: false,
      theme: ThemeData(
        useMaterial3: true,
        brightness: Brightness.dark,
        scaffoldBackgroundColor: MezaColors.surfaceVoid,
        textTheme: MezaTypography.textTheme,
      ),
      // MezaTheme wraps the whole app so every widget picks up the
      // time-of-day tilt and the platform reduce-motion signal.
      builder: (context, child) => MezaTheme(child: child ?? const SizedBox()),
      home: const AppEntry(),
    );
  }
}

/// App entry point — shows voice picker first, then companion view.
class AppEntry extends StatefulWidget {
  const AppEntry({super.key});

  @override
  State<AppEntry> createState() => _AppEntryState();
}

class _AppEntryState extends State<AppEntry> {
  VoicePalette? _selectedVoice;

  void _onVoiceSelected(VoicePalette voice) {
    setState(() => _selectedVoice = voice);
  }

  @override
  Widget build(BuildContext context) {
    if (_selectedVoice == null) {
      return VoicePicker(
        onSelected: _onVoiceSelected,
      );
    }

    return CompanionView(
      voicePalette: _selectedVoice!,
      onTextSubmit: (text) {
        // TODO: Connect to Rust gateway via HTTP
        debugPrint('User said: $text');
      },
    );
  }
}
