# Meza — Rive artboard spec

Rive file path: `app/assets/rive/meza.riv`
Artboard name: `Meza`
State machine: `MezaMood`

## Inputs (exposed from the state machine)

| Input      | Type    | Notes                                          |
|------------|---------|------------------------------------------------|
| `mood`     | Number  | 0=Idle, 1=Curious, 2=Thinking, 3=Warm, 4=Alert, 5=Shy, 6=Sleepy |
| `intensity`| Number  | 0.0–1.0 — global animation gain                |
| `speaking` | Trigger | Fires when TTS audio begins                    |
| `listening`| Boolean | True while mic is open                          |
| `blink`    | Trigger | Manual blink override                          |

## Colors — bind to runtime palette

The body fill must be a 3-stop linear gradient driven by runtime custom
properties (Rive supports this via the Flutter `RiveAnimationController`
hook). Names:

- `color_top`
- `color_mid`
- `color_bot`

The Flutter widget pushes `VoicePalette.voiceAGradient` or
`voiceBGradient` into these properties on mount and whenever the user
changes voices.

## Timing constraints

| State     | Max FPS | Max motion amplitude |
|-----------|---------|----------------------|
| Idle      | 6       | 2 px                  |
| Curious   | 12      | 6 px                  |
| Thinking  | 8       | 4 px                  |
| Warm      | 10      | 5 px                  |
| Alert     | 24      | 10 px                 |
| Shy       | 4       | 3 px                  |
| Sleepy    | 2       | 1 px                  |

Meza should never look "busy". If you can see the animation from 2m
away without leaning in, it's too much.

## Prohibited

- Faces drawn with a mouth, teeth, or humanlike expressions
- Bouncing / squash-and-stretch
- Pulsing > 15 bpm
- Sad, angry, or frustrated moods (none of the negative emotions)
- Bright red (`#FF0000` and relatives) anywhere in the color pipeline
- Outline strokes on the body

## Handoff reference

Character + animation direction: [docs/14-meza-character.md](../../../docs/14-meza-character.md)
Voice/palette spec: [app/lib/design/palette.dart](../../lib/design/palette.dart)
Companion tonal brief: [docs/03-voice-ux.md](../../../docs/03-voice-ux.md)
