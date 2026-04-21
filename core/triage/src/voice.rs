//! Voice digest: one short line summarising a triaged batch.
//!
//! The companion speaks this on a check-in. The line has to work both
//! read aloud by TTS ("*Two from Mira. One reply waiting from Ben.
//! Three bills. The rest is noise.*") and visually in a transcript.
//!
//! Rules this function follows:
//!   * Never read more than four beats. Beyond that nobody listens.
//!   * Name the top two people by [`display_name`]; everyone else is
//!     collapsed into their bucket count.
//!   * Never mention Noise unless it's the only thing in the inbox —
//!     we are *not* an anxiety machine.

use crate::bucket::{Bucket, Urgency, Verdict};

/// Produce a one-line spoken digest. Returns `None` if the slice is
/// empty — callers should say nothing rather than fabricate something
/// to narrate.
#[must_use]
pub fn voice_digest(verdicts: &[Verdict]) -> Option<String> {
    if verdicts.is_empty() {
        return None;
    }

    // Group by (bucket, person_id). Name-level granularity for
    // LovedOnes + Personal; bucket-level for the rest.
    let mut by_person: Vec<(String, usize, Urgency)> = Vec::new();
    let mut bucket_counts: [usize; 7] = [0; 7];
    let mut urgent_total = 0usize;

    for v in verdicts {
        bucket_counts[v.bucket.digest_rank() as usize] += 1;
        if matches!(v.urgency, Urgency::High) {
            urgent_total += 1;
        }
        if matches!(v.bucket, Bucket::LovedOnes | Bucket::Personal) {
            if let Some(name) = v.person_id.as_deref() {
                let existing = by_person.iter_mut().find(|(n, _, _)| n == name);
                if let Some(entry) = existing {
                    entry.1 += 1;
                    if matches!(v.urgency, Urgency::High) {
                        entry.2 = Urgency::High;
                    }
                } else {
                    by_person.push((name.to_string(), 1, v.urgency));
                }
            }
        }
    }

    // Sort people by (urgency desc, count desc) so the most pressing
    // person leads.
    by_person.sort_by(|a, b| match b.2.cmp(&a.2) {
        std::cmp::Ordering::Equal => b.1.cmp(&a.1),
        other => other,
    });
    by_person.truncate(2);

    let mut beats: Vec<String> = Vec::new();

    // Beat 1-2: the people.
    for (name, count, urgency) in &by_person {
        let noun = if *count == 1 { "note" } else { "notes" };
        match urgency {
            Urgency::High => beats.push(format!("{count} {noun} from {name} — urgent")),
            _ => beats.push(format!("{count} from {name}")),
        }
    }

    // Beat 3: Important + Commerce aggregates if any.
    let important = bucket_counts[Bucket::Important.digest_rank() as usize];
    let commerce = bucket_counts[Bucket::Commerce.digest_rank() as usize];
    if important + commerce > 0 {
        let mut parts = Vec::new();
        if important > 0 {
            parts.push(format!("{important} important"));
        }
        if commerce > 0 {
            parts.push(format!(
                "{commerce} {}",
                if commerce == 1 { "bill" } else { "bills" }
            ));
        }
        beats.push(parts.join(" and "));
    }

    // Beat 4: the catch-all noise summary, only if there's other stuff.
    let low_signal = bucket_counts[Bucket::Newsletter.digest_rank() as usize]
        + bucket_counts[Bucket::Promo.digest_rank() as usize]
        + bucket_counts[Bucket::Noise.digest_rank() as usize];
    let has_high_beats = !beats.is_empty();
    if low_signal > 0 {
        if has_high_beats {
            beats.push(format!(
                "and {low_signal} low-signal {}",
                if low_signal == 1 { "item" } else { "items" }
            ));
        } else {
            // Inbox is only low-signal mail — be terse.
            beats.push(format!(
                "{low_signal} low-signal {}",
                if low_signal == 1 { "item" } else { "items" }
            ));
        }
    }

    if beats.is_empty() {
        return None;
    }

    let mut line = beats.join(". ");
    if urgent_total > 0 && !line.to_lowercase().contains("urgent") {
        line.push_str(&format!(" ({urgent_total} urgent)"));
    }
    line.push('.');
    Some(line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bucket::{Bucket, Confidence, Urgency};

    fn v(bucket: Bucket, urgency: Urgency, person: Option<&str>) -> Verdict {
        Verdict {
            bucket,
            urgency,
            confidence: Confidence::High,
            reasoning: String::new(),
            person_id: person.map(str::to_string),
            suggested_reply: None,
        }
    }

    #[test]
    fn empty_batch_returns_none() {
        assert!(voice_digest(&[]).is_none());
    }

    #[test]
    fn loved_ones_lead_the_line() {
        let batch = vec![
            v(Bucket::LovedOnes, Urgency::Medium, Some("Mom")),
            v(Bucket::LovedOnes, Urgency::Medium, Some("Mom")),
            v(Bucket::Commerce, Urgency::Low, None),
        ];
        let s = voice_digest(&batch).unwrap();
        assert!(s.starts_with("2 from Mom"));
        assert!(s.contains("1 bill"));
    }

    #[test]
    fn urgent_beats_volume() {
        let batch = vec![
            v(Bucket::LovedOnes, Urgency::Medium, Some("Alex")),
            v(Bucket::LovedOnes, Urgency::Medium, Some("Alex")),
            v(Bucket::LovedOnes, Urgency::High, Some("Ben")),
        ];
        let s = voice_digest(&batch).unwrap();
        assert!(s.contains("Ben"));
        assert!(s.to_lowercase().contains("urgent"));
    }

    #[test]
    fn noise_only_inbox_stays_terse() {
        let batch = vec![v(Bucket::Noise, Urgency::Low, None); 5];
        let s = voice_digest(&batch).unwrap();
        assert!(s.contains("low-signal"));
        assert!(!s.starts_with("and"));
    }
}
