//! The routes of teams and their roles (29.1): the ready-made role templates; the teams read, saved and removed; and the roles
//! of a team read, made from a template, saved and removed. A team may be linked to one project.

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use serde::Deserialize;
use serde_json::{Value, json};
use seshat_host::{Missed, NewJob, Role, Team, Trigger};

use crate::app::{Shared, core_error, error};

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/role-templates", get(templates))
        .route("/teams", get(list_teams))
        .route("/teams/{id}", put(save_team).delete(remove_team))
        .route("/teams/{id}/roles", get(list_roles))
        .route("/teams/{id}/roles/from-template", post(role_from_template))
        .route("/teams/{id}/roles/{role}", put(save_role).delete(remove_role))
        .route("/teams/{id}/roles/{role}/handoff", post(handoff))
        .route("/teams/{id}/roles/{role}/refresh", post(refresh))
        .route("/teams/{id}/roles/{role}/jobs", post(schedule_job))
}

/// Refuses a project that is not registered: no team is linked to one.
fn known_project(app: &Shared, project: &str) -> Result<(), Box<Response>> {
    match app.host.projects().get(project) {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(Box::new(error(StatusCode::NOT_FOUND, "project not found"))),
        Err(failure) => Err(Box::new(core_error(&failure))),
    }
}

/// Refuses a team that does not exist: no role is kept for one.
fn known_team(app: &Shared, team: &str) -> Result<(), Box<Response>> {
    match app.host.teams().get(team) {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(Box::new(error(StatusCode::NOT_FOUND, "team not found"))),
        Err(failure) => Err(Box::new(core_error(&failure))),
    }
}

/// `GET /role-templates`: the ready-made roles to copy and edit.
async fn templates() -> Response {
    Json(json!({"templates": seshat_host::role_templates()})).into_response()
}

/// The query of `GET /teams`.
#[derive(Deserialize)]
struct TeamsQuery {
    project: Option<String>,
}

/// `GET /teams`: the teams in the order they were made; `?project=` keeps those of one project.
async fn list_teams(State(app): State<Shared>, Query(query): Query<TeamsQuery>) -> Response {
    let teams = match app.host.teams().list(query.project.as_deref()) {
        Ok(teams) => teams,
        Err(failure) => return core_error(&failure),
    };
    // Each team carries who is in it, so that a card can show its members without a request for each team.
    let mut listed = Vec::with_capacity(teams.len());
    for team in teams {
        let members = match app.host.roles().list(&team.id) {
            Ok(roles) => roles
                .iter()
                .map(|role| json!({"id": role.id, "name": role.name, "title": role.title}))
                .collect::<Vec<_>>(),
            Err(failure) => return core_error(&failure),
        };
        let mut entry = json!(team);
        entry["members"] = Value::Array(members);
        listed.push(entry);
    }
    Json(json!({"teams": listed})).into_response()
}

/// `PUT /teams/{id}`: the team saved whole, made if it is new. Its id is the path's; its project, if it names one, must exist.
async fn save_team(State(app): State<Shared>, Path(id): Path<String>, Json(mut body): Json<Value>) -> Response {
    let Some(object) = body.as_object_mut() else {
        return error(StatusCode::BAD_REQUEST, "the body is a team");
    };
    object.insert("id".to_owned(), Value::String(id));
    let team: Team = match serde_json::from_value(body) {
        Ok(team) => team,
        Err(failure) => return error(StatusCode::BAD_REQUEST, format!("not a team: {failure}")),
    };
    if let Some(project) = &team.project
        && let Err(refused) = known_project(&app, project)
    {
        return *refused;
    }
    match app.host.teams().upsert(team) {
        Ok(team) => Json(team).into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// `DELETE /teams/{id}`: the team with its roles; `404` when there was none.
async fn remove_team(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match app.host.remove_team(&id) {
        Ok(true) => Json(json!({"removed": true})).into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, "team not found"),
        Err(failure) => core_error(&failure),
    }
}

/// `GET /teams/{id}/roles`: the roles of the team, in the order they were made.
async fn list_roles(State(app): State<Shared>, Path(team): Path<String>) -> Response {
    if let Err(refused) = known_team(&app, &team) {
        return *refused;
    }
    match app.host.roles().list(&team) {
        Ok(roles) => Json(json!({"roles": roles})).into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// The body of `POST /teams/{id}/roles/from-template`.
#[derive(Deserialize)]
struct FromTemplate {
    template: String,
    id: String,
    name: String,
}

/// `POST /teams/{id}/roles/from-template`: a role made from a template, to be edited after. `201` with the role.
async fn role_from_template(
    State(app): State<Shared>,
    Path(team): Path<String>,
    Json(body): Json<FromTemplate>,
) -> Response {
    if let Err(refused) = known_team(&app, &team) {
        return *refused;
    }
    let made =
        Role::from_template(&body.template, body.id, body.name).and_then(|role| app.host.roles().upsert(&team, role));
    match made {
        Ok(role) => (StatusCode::CREATED, Json(role)).into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// `POST /teams/{id}/roles/{role}/handoff` (29.7): the work of a role in its own clone is committed and brought into the project's
/// repository as the branch `role/<team>/<role>`, where it is merged by hand.
async fn handoff(State(app): State<Shared>, Path((team, role)): Path<(String, String)>) -> Response {
    match app.host.role_handoff(&team, &role).await {
        Ok(done) => Json(done).into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// `POST /teams/{id}/roles/{role}/refresh` (29.7b): the project's later commits are merged into the role's clone; a merge that
/// conflicts is undone and the files in conflict are named.
async fn refresh(State(app): State<Shared>, Path((team, role)): Path<(String, String)>) -> Response {
    match app.host.role_refresh(&team, &role).await {
        Ok(done) => Json(done).into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// What the person gives to schedule a job for a role.
#[derive(Deserialize)]
struct RoleJobBody {
    name: String,
    task: String,
    /// `cron`, `interval` or `once`.
    trigger_type: String,
    cron: Option<String>,
    interval: Option<String>,
    run_at: Option<String>,
    /// `once` (the default) or `skip`: what to do with a run missed while the app was closed.
    missed: Option<String>,
}

/// `POST /teams/{id}/roles/{role}/jobs` (29.3c): a job that wakes the role on a schedule, with its task as a message of the host.
async fn schedule_job(
    State(app): State<Shared>,
    Path((team, role)): Path<(String, String)>,
    Json(body): Json<RoleJobBody>,
) -> Response {
    let trigger = match Trigger::parse(
        &body.trigger_type,
        body.cron.as_deref(),
        body.interval.as_deref(),
        body.run_at.as_deref(),
    ) {
        Ok(trigger) => trigger,
        Err(why) => return error(StatusCode::BAD_REQUEST, why),
    };
    let missed = match body.missed.as_deref() {
        None | Some("once") => Missed::Once,
        Some("skip") => Missed::Skip,
        Some(other) => return error(StatusCode::BAD_REQUEST, format!("`{other}` is not once or skip")),
    };
    let new = NewJob::new(body.name, trigger, body.task).missing(missed);
    match app.host.schedule_role_job(&team, &role, new) {
        Ok(job) => (StatusCode::CREATED, Json(job)).into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// `PUT /teams/{id}/roles/{role}`: the role saved whole, made if it is new. Its id is the path's.
async fn save_role(
    State(app): State<Shared>,
    Path((team, id)): Path<(String, String)>,
    Json(mut body): Json<Value>,
) -> Response {
    if let Err(refused) = known_team(&app, &team) {
        return *refused;
    }
    let Some(object) = body.as_object_mut() else {
        return error(StatusCode::BAD_REQUEST, "the body is a role");
    };
    object.insert("id".to_owned(), Value::String(id));
    let role: Role = match serde_json::from_value(body) {
        Ok(role) => role,
        Err(failure) => return error(StatusCode::BAD_REQUEST, format!("not a role: {failure}")),
    };
    if let Err(failure) = app.host.check_role_place(&role) {
        return core_error(&failure);
    }
    match app.host.roles().upsert(&team, role) {
        Ok(role) => Json(role).into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// `DELETE /teams/{id}/roles/{role}`: `404` when there was none.
async fn remove_role(State(app): State<Shared>, Path((team, id)): Path<(String, String)>) -> Response {
    if let Err(refused) = known_team(&app, &team) {
        return *refused;
    }
    match app.host.roles().remove(&team, &id) {
        Ok(true) => Json(json!({"removed": true})).into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, "role not found"),
        Err(failure) => core_error(&failure),
    }
}
