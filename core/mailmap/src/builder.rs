//! Incremental builder that constructs or updates a [`MailMemoryMap`] from
//! raw thread and contact signals.
//!
//! The builder is called by the gateway's `/v1/mailmap/refresh` handler
//! and by the Venmail worker after each new-mail event. It does NOT call
//! any LLM — it is pure signal aggregation. The LLM reasoning happens in
//! `core/proactive` which *consumes* the rendered MMM.
//!
//! ## Update semantics
//!
//! `build()` produces a fresh MMM from a full snapshot of signals.
//! In production the Postgres layer provides these snapshots; for tests and
//! the first-boot case, callers construct `BuildInput` directly.
//!
//! For incremental updates, callers load the current JSONB from Postgres,
//! deserialize it, apply delta patches (add/remove threads, update contact
//! states), then serialize back. The delta-patch helpers live here.

use crate::types::{
    AccountId, ContactState, FollowUpNeeded, InboxCareerSignal, InboxHealth, MailMemoryMap,
    PendingThread, Urgency,
};
use mezaam_proto::UserId;

/// Raw input signals required to build a fresh MMM.
///
/// All text fields are already-redacted summaries from the Venmail worker.
pub struct BuildInput {
    pub user_id: UserId,
    pub account_id: AccountId,
    pub account_label: String,
    pub threads: Vec<ThreadInput>,
    pub contacts: Vec<ContactInput>,
    pub career_signals: Vec<CareerSignalInput>,
    pub now_unix: i64,
}

/// One email thread's signals.
pub struct ThreadInput {
    pub thread_id: String,
    pub subject_summary: String,
    pub from_domain: String,
    pub counterparty_label: Option<String>,
    /// None if the user never replied; the timestamp of the last outgoing msg.
    pub last_user_reply_unix: Option<i64>,
    /// Unix seconds of the most recent inbound message (0 if user initiated).
    pub last_inbound_unix: i64,
    /// Unix seconds of the most recent outbound message (0 if no outbound).
    pub last_outbound_unix: i64,
}

/// One contact relationship's signals.
pub struct ContactInput {
    pub contact_id: String,
    pub label: String,
    /// Days since any email exchange.
    pub days_since_last_contact: u32,
    /// Median inter-contact gap from history. None if < 3 exchanges.
    pub cadence_days: Option<u32>,
    /// Most recent thread topic involving this contact.
    pub last_topic: Option<String>,
}

/// One career signal from the career_event table.
pub struct CareerSignalInput {
    pub kind_label: String,
    pub title: String,
    pub occurred_at_unix: i64,
}

/// Build a fresh MMM from a complete snapshot of input signals.
pub fn build(input: &BuildInput) -> MailMemoryMap {
    let mut pending_replies = Vec::new();
    let mut follow_ups = Vec::new();

    for t in &input.threads {
        let secs_since_inbound = input.now_unix - t.last_inbound_unix;
        let secs_since_outbound = input.now_unix - t.last_outbound_unix;

        // Pending reply: most recent message is inbound and user hasn't replied.
        if t.last_inbound_unix > 0
            && (t.last_user_reply_unix.is_none()
                || t.last_inbound_unix > t.last_user_reply_unix.unwrap_or(0))
        {
            let days = (secs_since_inbound / 86_400).max(0) as u32;
            pending_replies.push(PendingThread {
                thread_id: t.thread_id.clone(),
                subject_summary: t.subject_summary.clone(),
                from_domain: t.from_domain.clone(),
                counterparty_label: t.counterparty_label.clone(),
                days_waiting: days,
                urgency: Urgency::from_days_waiting(days),
            });
        }
        // Follow-up needed: user sent last, no reply in > 2 days.
        else if t.last_outbound_unix > 0 && t.last_inbound_unix == 0 {
            let days = (secs_since_outbound / 86_400).max(0) as u32;
            if days >= 2 {
                follow_ups.push(FollowUpNeeded {
                    thread_id: t.thread_id.clone(),
                    subject_summary: t.subject_summary.clone(),
                    from_domain: t.from_domain.clone(),
                    counterparty_label: t.counterparty_label.clone(),
                    days_since_sent: days,
                });
            }
        }
    }

    // Sort pending by urgency (highest first), then days_waiting.
    pending_replies.sort_by(|a, b| {
        b.urgency
            .cmp(&a.urgency)
            .then(b.days_waiting.cmp(&a.days_waiting))
    });
    // Sort follow-ups by days desc.
    follow_ups.sort_by(|a, b| b.days_since_sent.cmp(&a.days_since_sent));

    let mut warm_contacts = Vec::new();
    let mut cold_contacts = Vec::new();

    for c in &input.contacts {
        let is_overdue = c
            .cadence_days
            .map(|cadence| c.days_since_last_contact > cadence * 2)
            .unwrap_or(c.days_since_last_contact > 90);

        let state = ContactState {
            contact_id: c.contact_id.clone(),
            label: c.label.clone(),
            days_since_last_contact: c.days_since_last_contact,
            cadence_days: c.cadence_days,
            is_overdue,
            last_topic: c.last_topic.clone(),
        };

        if is_overdue || c.days_since_last_contact > 90 {
            cold_contacts.push(state);
        } else {
            warm_contacts.push(state);
        }
    }

    // Sort cold by days desc (most dormant first — highest reconnect value).
    cold_contacts.sort_by(|a, b| b.days_since_last_contact.cmp(&a.days_since_last_contact));

    let career_signals: Vec<_> = {
        let mut sigs: Vec<_> = input
            .career_signals
            .iter()
            .map(|s| {
                let days = ((input.now_unix - s.occurred_at_unix) / 86_400).max(0) as u32;
                InboxCareerSignal {
                    kind_label: s.kind_label.clone(),
                    title: s.title.clone(),
                    days_ago: days,
                }
            })
            .collect();
        sigs.sort_by_key(|s| s.days_ago);
        sigs.truncate(5);
        sigs
    };

    let health = InboxHealth {
        pending_reply_count: pending_replies.len() as u32,
        follow_up_count: follow_ups.len() as u32,
        cold_relationship_count: cold_contacts.len() as u32,
        reply_rate_pct: None, // Computed by Postgres aggregate; placeholder here.
    };

    MailMemoryMap {
        user_id: input.user_id,
        account_id: input.account_id,
        account_label: input.account_label.clone(),
        soul: None,
        pending_replies,
        follow_ups,
        warm_contacts,
        cold_contacts,
        career_signals,
        health,
        refreshed_at_unix: input.now_unix,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uid() -> UserId {
        UserId::new()
    }
    fn aid() -> AccountId {
        AccountId::new()
    }

    fn base_input(threads: Vec<ThreadInput>, contacts: Vec<ContactInput>) -> BuildInput {
        BuildInput {
            user_id: uid(),
            account_id: aid(),
            account_label: "work".into(),
            threads,
            contacts,
            career_signals: vec![],
            now_unix: 86_400 * 10, // day 10 epoch
        }
    }

    #[test]
    fn pending_reply_detected() {
        let input = base_input(
            vec![ThreadInput {
                thread_id: "t1".into(),
                subject_summary: "Job offer".into(),
                from_domain: "bigco.com".into(),
                counterparty_label: None,
                last_user_reply_unix: None,
                last_inbound_unix: 86_400 * 7, // 3 days ago
                last_outbound_unix: 0,
            }],
            vec![],
        );
        let map = build(&input);
        assert_eq!(map.pending_replies.len(), 1);
        assert_eq!(map.pending_replies[0].days_waiting, 3);
        assert_eq!(map.pending_replies[0].urgency, Urgency::Medium);
        assert!(map.follow_ups.is_empty());
    }

    #[test]
    fn follow_up_detected_after_two_days() {
        let input = base_input(
            vec![ThreadInput {
                thread_id: "t2".into(),
                subject_summary: "Proposal sent".into(),
                from_domain: "vc.com".into(),
                counterparty_label: None,
                last_user_reply_unix: None,
                last_inbound_unix: 0,
                last_outbound_unix: 86_400 * 5, // 5 days ago
            }],
            vec![],
        );
        let map = build(&input);
        assert!(map.pending_replies.is_empty());
        assert_eq!(map.follow_ups.len(), 1);
        assert_eq!(map.follow_ups[0].days_since_sent, 5);
    }

    #[test]
    fn no_follow_up_within_two_days() {
        let input = base_input(
            vec![ThreadInput {
                thread_id: "t3".into(),
                subject_summary: "Quick question".into(),
                from_domain: "friend.io".into(),
                counterparty_label: None,
                last_user_reply_unix: None,
                last_inbound_unix: 0,
                last_outbound_unix: 86_400 * 9, // 1 day ago
            }],
            vec![],
        );
        let map = build(&input);
        assert!(
            map.follow_ups.is_empty(),
            "no follow-up for < 2 day old thread"
        );
    }

    #[test]
    fn cold_contact_classified_when_overdue() {
        let input = base_input(
            vec![],
            vec![ContactInput {
                contact_id: "c1".into(),
                label: "mentor".into(),
                days_since_last_contact: 65,
                cadence_days: Some(30), // 2×cadence = 60; 65 > 60 → cold
                last_topic: None,
            }],
        );
        let map = build(&input);
        assert!(map.warm_contacts.is_empty());
        assert_eq!(map.cold_contacts.len(), 1);
        assert!(map.cold_contacts[0].is_overdue);
    }

    #[test]
    fn urgent_thread_sorts_first() {
        let now = 86_400 * 100;
        let input = BuildInput {
            user_id: uid(),
            account_id: aid(),
            account_label: "work".into(),
            threads: vec![
                ThreadInput {
                    thread_id: "low".into(),
                    subject_summary: "Low urgency".into(),
                    from_domain: "a.com".into(),
                    counterparty_label: None,
                    last_user_reply_unix: None,
                    last_inbound_unix: now - 86_400, // 1 day → Low
                    last_outbound_unix: 0,
                },
                ThreadInput {
                    thread_id: "critical".into(),
                    subject_summary: "Critical".into(),
                    from_domain: "b.com".into(),
                    counterparty_label: None,
                    last_user_reply_unix: None,
                    last_inbound_unix: now - 86_400 * 10, // 10 days → Critical
                    last_outbound_unix: 0,
                },
            ],
            contacts: vec![],
            career_signals: vec![],
            now_unix: now,
        };
        let map = build(&input);
        assert_eq!(map.pending_replies[0].thread_id, "critical");
    }
}
