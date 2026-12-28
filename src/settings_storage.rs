//! Portability for an existing Gateway decision model's local timeout.
use crate::{
    App,
    config_reviews::{ReviewError, Reviews},
    config_store::{Error, Intent, Plan, Status, Store},
    decision_settings::{Active, ApiError, TimeoutEdit},
    no_store,
    product_settings::{Constraint, Field, FieldValue, Product, Snapshot, validate_changes},
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const TIMEOUT: &str = "decision_model.timeout_ms";
pub(crate) const PATH: &str = "/v1/decision-settings-storage";
type Session = [u8; 32];

pub(crate) struct Storage {
    root: PathBuf,
    instance: String,
    reviews: Reviews<Session, Pending>,
}

impl Storage {
    pub(crate) fn from_operator_database(path: &Path) -> Option<Self> {
        let path = std::path::absolute(path).ok()?;
        let root = path.parent()?.to_path_buf();
        let instance = format!("{:x}", Sha256::digest(path.file_name()?.as_bytes()));
        Some(Self {
            root,
            instance,
            reviews: Reviews::default(),
        })
    }

    pub(crate) fn revoke(&self, session: &Session) {
        let _ = self.reviews.revoke(session);
    }

    fn open(&self) -> Result<Store, Error> {
        Store::new(&self.root, Product::Gateway, &self.instance)
    }
}

struct Pending {
    intent: Intent,
    confirmation: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ticket {
    ticket: Uuid,
}

fn problem(status: StatusCode, message: impl ToString) -> Response {
    no_store((status, Json(json!({ "error": message.to_string() }))).into_response())
}

fn store_error(error: Error) -> Response {
    let status = match error {
        Error::Invalid => StatusCode::BAD_REQUEST,
        Error::Conflict | Error::Incompatible => StatusCode::CONFLICT,
        Error::Unsafe => StatusCode::FORBIDDEN,
        Error::Unavailable | Error::Unconfirmed => StatusCode::SERVICE_UNAVAILABLE,
    };
    problem(status, error)
}

fn review_error(error: ReviewError) -> Response {
    let status = match error {
        ReviewError::Busy => StatusCode::TOO_MANY_REQUESTS,
        ReviewError::Expired => StatusCode::CONFLICT,
        ReviewError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    };
    problem(status, error)
}

fn auth_error(status: StatusCode) -> Response {
    problem(
        status,
        match status {
            StatusCode::FORBIDDEN => "An owner account is required to manage settings storage.",
            StatusCode::UNAUTHORIZED => "Sign in as a Gateway owner to manage settings storage.",
            _ => "Settings storage requires the managed Gateway operator database.",
        },
    )
}

fn owner<'a>(
    app: &'a App,
    headers: &HeaderMap,
) -> Result<(&'a Storage, String, Session), StatusCode> {
    let accounts = app.accounts.as_ref().ok_or(StatusCode::NOT_FOUND)?;
    let (name, session) = accounts.owner_session(headers)?;
    let storage = app
        .settings_storage
        .as_deref()
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok((storage, name, session))
}

fn project(active: &Active) -> Result<Snapshot, ApiError> {
    let timeout = active.timeout_ms().ok_or((
        StatusCode::CONFLICT,
        "Configure a decision model before using settings storage.",
    ))?;
    let value = i64::try_from(timeout).map_err(|_| {
        (
            StatusCode::CONFLICT,
            "The installed decision timeout is outside the portable range.",
        )
    })?;
    Ok(Snapshot {
        fields: vec![Field {
            id: TIMEOUT.into(),
            label: "Decision model timeout (milliseconds)".into(),
            value: FieldValue::Integer(value),
            constraint: Constraint::Integer {
                min: 100,
                max: 5000,
            },
            restart_required: false,
        }],
    })
}

fn candidate(
    app: &App,
    active: &Active,
    snapshot: &Snapshot,
    plan: &Plan,
) -> Result<Option<TimeoutEdit>, ApiError> {
    if plan.changes.is_empty() {
        return Ok(None);
    }
    let invalid = (StatusCode::BAD_REQUEST, "The reviewed timeout is invalid.");
    validate_changes(snapshot, &plan.changes).map_err(|_| invalid)?;
    let [change] = plan.changes.as_slice() else {
        return Err(invalid);
    };
    let FieldValue::Integer(value) = change.value else {
        return Err(invalid);
    };
    let timeout = u64::try_from(value).map_err(|_| invalid)?;
    crate::decision_settings::edit_timeout(app, active, timeout).map(Some)
}

fn sealed_confirmation(plan: &Plan, revision: u64, account: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(b"soulsteads-gateway-storage-review-v1\0");
    hash.update(revision.to_be_bytes());
    hash.update(plan.confirmation.as_bytes());
    hash.update(account.as_bytes());
    format!("{:x}", hash.finalize())
}

fn result_status(status: Result<Status, Error>) -> Response {
    match status {
        Ok(status) => no_store(Json(status).into_response()),
        Err(error) => store_error(error),
    }
}

async fn status(State(app): State<App>, headers: HeaderMap) -> Response {
    let (storage, _, _) = match owner(&app, &headers) {
        Ok(owner) => owner,
        Err(status) => return auth_error(status),
    };
    let active = match app.decision_settings.snapshot() {
        Ok(active) => active,
        Err(_) => return store_error(Error::Unavailable),
    };
    let snapshot = match project(&active) {
        Ok(snapshot) => snapshot,
        Err((status, message)) => return problem(status, message),
    };
    let store = match storage.open() {
        Ok(store) => store,
        Err(error) => return store_error(error),
    };
    result_status(store.status(&snapshot).await)
}

async fn preview(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<Intent>, JsonRejection>,
) -> Response {
    let (storage, account, session) = match owner(&app, &headers) {
        Ok(owner) => owner,
        Err(status) => return auth_error(status),
    };
    let Ok(Json(intent)) = body else {
        return store_error(Error::Invalid);
    };
    let active = match app.decision_settings.snapshot() {
        Ok(active) => active,
        Err(_) => return store_error(Error::Unavailable),
    };
    let snapshot = match project(&active) {
        Ok(snapshot) => snapshot,
        Err((status, message)) => return problem(status, message),
    };
    let store = match storage.open() {
        Ok(store) => store,
        Err(error) => return store_error(error),
    };
    let mut plan = match store.preview(&snapshot, &intent).await {
        Ok(plan) => plan,
        Err(error) => return store_error(error),
    };
    if let Err((status, message)) = candidate(&app, &active, &snapshot, &plan) {
        return problem(status, message);
    }
    if !app
        .decision_settings
        .snapshot()
        .is_ok_and(|latest| latest.revision() == active.revision())
    {
        return store_error(Error::Conflict);
    }
    let confirmation = sealed_confirmation(&plan, active.revision(), &account);
    let cli_receipt = headers
        .get("x-soulsteads-storage-review")
        .is_some_and(|value| value == "cli");
    let plan = if cli_receipt {
        plan.confirmation = confirmation.clone();
        json!(plan)
    } else {
        plan.browser_review()
    };
    let ticket = match storage.reviews.issue(
        session,
        Pending {
            intent,
            confirmation,
        },
    ) {
        Ok(ticket) => ticket,
        Err(error) => return review_error(error),
    };
    if let Err(status) = owner(&app, &headers) {
        storage.revoke(&session);
        return auth_error(status);
    }
    no_store(Json(json!({ "ticket": ticket, "plan": plan })).into_response())
}

async fn apply(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<Ticket>, JsonRejection>,
) -> Response {
    let (storage, account, session) = match owner(&app, &headers) {
        Ok(owner) => owner,
        Err(status) => return auth_error(status),
    };
    let Ok(Json(Ticket { ticket })) = body else {
        return store_error(Error::Invalid);
    };
    let Ok(publication) = app.decision_settings.publication.clone().try_lock_owned() else {
        return store_error(Error::Conflict);
    };
    let pending = match storage.reviews.take(&session, ticket) {
        Ok(pending) => pending,
        Err(error) => return review_error(error),
    };
    let active = match app.decision_settings.snapshot() {
        Ok(active) => active,
        Err(_) => return store_error(Error::Unavailable),
    };
    let snapshot = match project(&active) {
        Ok(snapshot) => snapshot,
        Err((status, message)) => return problem(status, message),
    };
    let store = match storage.open() {
        Ok(store) => store,
        Err(error) => return store_error(error),
    };
    let plan = match store.preview(&snapshot, &pending.intent).await {
        Ok(plan) => plan,
        Err(error) => return store_error(error),
    };
    if pending.confirmation != sealed_confirmation(&plan, active.revision(), &account) {
        return store_error(Error::Conflict);
    }
    let edit = match candidate(&app, &active, &snapshot, &plan) {
        Ok(Some(candidate)) => match candidate.probe(&app.decision_settings).await {
            Ok(probed) => Some(probed),
            Err((status, message)) => return problem(status, message),
        },
        Ok(None) => None,
        Err((status, message)) => return problem(status, message),
    };
    if let Err(status) = owner(&app, &headers) {
        return auth_error(status);
    }
    if let Err(error) = store
        .commit(&snapshot, &pending.intent, &plan.confirmation)
        .await
    {
        return store_error(error);
    }
    if let Some(edit) = edit
        && edit
            .publish(app.clone(), headers, publication)
            .await
            .is_err()
    {
        return store_error(Error::Unconfirmed);
    }
    let saved = app
        .decision_settings
        .snapshot()
        .ok()
        .and_then(|active| project(&active).ok());
    let mut response = match saved {
        Some(saved) => result_status(store.status(&saved).await.map_err(|_| Error::Unconfirmed)),
        None => store_error(Error::Unconfirmed),
    };
    if response.status().is_success() {
        response.extensions_mut().insert(crate::audit::Resource(
            "decision-model/portable-timeout".into(),
        ));
    }
    response
}

async fn cancel(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<Ticket>, JsonRejection>,
) -> Response {
    let (storage, _, session) = match owner(&app, &headers) {
        Ok(owner) => owner,
        Err(status) => return auth_error(status),
    };
    let Ok(Json(Ticket { ticket })) = body else {
        return store_error(Error::Invalid);
    };
    match storage.reviews.take(&session, ticket) {
        Ok(_) => no_store(StatusCode::NO_CONTENT.into_response()),
        Err(error) => review_error(error),
    }
}

pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route(PATH, get(status))
        .route("/v1/decision-settings-storage/preview", post(preview))
        .route("/v1/decision-settings-storage/apply", post(apply))
        .route("/v1/decision-settings-storage/cancel", post(cancel))
        .layer(DefaultBodyLimit::max(128 * 1024))
}
