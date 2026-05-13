// Audio session config for Mezaam.
//
// One init at app boot. Sets iOS `AVAudioSession` to playAndRecord with
// voiceChat mode (enables echo cancellation so Meza's own voice is not
// re-captured by the mic when running on AirPods / built-in speaker).
// Android gets `AudioFocusGainTransientMayDuck` with voiceCommunication
// usage — ducks music, releases focus when Meza stops speaking.
//
// Web: no-op (browser controls audio policy).

import 'package:audio_session/audio_session.dart';
import 'package:flutter/foundation.dart';

class AudioSessionConfig {
  static Future<void> configure() async {
    if (kIsWeb) return;
    try {
      final session = await AudioSession.instance;
      await session.configure(AudioSessionConfiguration(
        avAudioSessionCategory: AVAudioSessionCategory.playAndRecord,
        avAudioSessionCategoryOptions:
            AVAudioSessionCategoryOptions.allowBluetooth |
                AVAudioSessionCategoryOptions.allowBluetoothA2dp |
                AVAudioSessionCategoryOptions.defaultToSpeaker |
                AVAudioSessionCategoryOptions.duckOthers,
        avAudioSessionMode: AVAudioSessionMode.voiceChat,
        avAudioSessionRouteSharingPolicy:
            AVAudioSessionRouteSharingPolicy.defaultPolicy,
        avAudioSessionSetActiveOptions:
            AVAudioSessionSetActiveOptions.notifyOthersOnDeactivation,
        androidAudioAttributes: const AndroidAudioAttributes(
          contentType: AndroidAudioContentType.speech,
          usage: AndroidAudioUsage.voiceCommunication,
        ),
        androidAudioFocusGainType: AndroidAudioFocusGainType.gainTransientMayDuck,
        androidWillPauseWhenDucked: false,
      ));
      await session.setActive(true);
    } catch (e) {
      debugPrint('audio_session: configure failed $e');
    }
  }
}
