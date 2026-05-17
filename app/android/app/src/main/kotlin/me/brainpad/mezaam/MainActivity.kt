package me.brainpad.mezaam

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import android.os.Build
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.embedding.android.FlutterActivity
import io.flutter.plugin.common.MethodChannel
import java.util.concurrent.Executors

class MainActivity : FlutterActivity() {
    private val audioExecutor = Executors.newSingleThreadExecutor()
    private var audioTrack: AudioTrack? = null

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        MethodChannel(
            flutterEngine.dartExecutor.binaryMessenger,
            "mezaam/audio_pcm"
        ).setMethodCallHandler { call, result ->
            when (call.method) {
                "start" -> {
                    val sampleRate = call.argument<Int>("sampleRate") ?: 24000
                    val volume = (call.argument<Double>("volume") ?: 1.0).toFloat()
                    audioExecutor.execute {
                        stopTrack()
                        val minBuffer = AudioTrack.getMinBufferSize(
                            sampleRate,
                            AudioFormat.CHANNEL_OUT_MONO,
                            AudioFormat.ENCODING_PCM_16BIT
                        )
                        val bufferSize = maxOf(minBuffer * 4, sampleRate / 2)
                        val attrs = AudioAttributes.Builder()
                            .setUsage(AudioAttributes.USAGE_MEDIA)
                            .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                            .build()
                        val format = AudioFormat.Builder()
                            .setSampleRate(sampleRate)
                            .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                            .setChannelMask(AudioFormat.CHANNEL_OUT_MONO)
                            .build()
                        audioTrack = AudioTrack.Builder()
                            .setAudioAttributes(attrs)
                            .setAudioFormat(format)
                            .setBufferSizeInBytes(bufferSize)
                            .setTransferMode(AudioTrack.MODE_STREAM)
                            .build()
                            .also {
                                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.LOLLIPOP) {
                                    it.setVolume(volume)
                                }
                                it.play()
                            }
                    }
                    result.success(null)
                }
                "write" -> {
                    val bytes = call.arguments as? ByteArray
                    if (bytes != null && bytes.isNotEmpty()) {
                        audioExecutor.execute {
                            audioTrack?.write(bytes, 0, bytes.size)
                        }
                    }
                    result.success(null)
                }
                "setVolume" -> {
                    val volume = (call.arguments as? Double ?: 1.0).toFloat()
                    audioExecutor.execute {
                        audioTrack?.setVolume(volume)
                    }
                    result.success(null)
                }
                "stop" -> {
                    audioExecutor.execute { stopTrack() }
                    result.success(null)
                }
                else -> result.notImplemented()
            }
        }
    }

    private fun stopTrack() {
        audioTrack?.let {
            try {
                it.pause()
                it.flush()
                it.stop()
            } catch (_: Throwable) {
            } finally {
                it.release()
            }
        }
        audioTrack = null
    }
}
