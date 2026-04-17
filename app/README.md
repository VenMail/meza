# app/

Flutter client for Mezaam (iOS + Android, v1).

Implements the 2028-feel UI/UX from `docs/11-ui-ux-brief.md` — voice-first, presence-driven, radically minimal.

## Project Structure

```
lib/
├── companion/
│   ├── avatar_field.dart      # Breathing orb with Voice A/B palettes (shader-ready)
│   ├── companion_view.dart    # The one root surface (listening/speaking/quiet moods)
│   └── moods.dart             # Mood state machine
├── onboarding/
│   └── voice_picker.dart      # Two orbs side by side ("warmer" vs "cooler")
├── privacy/
│   └── privacy_light.dart     # User-centric presence indicator (meaning, not metrics)
├── design/
│   ├── tokens.dart            # Unified exports
│   ├── palette.dart           # Colors, Voice A/B palettes, Privacy Light states
│   ├── typography.dart        # Hanken Grotesk + Fraunces, variable weights
│   ├── motion.dart            # calm/arrive/hush/sweep/pulse animations
│   └── haptics.dart           # Meza's haptic signature
└── main.dart                  # App entry with voice picker → companion flow
```

## Typography

- **Hanken Grotesk** (variable, OFL) — ambient UI
- **Fraunces** (variable with SOFT/WONK axes, OFL) — memory content

Both embedded in `assets/fonts/` for identical rendering on iOS and Android.

## UI Principles (enforced in code)

- **Avatar is the UI** — `AvatarField` is the primary interface element
- **Dark default** — `MezaColors.surfaceVoid` (#0B0705) as scaffold background
- **Privacy Light** — shows "Just between us." / "I asked for a hand with that." / "Resting."
- **No navigation** — one `CompanionView` with mood transformations
- **Voice-first** — long-press orb for text input fallback

## Rules (from `.windsurf/rules/mezaam.md`)

- No direct LLM calls; talk only to the gateway over HTTP (WSS/WebRTC in later milestones).
- Banned UI copy (streaks, guilt) is CI-enforced — see `.github/workflows/budgets.yml`.
- No analytics SDK with default-on behavioral tracking.
