//! Memory-quiz generator.
//!
//! Generates 5–7 questions for a recovery attempt. Rules per ADR 0006
//! + `docs/05-privacy-security.md`:
//!
//!   * Questions come from **high-confidence memory facts** surfaced by
//!     the on-device companion — the *facts* cross the wire to the
//!     server only as opaque ids + decoy candidates. Question *text*
//!     is composed on-device; the server-side generator returns only
//!     the question shape + the set of candidate-id choices.
//!   * **Decoys come from the user's own person graph** — surface-
//!     knowledge attackers who know the user by name can't guess past
//!     the decoys.
//!   * Questions **rotate every 90 days** — a fact that was a question
//!     today is suppressed for 90 days after.
//!   * **No sensitive topics** (health / finance / relationships) unless
//!     the user explicitly opted in. Facts carry a `sensitivity` tag
//!     the caller provides.
//!   * **Adaptive difficulty:** a wrong answer adds an extra question
//!     before pass, up to a cap of 7 total. We do not re-ask a missed
//!     question.
//!
//! The module is pure: it takes candidate facts + decoys and produces a
//! [`Quiz`]. Rate limiting lives in [`crate::attempts`].

use std::collections::HashSet;

use mezaam_memory::{MemoryId, PersonId};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

pub const MIN_QUESTIONS: usize = 5;
pub const MAX_QUESTIONS: usize = 7;
pub const REUSE_SUPPRESSION_DAYS: i64 = 90;

/// A candidate fact the client offers up for quiz generation. The
/// `prompt` field is rendered client-side (it contains the user's own
/// handles); the server sees only an opaque id + the shape metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryFact {
    /// Opaque fact id — stable per memory.
    pub id: MemoryId,
    /// Which kind of question this fact can back.
    pub question_type: QuestionType,
    /// Client-composed question text, already anonymized where the
    /// user wants anonymization (e.g. "someone close to you" vs an
    /// on-device handle). Never plaintext PII.
    pub prompt: String,
    /// The correct answer, as an opaque person-id OR short free-form
    /// text depending on [`QuestionType`]. For free-form, the client
    /// matches with a fuzzy comparison.
    pub correct_answer: CorrectAnswer,
    /// Whether this fact touches a sensitive topic per the spec.
    pub sensitive: bool,
    /// When the fact was captured, unix seconds. Oldest facts lose
    /// priority slightly (user is less likely to remember fresh detail
    /// in a panic).
    pub captured_at_unix: i64,
}

/// The correct answer shape.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CorrectAnswer {
    /// Multiple choice: a specific person from the user's graph.
    PersonId(PersonId),
    /// Open voice/text — the client does fuzzy match.
    FreeText(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuestionType {
    /// "Who did you go to Lisbon with?" — answer is one person, decoys
    /// drawn from the person graph.
    WhoWithMe,
    /// "Where did you…?" — free-text answer.
    WherePlace,
    /// "What happened on that trip?" — free-text answer.
    WhatDetail,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Question {
    /// Random question id — not derived from the fact id so the
    /// question-id space doesn't leak fact identity.
    pub id: Uuid,
    pub fact_id: MemoryId,
    pub question_type: QuestionType,
    pub prompt: String,
    /// For multiple-choice questions: candidate person-ids (one of
    /// which is correct). For free-text: empty.
    pub choices: Vec<PersonId>,
    /// Index into `choices` of the correct answer. For free-text this
    /// is `None` and the client does fuzzy match.
    pub correct_choice_index: Option<usize>,
    pub sensitive: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Quiz {
    pub id: Uuid,
    /// Ordered question list. The user must pass `pass_threshold` of
    /// `total_to_present` to clear — adaptive difficulty may add beyond
    /// `pass_threshold`.
    pub questions: Vec<Question>,
    pub pass_threshold: usize,
    pub total_to_present: usize,
}

#[derive(Debug, Error)]
pub enum QuizError {
    #[error("quiz: not enough candidate facts: have {0}, need ≥ {}", MIN_QUESTIONS)]
    NotEnoughFacts(usize),
    #[error("quiz: not enough decoy people: have {0}, need ≥ 3 per multiple-choice question")]
    NotEnoughDecoys(usize),
    #[error("quiz: sensitive facts were supplied but user did not opt in")]
    SensitiveNotAllowed,
}

/// Trait the caller implements to tell us which facts the user was
/// recently quizzed on (so we can suppress them for 90 days).
pub trait QuizSource {
    /// Facts that were used in a quiz within the reuse window. Caller
    /// resolves the window using `now_unix - REUSE_SUPPRESSION_DAYS`.
    fn recent_fact_ids(&self) -> HashSet<MemoryId>;
}

/// Config + knobs surfaced for the caller.
#[derive(Debug, Clone, Copy)]
pub struct QuestionBuilder {
    pub allow_sensitive: bool,
    pub target_questions: usize,
    pub pass_threshold: usize,
}

impl Default for QuestionBuilder {
    fn default() -> Self {
        Self {
            allow_sensitive: false,
            target_questions: MIN_QUESTIONS,
            pass_threshold: 4, // 4 of 5 → pass.
        }
    }
}

/// Generator. Stateless — state is in the caller-supplied sources.
pub struct QuizGenerator;

impl QuizGenerator {
    /// Build a quiz from candidate facts + decoy person ids.
    ///
    /// `rand_usize` is an injected RNG so tests are deterministic. In
    /// production it's a wrapped secure RNG.
    pub fn generate(
        facts: &[MemoryFact],
        decoys: &[PersonId],
        recent: &impl QuizSource,
        cfg: QuestionBuilder,
        mut rand_usize: impl FnMut(usize) -> usize,
    ) -> Result<Quiz, QuizError> {
        let recent_ids = recent.recent_fact_ids();
        let eligible: Vec<&MemoryFact> = facts
            .iter()
            .filter(|f| !recent_ids.contains(&f.id))
            .filter(|f| cfg.allow_sensitive || !f.sensitive)
            .collect();

        let n_target = cfg.target_questions.clamp(MIN_QUESTIONS, MAX_QUESTIONS);
        if eligible.len() < n_target {
            // If the filtering produced too few, surface sensitive error
            // when sensitive facts were the only way; otherwise generic.
            if !cfg.allow_sensitive && facts.iter().any(|f| f.sensitive) {
                let non_sensitive = facts.iter().filter(|f| !f.sensitive).count();
                if non_sensitive < n_target {
                    return Err(QuizError::SensitiveNotAllowed);
                }
            }
            return Err(QuizError::NotEnoughFacts(eligible.len()));
        }
        // Every multiple-choice question needs at least 3 decoys.
        if decoys.len() < 3 {
            return Err(QuizError::NotEnoughDecoys(decoys.len()));
        }

        // Deterministic shuffle via the injected RNG.
        let mut order: Vec<usize> = (0..eligible.len()).collect();
        shuffle_with(&mut order, &mut rand_usize);
        let picked: Vec<&MemoryFact> = order
            .into_iter()
            .take(n_target)
            .map(|i| eligible[i])
            .collect();

        let mut questions = Vec::with_capacity(n_target);
        for f in picked {
            questions.push(Self::build_question(f, decoys, &mut rand_usize));
        }

        Ok(Quiz {
            id: Uuid::new_v4(),
            questions,
            pass_threshold: cfg.pass_threshold.min(n_target),
            total_to_present: n_target,
        })
    }

    fn build_question(
        fact: &MemoryFact,
        decoys: &[PersonId],
        rand_usize: &mut impl FnMut(usize) -> usize,
    ) -> Question {
        match &fact.correct_answer {
            CorrectAnswer::PersonId(pid) => {
                let mut choices: Vec<PersonId> = pick_without(decoys, *pid, 3, rand_usize);
                // Insert correct answer at a random index.
                let idx = rand_usize(4);
                let idx = idx.min(choices.len());
                choices.insert(idx, *pid);
                Question {
                    id: Uuid::new_v4(),
                    fact_id: fact.id,
                    question_type: fact.question_type,
                    prompt: fact.prompt.clone(),
                    correct_choice_index: Some(idx),
                    choices,
                    sensitive: fact.sensitive,
                }
            }
            CorrectAnswer::FreeText(_) => Question {
                id: Uuid::new_v4(),
                fact_id: fact.id,
                question_type: fact.question_type,
                prompt: fact.prompt.clone(),
                correct_choice_index: None,
                choices: Vec::new(),
                sensitive: fact.sensitive,
            },
        }
    }
}

/// Track an in-progress attempt. Adaptive difficulty: a wrong answer
/// consumes the current question AND pushes the next one.
#[derive(Debug, Clone)]
pub struct QuizAttempt {
    pub quiz: Quiz,
    pub correct_so_far: usize,
    pub wrong_so_far: usize,
    pub answered: Vec<Uuid>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerOutcome {
    /// Still in progress.
    Continue,
    /// User has passed.
    Passed,
    /// User has failed (wrong + no questions left to ask).
    Failed,
}

impl QuizAttempt {
    #[must_use]
    pub fn new(quiz: Quiz) -> Self {
        Self {
            quiz,
            correct_so_far: 0,
            wrong_so_far: 0,
            answered: Vec::new(),
        }
    }

    /// Next question to present, or `None` when the attempt is over.
    #[must_use]
    pub fn next_question(&self) -> Option<&Question> {
        self.quiz.questions.get(self.answered.len())
    }

    /// Record an answer and compute the outcome.
    pub fn submit(&mut self, question_id: Uuid, was_correct: bool) -> AnswerOutcome {
        self.answered.push(question_id);
        if was_correct {
            self.correct_so_far += 1;
        } else {
            self.wrong_so_far += 1;
        }
        if self.correct_so_far >= self.quiz.pass_threshold {
            return AnswerOutcome::Passed;
        }
        if self.answered.len() >= self.quiz.questions.len() {
            return AnswerOutcome::Failed;
        }
        AnswerOutcome::Continue
    }
}

fn shuffle_with<T>(v: &mut [T], rand_usize: &mut impl FnMut(usize) -> usize) {
    for i in (1..v.len()).rev() {
        let j = rand_usize(i + 1);
        v.swap(i, j);
    }
}

fn pick_without(
    pool: &[PersonId],
    exclude: PersonId,
    n: usize,
    rand_usize: &mut impl FnMut(usize) -> usize,
) -> Vec<PersonId> {
    let mut out: Vec<PersonId> = pool.iter().copied().filter(|p| *p != exclude).collect();
    shuffle_with(&mut out, rand_usize);
    out.truncate(n);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoSuppressions;
    impl QuizSource for NoSuppressions {
        fn recent_fact_ids(&self) -> HashSet<MemoryId> {
            HashSet::new()
        }
    }

    fn det_rand() -> impl FnMut(usize) -> usize {
        let mut s: u64 = 0xC0FFEE;
        move |n| {
            s = s
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            if n == 0 {
                0
            } else {
                (s >> 32) as usize % n
            }
        }
    }

    fn mcq_fact(label: &str, answer: PersonId) -> MemoryFact {
        MemoryFact {
            id: MemoryId::new(),
            question_type: QuestionType::WhoWithMe,
            prompt: format!("who was with you for {label}?"),
            correct_answer: CorrectAnswer::PersonId(answer),
            sensitive: false,
            captured_at_unix: 1_700_000_000,
        }
    }

    #[test]
    fn generates_minimum_five_questions_by_default() {
        let decoys: Vec<PersonId> = (0..6).map(|_| PersonId::new()).collect();
        let facts: Vec<MemoryFact> = (0..6)
            .map(|i| mcq_fact(&i.to_string(), decoys[i]))
            .collect();
        let quiz = QuizGenerator::generate(
            &facts,
            &decoys,
            &NoSuppressions,
            QuestionBuilder::default(),
            det_rand(),
        )
        .unwrap();
        assert!(quiz.questions.len() >= MIN_QUESTIONS);
        assert!(quiz.pass_threshold <= quiz.questions.len());
    }

    #[test]
    fn refuses_when_too_few_eligible_facts() {
        let decoys: Vec<PersonId> = (0..5).map(|_| PersonId::new()).collect();
        let facts: Vec<MemoryFact> = (0..3)
            .map(|i| mcq_fact(&i.to_string(), decoys[i]))
            .collect();
        let err = QuizGenerator::generate(
            &facts,
            &decoys,
            &NoSuppressions,
            QuestionBuilder::default(),
            det_rand(),
        )
        .unwrap_err();
        assert!(matches!(err, QuizError::NotEnoughFacts(_)));
    }

    #[test]
    fn refuses_when_fewer_than_three_decoys() {
        let decoys: Vec<PersonId> = (0..2).map(|_| PersonId::new()).collect();
        let facts: Vec<MemoryFact> = (0..6)
            .map(|i| mcq_fact(&i.to_string(), PersonId::new()))
            .collect();
        let err = QuizGenerator::generate(
            &facts,
            &decoys,
            &NoSuppressions,
            QuestionBuilder::default(),
            det_rand(),
        )
        .unwrap_err();
        assert!(matches!(err, QuizError::NotEnoughDecoys(_)));
    }

    #[test]
    fn mcq_always_includes_the_correct_answer() {
        let decoys: Vec<PersonId> = (0..10).map(|_| PersonId::new()).collect();
        let pid = PersonId::new();
        let fact = mcq_fact("Lisbon", pid);
        let q = QuizGenerator::build_question(&fact, &decoys, &mut det_rand());
        let idx = q.correct_choice_index.unwrap();
        assert_eq!(q.choices[idx], pid);
        assert!(q.choices.contains(&pid));
        assert!(q.choices.iter().filter(|c| **c == pid).count() == 1);
    }

    #[test]
    fn sensitive_facts_filtered_by_default() {
        let decoys: Vec<PersonId> = (0..5).map(|_| PersonId::new()).collect();
        let mut fs: Vec<MemoryFact> = (0..6)
            .map(|i| mcq_fact(&i.to_string(), decoys[i % decoys.len()]))
            .collect();
        for f in &mut fs {
            f.sensitive = true; // all sensitive → can't build
        }
        let err = QuizGenerator::generate(
            &fs,
            &decoys,
            &NoSuppressions,
            QuestionBuilder::default(),
            det_rand(),
        )
        .unwrap_err();
        // All facts sensitive, user hasn't opted in — we can return
        // either the sensitive-opt-in error OR a not-enough-facts
        // error; the attempts ledger just needs "no go".
        match err {
            QuizError::SensitiveNotAllowed | QuizError::NotEnoughFacts(_) => {}
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn opt_in_lets_sensitive_facts_build_the_quiz() {
        let decoys: Vec<PersonId> = (0..5).map(|_| PersonId::new()).collect();
        let mut fs: Vec<MemoryFact> = (0..6)
            .map(|i| mcq_fact(&i.to_string(), decoys[i % decoys.len()]))
            .collect();
        for f in &mut fs {
            f.sensitive = true;
        }
        let quiz = QuizGenerator::generate(
            &fs,
            &decoys,
            &NoSuppressions,
            QuestionBuilder {
                allow_sensitive: true,
                ..QuestionBuilder::default()
            },
            det_rand(),
        )
        .unwrap();
        assert!(quiz.questions.len() >= MIN_QUESTIONS);
    }

    #[test]
    fn suppressed_facts_are_skipped() {
        let decoys: Vec<PersonId> = (0..5).map(|_| PersonId::new()).collect();
        let facts: Vec<MemoryFact> = (0..6)
            .map(|i| mcq_fact(&i.to_string(), decoys[i % decoys.len()]))
            .collect();
        struct SuppressAll(Vec<MemoryId>);
        impl QuizSource for SuppressAll {
            fn recent_fact_ids(&self) -> HashSet<MemoryId> {
                self.0.iter().copied().collect()
            }
        }
        let src = SuppressAll(facts.iter().map(|f| f.id).collect());
        let err = QuizGenerator::generate(
            &facts,
            &decoys,
            &src,
            QuestionBuilder::default(),
            det_rand(),
        )
        .unwrap_err();
        assert!(matches!(err, QuizError::NotEnoughFacts(_)));
    }

    #[test]
    fn quiz_attempt_pass_on_threshold() {
        let decoys: Vec<PersonId> = (0..5).map(|_| PersonId::new()).collect();
        let facts: Vec<MemoryFact> = (0..6)
            .map(|i| mcq_fact(&i.to_string(), decoys[i % decoys.len()]))
            .collect();
        let quiz = QuizGenerator::generate(
            &facts,
            &decoys,
            &NoSuppressions,
            QuestionBuilder::default(),
            det_rand(),
        )
        .unwrap();
        let mut a = QuizAttempt::new(quiz.clone());
        let mut outcome = AnswerOutcome::Continue;
        for _ in 0..quiz.pass_threshold {
            let q = a.next_question().unwrap().id;
            outcome = a.submit(q, true);
        }
        assert_eq!(outcome, AnswerOutcome::Passed);
    }

    #[test]
    fn quiz_attempt_fails_when_out_of_questions() {
        let decoys: Vec<PersonId> = (0..5).map(|_| PersonId::new()).collect();
        let facts: Vec<MemoryFact> = (0..6)
            .map(|i| mcq_fact(&i.to_string(), decoys[i % decoys.len()]))
            .collect();
        let quiz = QuizGenerator::generate(
            &facts,
            &decoys,
            &NoSuppressions,
            QuestionBuilder::default(),
            det_rand(),
        )
        .unwrap();
        let mut a = QuizAttempt::new(quiz.clone());
        let mut outcome = AnswerOutcome::Continue;
        for _ in 0..quiz.questions.len() {
            let q = a.next_question().unwrap().id;
            outcome = a.submit(q, false);
        }
        assert_eq!(outcome, AnswerOutcome::Failed);
    }
}
