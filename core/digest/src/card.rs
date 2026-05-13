//! The `Card` type and its intents.

use serde::{Deserialize, Serialize};

/// One card in a digest. Everything the UI needs to render, speak, and
/// act on the item lives here — the Flutter client can render offline
/// from a cached digest without hitting the gateway again.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Card {
    /// Stable per-card identifier — used as the animation key and for
    /// dismiss tracking across app restarts.
    pub id: String,
    pub kind: CardKind,
    /// Headline (≤ 60 chars). Speakable on its own. Displayed large.
    pub headline: String,
    /// Body paragraph (≤ 280 chars). The one-paragraph version.
    pub body: String,
    /// What TTS says when the audio-first mode plays this card.
    /// Usually a conversational variant of `body`.
    pub spoken_line: String,
    /// Action the UI can dispatch if the user swipes "do it".
    pub intent: CardIntent,
    /// An emotional hint for Meza's character mood while this card is
    /// on-screen. Uses the same numeric IDs as
    /// [`meza_character::MezaMood`] in the Flutter client.
    pub mood: u8,
}

/// Rendered category — drives the card's visual accent + icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardKind {
    LovedOnes,
    Reply,
    Important,
    Bill,
    Newsletter,
    PeopleGap,
    GrowthNudge,
}

/// What a card's primary action resolves to. The client routes these
/// to the matching screen or draft flow.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CardIntent {
    OpenThread {
        thread_id: String,
    },
    DraftReply {
        thread_id: String,
        suggested: Option<String>,
    },
    NudgePerson {
        person_id: String,
        suggested: Option<String>,
    },
    OpenGrowthEvent {
        event_id: String,
    },
    Dismiss,
}

/// The full digest payload. `spoken_intro` is the single-line summary
/// Meza reads before flipping through cards ("Good morning. Three
/// things from overnight.").
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Digest {
    pub generated_at_unix: i64,
    pub spoken_intro: String,
    pub cards: Vec<Card>,
}
