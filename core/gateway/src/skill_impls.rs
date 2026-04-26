//! Concrete skill implementations wired into the gateway at boot.
//!
//! These live here rather than in the `mezaam-skills` crate because
//! they reuse the gateway's existing clients (outreach, opportunities
//! catalog, Gmail pipeline). Each module exports a constructor the app
//! boot code feeds into the [`SkillRegistry`].

use std::sync::Arc;

use async_trait::async_trait;
use mezaam_opportunities::DiscoverRunner;
use mezaam_outreach::{MessageDeliverer, WhatsAppCloudDeliverer};
use mezaam_memory::PersonId;
use mezaam_proto::UserId;
use uuid::Uuid;
use mezaam_skills::{
    ConsentTier, Skill, SkillCtx, SkillError, SkillManifest, SkillOutput, SkillResult, TaskRequest,
};
use std::time::Duration;
use mezaam_store::{
    OpportunityCatalog, OpportunityStateStore as _, SqliteOpportunityCatalog,
    SqliteOpportunityStateStore,
};
use serde::Deserialize;
use serde_json::{json, Value};

// ── whatsapp.send_dm ─────────────────────────────────────────────────────────

pub struct WhatsAppSendDm {
    deliverer: Arc<dyn MessageDeliverer>,
}

impl WhatsAppSendDm {
    pub fn new(deliverer: Arc<dyn MessageDeliverer>) -> Self {
        Self { deliverer }
    }

    pub fn from_env() -> Self {
        let wa = WhatsAppCloudDeliverer::from_env();
        let del: Arc<dyn MessageDeliverer> = Arc::new(wa);
        Self::new(del)
    }
}

#[derive(Debug, Deserialize)]
struct WhatsAppInput {
    /// Person id from the tenant's contact map. The WhatsApp deliverer
    /// resolves the phone number internally — the gateway never sees it.
    person_id: String,
    body: String,
}

#[async_trait]
impl Skill for WhatsAppSendDm {
    fn manifest(&self) -> SkillManifest {
        SkillManifest {
            id: "whatsapp.send_dm".into(),
            label: "Send WhatsApp message".into(),
            description: "Send a WhatsApp DM through the Cloud API deliverer.".into(),
            consent_tier: ConsentTier::ApproveEach,
            input_schema: json!({
                "type": "object",
                "required": ["person_id", "body"],
                "properties": {
                    "person_id": { "type": "string" },
                    "body":      { "type": "string" }
                }
            }),
            est_seconds: 8,
            side_effects: vec!["send_message".into(), "network_fetch".into()],
        }
    }

    async fn execute(&self, ctx: &SkillCtx, input: Value) -> SkillResult<SkillOutput> {
        let parsed: WhatsAppInput = serde_json::from_value(input)
            .map_err(|e| SkillError::InvalidInput(e.to_string()))?;

        let user_id = UserId(
            Uuid::parse_str(&ctx.user_id)
                .map_err(|e| SkillError::Internal(format!("user id: {e}")))?,
        );
        let person_id = PersonId(
            Uuid::parse_str(&parsed.person_id)
                .map_err(|e| SkillError::InvalidInput(format!("person_id: {e}")))?,
        );

        self.deliverer
            .send(user_id, person_id, &parsed.body)
            .await
            .map_err(|e| SkillError::Upstream(e.to_string()))?;

        Ok(SkillOutput::new(json!({
            "person_id": parsed.person_id,
            "status":    "delivered"
        }))
        .with_spoken("Message sent.".to_owned()))
    }
}

// ── opportunity.discover ─────────────────────────────────────────────────────

pub struct OpportunityDiscover;

#[async_trait]
impl Skill for OpportunityDiscover {
    fn manifest(&self) -> SkillManifest {
        SkillManifest {
            id: "opportunity.discover".into(),
            label: "Discover opportunities".into(),
            description:
                "Fetch fresh jobs, grants, competitions, and events from public sources and write them to the shared catalog.".into(),
            consent_tier: ConsentTier::Passive,
            input_schema: json!({ "type": "object" }),
            est_seconds: 60,
            side_effects: vec!["network_fetch".into(), "write_catalog".into()],
        }
    }

    async fn execute(&self, ctx: &SkillCtx, _input: Value) -> SkillResult<SkillOutput> {
        let catalog: Arc<dyn OpportunityCatalog> = Arc::new(
            SqliteOpportunityCatalog::new(ctx.store.master().clone()),
        );
        let runner = DiscoverRunner::new(catalog).with_defaults();
        let reports = runner.run().await;

        let total_written: usize = reports.iter().map(|r| r.written).sum();
        let total_fetched: usize = reports.iter().map(|r| r.fetched).sum();

        let spoken = format!(
            "Pulled {total_fetched} opportunities, added {total_written} fresh ones."
        );
        Ok(SkillOutput::new(json!({
            "fetched": total_fetched,
            "written": total_written,
            "sources": reports,
        }))
        .with_spoken(spoken))
    }
}

// ── opportunity.apply_assist ─────────────────────────────────────────────────

pub struct OpportunityApplyAssist;

#[derive(Debug, Deserialize)]
struct ApplyAssistInput {
    opportunity_id: String,
    /// Optional free-text "about me" blob the user supplied (pasted
    /// resume bullets, preferred voice, highlights to hit).
    #[serde(default)]
    about_me: String,
}

#[async_trait]
impl Skill for OpportunityApplyAssist {
    fn manifest(&self) -> SkillManifest {
        SkillManifest {
            id: "opportunity.apply_assist".into(),
            label: "Assist with applying".into(),
            description:
                "Generate a tailored cover letter + resume summary for one opportunity, save the pairing, and return the apply URL.".into(),
            consent_tier: ConsentTier::Confirm,
            input_schema: json!({
                "type": "object",
                "required": ["opportunity_id"],
                "properties": {
                    "opportunity_id": { "type": "string" },
                    "about_me":       { "type": "string" }
                }
            }),
            est_seconds: 30,
            side_effects: vec!["llm_call".into(), "write_tenant".into()],
        }
    }

    async fn execute(&self, ctx: &SkillCtx, input: Value) -> SkillResult<SkillOutput> {
        let parsed: ApplyAssistInput = serde_json::from_value(input)
            .map_err(|e| SkillError::InvalidInput(e.to_string()))?;

        let catalog = SqliteOpportunityCatalog::new(ctx.store.master().clone());
        let opp = catalog
            .get(&parsed.opportunity_id)
            .await?
            .ok_or_else(|| SkillError::InvalidInput(format!(
                "unknown opportunity: {}", parsed.opportunity_id
            )))?;

        let (cover, summary) = match &ctx.llm {
            Some(llm) => {
                let prompt = build_prompt(&opp, &parsed.about_me);
                let reply = llm
                    .complete(&prompt)
                    .await
                    .map_err(|e| SkillError::Upstream(e))?;
                split_cover_summary(&reply)
            }
            None => (
                fallback_cover(&opp),
                "Tailored cover letter will improve once Groq is configured.".to_owned(),
            ),
        };

        let tenant = ctx.store.tenant(&ctx.user_id).await?;
        let state = SqliteOpportunityStateStore::new(tenant.pool);
        state
            .link_apply_assist(&opp.id, &ctx.job_id)
            .await?;

        Ok(SkillOutput::new(json!({
            "opportunity_id": opp.id,
            "apply_url":      opp.apply_url,
            "cover_letter":   cover,
            "resume_summary": summary,
        }))
        .with_spoken(format!("I drafted a cover letter for {}.", opp.title)))
    }
}

fn build_prompt(opp: &mezaam_store::Opportunity, about_me: &str) -> String {
    format!(
        "Write a concise (≤220 words) cover letter + a 3-bullet resume summary for this \
         opportunity. Return the cover letter first, then `---SUMMARY---` on its own \
         line, then the 3 bullets (each starting with '• ').\n\n\
         OPPORTUNITY\n\
         Title: {title}\n\
         Organization: {org}\n\
         Location: {loc}\n\
         Description: {desc}\n\n\
         ABOUT THE CANDIDATE\n{about}",
        title = opp.title,
        org = opp.organization,
        loc = opp.location,
        desc = if opp.summary.is_empty() { "(not provided)" } else { opp.summary.as_str() },
        about = if about_me.trim().is_empty() {
            "(candidate provided no extra context; keep the letter warm and general)"
        } else {
            about_me
        },
    )
}

fn split_cover_summary(reply: &str) -> (String, String) {
    if let Some((cover, summary)) = reply.split_once("---SUMMARY---") {
        (cover.trim().to_owned(), summary.trim().to_owned())
    } else {
        (reply.trim().to_owned(), String::new())
    }
}

fn fallback_cover(opp: &mezaam_store::Opportunity) -> String {
    format!(
        "Dear {org} team,\n\n\
         I'm excited to apply for {title}. I've been following the work at {org} and \
         believe my background is a strong fit.\n\n\
         I'd love to share more. Thank you for considering my application.\n",
        org = if opp.organization.is_empty() { "hiring" } else { opp.organization.as_str() },
        title = opp.title,
    )
}

// ── browser.run_task ─────────────────────────────────────────────────────────
// Generic bridge to Browser Use Cloud. Takes a free-form `task` and
// (optionally) a `url` + `secrets` object + structured `output_schema`.
// Intended for ad-hoc agent work Meza decides on the fly.

pub struct BrowserRunTask;

#[derive(Debug, Deserialize)]
struct BrowserRunInput {
    task: String,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    secrets: Option<Value>,
    #[serde(default)]
    output_schema: Option<Value>,
    /// Max wait in seconds before returning a timeout error. Default 10 min.
    #[serde(default = "default_browser_wait")]
    wait_seconds: u64,
}

fn default_browser_wait() -> u64 {
    600
}

#[async_trait]
impl Skill for BrowserRunTask {
    fn manifest(&self) -> SkillManifest {
        SkillManifest {
            id: "browser.run_task".into(),
            label: "Run browser task".into(),
            description:
                "Drive a real Chromium browser via Browser Use Cloud to perform a task: scrape, log in, fill forms, export data."
                    .into(),
            consent_tier: ConsentTier::Confirm,
            input_schema: json!({
                "type": "object",
                "required": ["task"],
                "properties": {
                    "task":          { "type": "string" },
                    "url":           { "type": "string" },
                    "secrets":       { "type": "object" },
                    "output_schema": { "type": "object" },
                    "wait_seconds":  { "type": "integer", "minimum": 30, "maximum": 1800 }
                }
            }),
            est_seconds: 180,
            side_effects: vec![
                "network_fetch".into(),
                "browser_automation".into(),
                "remote_spend".into(),
            ],
        }
    }

    async fn execute(&self, ctx: &SkillCtx, input: Value) -> SkillResult<SkillOutput> {
        let parsed: BrowserRunInput = serde_json::from_value(input)
            .map_err(|e| SkillError::InvalidInput(e.to_string()))?;
        let bu = ctx
            .browser
            .clone()
            .ok_or_else(|| SkillError::Internal("BROWSER_USE_API_KEY not set".into()))?;

        let mut req = TaskRequest::new(parsed.task);
        if let Some(u) = parsed.url {
            req = req.with_url(u);
        }
        if let Some(s) = parsed.secrets {
            req = req.with_secrets(s);
        }
        if let Some(schema) = parsed.output_schema {
            req = req.with_structured_output(schema);
        }

        let state = bu
            .run_and_wait(req, Duration::from_secs(parsed.wait_seconds))
            .await
            .map_err(|e| SkillError::Upstream(e.to_string()))?;

        if state.is_success == Some(false) {
            return Err(SkillError::Upstream(format!(
                "browser task {} ended without success: {:?}",
                state.id, state.judgement
            )));
        }

        Ok(SkillOutput::new(json!({
            "task_id":      state.id,
            "status":       state.status,
            "is_success":   state.is_success,
            "output":       state.output,
            "output_files": state.output_files,
            "cost":         state.cost,
        }))
        .with_spoken("Browser task finished.".to_owned()))
    }
}

// ── opportunity.auto_apply ──────────────────────────────────────────────────
// End-to-end: pull the opportunity, generate cover letter via LLM,
// then drive Browser Use to visit the apply URL and fill the form.
// Any field the agent reports as "missing" ends up in the `questions`
// list — the client surfaces them via the quiz flow before the
// follow-up run completes the submission.

pub struct OpportunityAutoApply;

#[derive(Debug, Deserialize)]
struct AutoApplyInput {
    opportunity_id: String,
    #[serde(default)]
    profile: Value,
    #[serde(default)]
    prefilled_answers: Value,
    /// When true, the agent will submit after filling. When false, it
    /// stops at the confirm step and returns a `review_required` result.
    #[serde(default)]
    submit: bool,
}

#[async_trait]
impl Skill for OpportunityAutoApply {
    fn manifest(&self) -> SkillManifest {
        SkillManifest {
            id: "opportunity.auto_apply".into(),
            label: "Auto-apply to opportunity".into(),
            description:
                "Open the opportunity's apply URL in a real browser, fill every visible form field from the user profile, export unknown fields as follow-up questions, and optionally submit."
                    .into(),
            consent_tier: ConsentTier::ApproveEach,
            input_schema: json!({
                "type": "object",
                "required": ["opportunity_id"],
                "properties": {
                    "opportunity_id":    { "type": "string" },
                    "profile":           { "type": "object" },
                    "prefilled_answers": { "type": "object" },
                    "submit":            { "type": "boolean" }
                }
            }),
            est_seconds: 300,
            side_effects: vec![
                "network_fetch".into(),
                "browser_automation".into(),
                "write_tenant".into(),
            ],
        }
    }

    async fn execute(&self, ctx: &SkillCtx, input: Value) -> SkillResult<SkillOutput> {
        let parsed: AutoApplyInput = serde_json::from_value(input)
            .map_err(|e| SkillError::InvalidInput(e.to_string()))?;
        let bu = ctx
            .browser
            .clone()
            .ok_or_else(|| SkillError::Internal("BROWSER_USE_API_KEY not set".into()))?;

        let catalog = SqliteOpportunityCatalog::new(ctx.store.master().clone());
        let opp = catalog
            .get(&parsed.opportunity_id)
            .await?
            .ok_or_else(|| {
                SkillError::InvalidInput(format!(
                    "unknown opportunity: {}",
                    parsed.opportunity_id
                ))
            })?;

        // Memory-map enrichment: mine the user's own sent mail for
        // signals the agent can feed into the application form
        // (bio-ish snippets, past projects, previous job titles). We
        // union these into the caller-supplied `profile`; caller wins
        // on key collisions so explicit values always override.
        let enriched_profile = enrich_profile_from_memory(ctx, &parsed.profile).await;

        // Generate cover letter if LLM available; otherwise fallback.
        let cover = match &ctx.llm {
            Some(llm) => {
                let about = enriched_profile
                    .get("about_me")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                llm.complete(&build_prompt(&opp, &about))
                    .await
                    .map(|r| split_cover_summary(&r).0)
                    .unwrap_or_else(|_| fallback_cover(&opp))
            }
            None => fallback_cover(&opp),
        };

        // Task instructions tell the agent exactly what to do and what
        // structure to return so we get machine-usable output.
        let task = format!(
            "Open the apply URL and fill the job application form for \
             \"{title}\" at \"{org}\".\n\
             Steps:\n\
             1. Read every visible form field on the application page(s).\n\
             2. Fill each field using values from the PROFILE JSON or \
                PREFILLED_ANSWERS JSON.\n\
             3. Paste the COVER_LETTER into the cover-letter / about-you / \
                motivation field if present.\n\
             4. For any required field that has NO value in PROFILE or \
                PREFILLED_ANSWERS, do NOT guess — record the field in \
                `open_questions` with {{label, name, type, options}}.\n\
             5. If `submit` is true and there are zero open_questions, \
                click the submit / apply button. Otherwise stop before \
                submission.\n\
             6. Screenshot the final form state.\n\n\
             submit = {submit}\n\n\
             COVER_LETTER:\n{cover}",
            title = opp.title,
            org = opp.organization,
            submit = parsed.submit,
            cover = cover,
        );

        let schema = json!({
            "type": "object",
            "required": ["status", "open_questions"],
            "properties": {
                "status":         { "type": "string",
                    "enum": ["submitted", "review_required", "questions_pending", "failed"] },
                "apply_url":      { "type": "string" },
                "open_questions": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "label":   { "type": "string" },
                            "name":    { "type": "string" },
                            "type":    { "type": "string" },
                            "options": { "type": "array", "items": { "type": "string" } }
                        }
                    }
                },
                "confirmation_message": { "type": "string" },
                "failure_reason":       { "type": "string" }
            }
        });

        let req = TaskRequest::new(task)
            .with_url(opp.apply_url.clone())
            .with_structured_output(schema)
            .with_secrets(json!({
                "PROFILE":           enriched_profile,
                "PREFILLED_ANSWERS": parsed.prefilled_answers,
            }));

        let state = bu
            .run_and_wait(req, Duration::from_secs(900))
            .await
            .map_err(|e| SkillError::Upstream(e.to_string()))?;

        // Link the tenant's opportunity_user_state to this job so the UI
        // can show "we're applying" and jump back to the result.
        let tenant = ctx.store.tenant(&ctx.user_id).await?;
        let sstore = SqliteOpportunityStateStore::new(tenant.pool.clone());
        sstore.link_apply_assist(&opp.id, &ctx.job_id).await?;
        let result_status = state
            .output
            .as_ref()
            .and_then(|v| v.get("status"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if result_status == "submitted" {
            sstore.set_status(&opp.id, "applied").await?;
        }

        // If the browser agent reported open questions, auto-enqueue a
        // `quiz.ask` job so the client can surface them and we can
        // re-run auto_apply with the answers merged in.
        let open_questions = state
            .output
            .as_ref()
            .and_then(|v| v.get("open_questions"))
            .cloned()
            .unwrap_or(Value::Null);
        let mut quiz_job_id: Option<String> = None;
        if let Value::Array(ref arr) = open_questions {
            if !arr.is_empty() {
                let quiz_input = json!({
                    "context": format!("{} @ {}", opp.title, opp.organization),
                    "channel": "ui",
                    "questions": arr,
                    "parent_job_id": ctx.job_id,
                    "opportunity_id": opp.id,
                });
                use mezaam_store::SkillJobStore as _;
                let js = mezaam_store::SqliteSkillJobStore::new(tenant.pool);
                if let Ok(q) = js
                    .enqueue(mezaam_store::SkillJobInsert {
                        skill_id: "quiz.ask".into(),
                        input_json: serde_json::to_string(&quiz_input)
                            .unwrap_or_else(|_| "{}".into()),
                        consent_tier: "confirm".into(),
                        run_after_unix: mezaam_store::now_unix(),
                        max_attempts: 1,
                        initial_status: Some(mezaam_store::SkillJobStatus::AwaitingConsent),
                    })
                    .await
                {
                    quiz_job_id = Some(q.id);
                }
            }
        }

        let spoken = match state.output.as_ref()
            .and_then(|v| v.get("status")).and_then(Value::as_str)
        {
            Some("submitted") => format!("Submitted application for {}.", opp.title),
            Some("review_required") => "Filled the form. Waiting for you to confirm before I submit.".into(),
            Some("questions_pending") => "I filled what I could. Need a couple of answers from you.".into(),
            _ => "Applied what I could. Check the result.".into(),
        };

        Ok(SkillOutput::new(json!({
            "opportunity_id": opp.id,
            "apply_url":      opp.apply_url,
            "task_id":        state.id,
            "result":         state.output,
            "output_files":   state.output_files,
            "cost":           state.cost,
            "quiz_job_id":    quiz_job_id,
        }))
        .with_spoken(spoken))
    }
}

/// Best-effort tenant memory-map lookup. Pulls recent sent-mail
/// subjects + previews to stitch a coarse "about_me" blob when the
/// caller didn't supply one, plus harvests any email/phone/location
/// signals visible in recent mail that the apply form might ask for.
/// Caller-supplied keys always win on collision.
async fn enrich_profile_from_memory(ctx: &SkillCtx, caller: &Value) -> Value {
    let base = caller.as_object().cloned().unwrap_or_default();
    let tenant = match ctx.store.tenant(&ctx.user_id).await {
        Ok(t) => t,
        Err(_) => return Value::Object(base),
    };

    // Last 10 sent messages — surfaces topics the user writes about.
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        r"SELECT subject, body_preview, from_address
          FROM message_envelope
          WHERE is_outbound = 1
          ORDER BY sent_at_unix DESC
          LIMIT 10",
    )
    .fetch_all(&tenant.pool)
    .await
    .unwrap_or_default();

    let mut lines: Vec<String> = Vec::with_capacity(rows.len());
    let mut from_email: Option<String> = None;
    for (subject, preview, from) in rows {
        if from_email.is_none() && !from.is_empty() {
            from_email = Some(from);
        }
        if !subject.is_empty() || !preview.is_empty() {
            lines.push(format!("- {subject}: {preview}"));
        }
    }

    let mut merged = base.clone();
    if !merged.contains_key("about_me") && !lines.is_empty() {
        let blob = format!(
            "Recent communications by the user (last 10 outbound threads, most recent first):\n{}",
            lines.join("\n")
        );
        merged.insert("about_me".into(), Value::String(blob));
    }
    if !merged.contains_key("email") {
        if let Some(e) = from_email {
            merged.insert("email".into(), Value::String(e));
        }
    }
    Value::Object(merged)
}

// ── quiz.ask ────────────────────────────────────────────────────────────────
// Collects answers to a structured list of open questions from the
// user (UI shows one card per question; voice mode reads them aloud).
// Used as the second leg of `opportunity.auto_apply` when the browser
// agent reported `questions_pending`.

pub struct QuizAsk;

#[derive(Debug, Deserialize)]
struct QuizInput {
    /// Free-text subject so the UI can explain context ("Backend role @ Acme").
    #[serde(default)]
    context: String,
    /// Shape: [{ "label": "...", "name": "...", "type": "text|select|number|yes_no", "options": [...] }]
    questions: Vec<Value>,
    /// Delivery channel. `ui` renders cards; `voice` reads+transcribes.
    #[serde(default = "default_channel")]
    channel: String,
}

fn default_channel() -> String {
    "ui".into()
}

#[async_trait]
impl Skill for QuizAsk {
    fn manifest(&self) -> SkillManifest {
        SkillManifest {
            id: "quiz.ask".into(),
            label: "Ask user a few quick questions".into(),
            description:
                "Surface a short quiz to the user (UI card or voice). Returns once every required answer is captured. Used by auto-apply to fill unknown form fields."
                    .into(),
            consent_tier: ConsentTier::Confirm,
            input_schema: json!({
                "type": "object",
                "required": ["questions"],
                "properties": {
                    "context":   { "type": "string" },
                    "channel":   { "type": "string", "enum": ["ui", "voice"] },
                    "questions": {
                        "type": "array",
                        "minItems": 1,
                        "items": {
                            "type": "object",
                            "required": ["label", "name", "type"],
                            "properties": {
                                "label":   { "type": "string" },
                                "name":    { "type": "string" },
                                "type":    { "type": "string" },
                                "options": { "type": "array", "items": { "type": "string" } }
                            }
                        }
                    }
                }
            }),
            // The job parks in `awaiting_consent` → UI flips it to
            // approved once the user has filled the quiz + stored the
            // answers under the job result. No runner timer needed
            // beyond the awaiting-consent TTL.
            est_seconds: 60,
            side_effects: vec!["user_prompt".into()],
        }
    }

    async fn execute(&self, _ctx: &SkillCtx, input: Value) -> SkillResult<SkillOutput> {
        // The `quiz.ask` skill is a placeholder executor: the real
        // handoff happens via `/v1/skills/jobs/approve` with the
        // answers attached. When the runner reaches this execute
        // call, the answers are already on the job — we pass them
        // through so the caller (auto_apply continuation) can use
        // them.
        let parsed: QuizInput = serde_json::from_value(input.clone())
            .map_err(|e| SkillError::InvalidInput(e.to_string()))?;

        // If the client already POSTed answers with the approve call
        // they get folded into the input via a future `answers` key.
        let answers = input.get("answers").cloned().unwrap_or(Value::Null);

        Ok(SkillOutput::new(json!({
            "context":   parsed.context,
            "channel":   parsed.channel,
            "questions": parsed.questions,
            "answers":   answers,
        }))
        .with_spoken("Got it.".to_owned()))
    }
}
