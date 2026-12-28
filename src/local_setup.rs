use std::{
    io,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
};

use axum::{
    Form, Router,
    extract::{DefaultBodyLimit, OriginalUri, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use serde::Deserialize;

#[path = "../vendor/soulsteads-platform/local_registration.rs"]
mod registration;

pub(crate) struct LocalSetup {
    registration: registration::Registration,
    port: u16,
}

pub(crate) fn pending_setup_app(directory: &Path) -> Option<(u16, PathBuf)> {
    use rustix::fs::{Mode, OFlags, open};
    use std::io::Read;

    let path = directory.join(registration::FILE);
    let file = std::fs::File::from(
        open(
            &path,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
        )
        .ok()?,
    );
    let metadata = file.metadata().ok()?;
    if !metadata.is_file()
        || metadata.len() > 4096
        || metadata.uid() != rustix::process::geteuid().as_raw()
        || metadata.nlink() != 1
        || metadata.mode() & 0o777 != 0o600
    {
        return None;
    }
    let mut content = String::new();
    file.take(4097).read_to_string(&mut content).ok()?;
    let (_, target) = content.split_once(r#"<form method="post" action="http://127.0.0.1:"#)?;
    let (port, _) = target.split_once(registration::PATH)?;
    let port = port.parse().ok()?;
    let registration = registration::Registration::load(directory, port, "gateway").ok()??;
    registration.pending().then_some((port, path))
}

impl LocalSetup {
    pub(crate) fn load(directory: &Path, port: u16, fresh: bool) -> io::Result<Option<Self>> {
        let mut checked = PathBuf::new();
        let uid = rustix::process::geteuid().as_raw();
        for component in directory.components() {
            if !matches!(component, Component::RootDir | Component::Normal(_)) {
                return Err(io::Error::other(
                    "local registration requires a trusted directory",
                ));
            }
            checked.push(component);
            let metadata = std::fs::symlink_metadata(&checked)?;
            if !metadata.is_dir()
                || (metadata.uid() != 0 && metadata.uid() != uid)
                || metadata.mode() & 0o022 != 0
            {
                return Err(io::Error::other(
                    "local registration requires a trusted directory",
                ));
            }
        }
        if fresh {
            let mut entropy = [0u8; 32];
            getrandom::fill(&mut entropy)
                .map_err(|_| io::Error::other("could not generate a local setup ticket"))?;
            let ticket = data_encoding::HEXLOWER.encode(&entropy);
            let launch = registration::publish(directory, port, &ticket, "gateway")?;
            tracing::info!(path = %launch.display(), "open this local file to create the first Gateway owner");
        }
        Ok(
            registration::Registration::load(directory, port, "gateway")?
                .map(|registration| Self { registration, port }),
        )
    }

    pub(crate) fn pending(&self) -> bool {
        self.registration.pending()
    }

    pub(crate) fn valid_grant(&self, headers: &HeaderMap, grant: &str) -> bool {
        let host = format!("127.0.0.1:{}", self.port);
        let origin = format!("http://{host}");
        let exact_header = |name, value: &str| {
            let mut supplied = headers.get_all(name).iter();
            supplied
                .next()
                .is_some_and(|header| header.as_bytes() == value.as_bytes())
                && supplied.next().is_none()
        };
        exact_header(header::HOST, &host)
            && exact_header(header::ORIGIN, &origin)
            && !headers.keys().any(|header| {
                let name = header.as_str();
                matches!(
                    name,
                    "forwarded"
                        | "via"
                        | "x-real-ip"
                        | "x-original-url"
                        | "x-rewrite-url"
                        | "x-original-host"
                        | "x-workspace-user"
                ) || name.starts_with("x-forwarded-")
            })
            && self.registration.proof(grant).is_some()
    }

    pub(crate) fn finish(&self) {
        self.registration.finish();
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Launch {
    ticket: String,
}

pub(crate) fn routes() -> Router<crate::App> {
    Router::new()
        .route(registration::PATH, post(open))
        .layer(DefaultBodyLimit::max(256))
}

async fn open(
    State(app): State<crate::App>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    launch: Result<Form<Launch>, axum::extract::rejection::FormRejection>,
) -> Response {
    let Some(setup) = &app.local_setup else {
        return crate::no_store(StatusCode::NOT_FOUND.into_response());
    };
    let eligible = app
        .accounts
        .as_ref()
        .is_some_and(|store| store.local_setup_available());
    if uri.query().is_some()
        || uri.authority().is_some()
        || !registration::permits_open(
            eligible,
            setup.port,
            headers
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_bytes())),
        )
    {
        return crate::no_store(StatusCode::FORBIDDEN.into_response());
    }
    if let Ok(Form(launch)) = launch
        && let Ok(Some(grant)) = setup.registration.exchange(&launch.ticket)
    {
        return crate::console::registration_page(&grant);
    }
    let response = crate::console::asset(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>Gateway setup</title><link rel=\"stylesheet\" href=\"/console/style.css\"><main><h1>Gateway setup link is unavailable</h1><p>The link may have expired or already been used. Open the Gateway console for the current sign-in options.</p><a href=\"/console\">Open Gateway</a></main></html>",
        "text/html; charset=utf-8",
    );
    (StatusCode::GONE, response).into_response()
}
