//! The seven tools over the jobs: `schedule_job`, `list_jobs`, `update_job`, `pause_job`, `resume_job`, `run_job_now`,
//! `delete_job`, with the names and fields of the Go runtime.

use std::fmt::Write as _;
use std::sync::Arc;

use serde_json::{Value, json};
use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput};
use seshat_core_types::ToolSpec;

use super::{Automation, Job, JobMode, JobPatch, JobStatus, NewJob, Trigger, show_time};

#[derive(Clone, Copy)]
enum Which {
    Schedule,
    List,
    Update,
    Pause,
    Resume,
    RunNow,
    Delete,
}

struct JobTool {
    spec: ToolSpec,
    which: Which,
    jobs: Automation,
}

impl Automation {
    /// The seven tools, over these jobs.
    #[must_use]
    pub fn tools(&self) -> Vec<Arc<dyn Tool>> {
        let make = |which: Which, name: &str, description: &str, schema: Value| -> Arc<dyn Tool> {
            Arc::new(JobTool {
                spec: ToolSpec::new(name, description, schema),
                which,
                jobs: self.clone(),
            })
        };
        let id_only = |what: &str| json!({"type": "object", "properties": {"job_id": {"type": "string", "description": what}}, "required": ["job_id"]});
        let mut fields = trigger_fields();
        fields.extend(job_fields());
        let mut schedule_properties = fields.clone();
        schedule_properties.insert(
            "name".to_owned(),
            json!({"type": "string", "description": "A short name for the job, for example 'Daily standup summary'."}),
        );
        schedule_properties.insert("task".to_owned(), json!({"type": "string", "description": "The prompt each run is given. Self-contained: a run starts with nothing but this."}));
        schedule_properties.insert(
            "trigger_type".to_owned(),
            json!({"type": "string", "enum": ["cron", "interval", "once"], "description": "How the job is triggered."}),
        );
        let mut update_properties = fields;
        update_properties.insert(
            "job_id".to_owned(),
            json!({"type": "string", "description": "The id of the job to change."}),
        );
        update_properties.insert(
            "name".to_owned(),
            json!({"type": "string", "description": "A new name."}),
        );
        update_properties.insert(
            "task".to_owned(),
            json!({"type": "string", "description": "A new prompt."}),
        );
        update_properties.insert("trigger_type".to_owned(), json!({"type": "string", "enum": ["cron", "interval", "once"], "description": "The new trigger type, when the schedule changes."}));
        vec![
            make(
                Which::Schedule,
                "schedule_job",
                "Schedule a job: a prompt the agent runs by itself later, once (`once` with `run_at`), every so often \
                 (`interval`, for example `24h`) or on a cron schedule (`cron`, five fields, in UTC). Each run is a new \
                 conversation that nobody attends, so write the task so that it stands alone, and say what to report. A run \
                 only reads and searches unless `mode` is `auto`, which lets it change files and run commands without \
                 asking: choose it only when the person asked for that. The person reads the result in the run's \
                 conversation. Use it for recurring or deferred work, not for what can be done now.",
                json!({"type": "object", "properties": schedule_properties, "required": ["name", "task", "trigger_type"]}),
            ),
            make(
                Which::List,
                "list_jobs",
                "List the scheduled jobs: id, status, trigger, next run, last run and its conversation.",
                json!({"type": "object", "properties": {}}),
            ),
            make(
                Which::Update,
                "update_job",
                "Change a scheduled job: its name, task, schedule, model, mode or limits. Only the fields given change.",
                json!({"type": "object", "properties": update_properties, "required": ["job_id"]}),
            ),
            make(
                Which::Pause,
                "pause_job",
                "Stop a scheduled job from running until it is resumed.",
                id_only("The id of the job to pause."),
            ),
            make(
                Which::Resume,
                "resume_job",
                "Let a paused job run again, at the next time of its schedule.",
                id_only("The id of the job to resume."),
            ),
            make(
                Which::RunNow,
                "run_job_now",
                "Run a scheduled job now, on top of its schedule (a paused job runs too). It starts in the background; its \
                 conversation is in list_jobs once it started.",
                id_only("The id of the job to run now."),
            ),
            make(
                Which::Delete,
                "delete_job",
                "Delete a scheduled job and its run history.",
                id_only("The id of the job to delete."),
            ),
        ]
    }
}

fn trigger_fields() -> serde_json::Map<String, Value> {
    let Value::Object(map) = json!({
        "cron": {"type": "string", "description": "Five fields, minute hour day-of-month month day-of-week, in UTC: `30 8 * * 1-5` is 08:30 UTC on weekdays. When trigger_type is cron."},
        "interval": {"type": "string", "description": "How often, at least 1m: `30m`, `24h`, `1h30m`, `2d`. When trigger_type is interval."},
        "run_at": {"type": "string", "description": "A date and time, `2026-07-01T09:00:00Z` (a zone offset is read; without one, UTC). When trigger_type is once."}
    }) else {
        return serde_json::Map::new();
    };
    map
}

fn job_fields() -> serde_json::Map<String, Value> {
    let Value::Object(map) = json!({
        "description": {"type": "string", "description": "What the job is for."},
        "model": {"type": "string", "description": "The model, `provider:model`; the person's chosen model when absent."},
        "agent": {"type": "string", "description": "An agent preset to run as."},
        "mode": {"type": "string", "enum": ["read_only", "auto"], "description": "What a run may do; read_only by default."},
        "max_duration": {"type": "string", "description": "The longest a run takes, `30m` by default."},
        "max_runs": {"type": "integer", "description": "The job is done after this many runs; no limit when absent."}
    }) else {
        return serde_json::Map::new();
    };
    map
}

impl Tool for JobTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn call<'a>(&'a self, input: Value, _ctx: &'a ToolContext) -> ToolFuture<'a> {
        let jobs = &self.jobs;
        let output = match self.which {
            Which::Schedule => schedule(jobs, &input),
            Which::List => list(jobs),
            Which::Update => update(jobs, &input),
            Which::Pause => by_id(&input, |id| jobs.pause(id).map(|job| format!("Paused `{}`.", job.name))),
            Which::Resume => by_id(&input, |id| {
                jobs.resume(id)
                    .map(|job| format!("Resumed `{}`: {}.", job.name, next(&job)))
            }),
            Which::RunNow => by_id(&input, |id| {
                jobs.run_now(id).map(|job| {
                    format!(
                        "`{}` will start within seconds; list_jobs shows its conversation once it has.",
                        job.name
                    )
                })
            }),
            Which::Delete => by_id(&input, |id| {
                jobs.delete(id).map(|job| format!("Deleted `{}`.", job.name))
            }),
        };
        Box::pin(std::future::ready(output))
    }

    /// Only listing leaves everything as it was: the others need the person's approval like any change.
    fn read_only(&self) -> bool {
        matches!(self.which, Which::List)
    }
}

fn text<'a>(input: &'a Value, key: &str) -> Option<&'a str> {
    input
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn mode_of(input: &Value) -> Result<Option<JobMode>, String> {
    match text(input, "mode") {
        None => Ok(None),
        Some("read_only") => Ok(Some(JobMode::ReadOnly)),
        Some("auto") => Ok(Some(JobMode::Auto)),
        Some(other) => Err(format!("`{other}` is not a mode: use read_only or auto")),
    }
}

fn duration_of(input: &Value) -> Result<Option<u64>, String> {
    text(input, "max_duration").map(super::parse_interval).transpose()
}

fn trigger_of(kind: &str, input: &Value) -> Result<Trigger, String> {
    Trigger::parse(
        kind,
        text(input, "cron"),
        text(input, "interval"),
        text(input, "run_at"),
    )
}

fn schedule(jobs: &Automation, input: &Value) -> ToolOutput {
    let built = (|| {
        let kind = text(input, "trigger_type").ok_or("`trigger_type` is required: cron, interval or once")?;
        Ok::<_, String>(NewJob {
            name: text(input, "name").ok_or("`name` is required")?.to_owned(),
            description: text(input, "description").unwrap_or_default().to_owned(),
            trigger: trigger_of(kind, input)?,
            task: text(input, "task").ok_or("`task` is required")?.to_owned(),
            model: text(input, "model").map(str::to_owned),
            agent: text(input, "agent").map(str::to_owned),
            mode: mode_of(input)?.unwrap_or(JobMode::ReadOnly),
            max_duration: duration_of(input)?,
            max_runs: input
                .get("max_runs")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok()),
            role: None,
            missed: super::Missed::Once,
        })
    })();
    match built.and_then(|new| jobs.create(new)) {
        Ok(job) => ToolOutput::text(format!(
            "Scheduled `{}` (id {}): {}, {}. A run is {}.",
            job.name,
            job.id,
            job.trigger.describe(),
            next(&job),
            match job.mode {
                JobMode::ReadOnly => "read-only",
                JobMode::Auto => "free to change files and run commands",
            }
        )),
        Err(message) => ToolOutput::error(message),
    }
}

fn update(jobs: &Automation, input: &Value) -> ToolOutput {
    let Some(id) = text(input, "job_id") else {
        return ToolOutput::error("`job_id` is required");
    };
    let patch = (|| {
        let trigger = match text(input, "trigger_type") {
            Some(kind) => Some(trigger_of(kind, input)?),
            None if ["cron", "interval", "run_at"]
                .iter()
                .any(|key| text(input, key).is_some()) =>
            {
                return Err("name the trigger_type with the new cron, interval or run_at".to_owned());
            }
            None => None,
        };
        Ok::<_, String>(JobPatch {
            name: text(input, "name").map(str::to_owned),
            description: text(input, "description").map(str::to_owned),
            trigger,
            task: text(input, "task").map(str::to_owned),
            model: text(input, "model").map(str::to_owned),
            agent: text(input, "agent").map(str::to_owned),
            mode: mode_of(input)?,
            max_duration: duration_of(input)?,
            max_runs: input
                .get("max_runs")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok()),
        })
    })();
    match patch.and_then(|patch| jobs.update(id, patch)) {
        Ok(job) => ToolOutput::text(format!(
            "Updated `{}`: {}, {}.",
            job.name,
            job.trigger.describe(),
            next(&job)
        )),
        Err(message) => ToolOutput::error(message),
    }
}

fn by_id(input: &Value, act: impl FnOnce(&str) -> Result<String, String>) -> ToolOutput {
    match text(input, "job_id") {
        Some(id) => act(id).map_or_else(ToolOutput::error, ToolOutput::text),
        None => ToolOutput::error("`job_id` is required"),
    }
}

fn list(jobs: &Automation) -> ToolOutput {
    let all = jobs.jobs();
    if all.is_empty() {
        return ToolOutput::text("There are no scheduled jobs.");
    }
    let mut out = format!("{} job(s):\n", all.len());
    for job in &all {
        let _ = write!(
            out,
            "- {} (id {}): {}, {}",
            job.name,
            job.id,
            job.trigger.describe(),
            next(job)
        );
        if let Some(at) = job.last_run_at {
            let _ = write!(
                out,
                "; last run {} ({}), {} run(s)",
                show_time(at),
                job.last_status.as_deref().unwrap_or("going on"),
                job.run_count
            );
        }
        if let Some(session) = &job.last_session {
            let _ = write!(out, "; conversation {session}");
        }
        out.push('\n');
    }
    ToolOutput::text(out.trim_end())
}

fn next(job: &Job) -> String {
    match (job.status, job.next_run_at) {
        (JobStatus::Paused, _) => "paused".to_owned(),
        (JobStatus::Done, _) => "done".to_owned(),
        (JobStatus::Active, Some(at)) => format!("next run {}", show_time(at)),
        (JobStatus::Active, None) => "no next run".to_owned(),
    }
}
