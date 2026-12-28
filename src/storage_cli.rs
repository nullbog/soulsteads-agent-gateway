//! Local CLI transport for the managed owner settings console.
use crate::{
    config_cli::{self, Decision, StorageArgs},
    config_store::{Intent, Plan, Status},
    product_settings::Product,
    settings_storage::PATH,
};
use clap::Parser;
use reqwest::{Client, Method, Url};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    env,
    error::Error,
    io::{IsTerminal, Read},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Parser)]
#[command(name = "soulsteads-agent-gateway storage")]
struct Cli {
    /// Gateway's loopback operator URL. Defaults to GATEWAY_ADMIN_BIND or 127.0.0.1:8081.
    #[arg(long, global = true)]
    url: Option<Url>,
    /// Local managed owner. Uses GATEWAY_OPERATOR_TOKEN if omitted.
    #[arg(long, global = true)]
    owner: Option<String>,
    /// Read the owner's password from a private mode-0600 file.
    #[arg(long, global = true, requires = "owner")]
    owner_password_file: Option<PathBuf>,
    #[command(flatten)]
    storage: StorageArgs,
}

struct Session {
    client: Client,
    endpoint: Url,
    token: String,
    sign_out: bool,
}

#[derive(Deserialize)]
struct SignedIn {
    token: String,
    role: String,
}

#[derive(Deserialize)]
struct Review {
    ticket: uuid::Uuid,
    plan: Plan,
}

fn endpoint(url: Option<Url>) -> Result<Url, Box<dyn Error>> {
    let url = match url {
        Some(url) => url,
        None => {
            let listen = env::var("GATEWAY_ADMIN_BIND").unwrap_or_else(|_| "127.0.0.1:8081".into());
            Url::parse(&format!("http://{listen}"))?
        }
    };
    let local = match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        _ => false,
    };
    if !local
        || !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != "/"
    {
        return Err("Use the Gateway operator URL on a loopback IP address.".into());
    }
    Ok(url)
}

fn owner_password(path: Option<&Path>) -> Result<String, Box<dyn Error>> {
    let Some(path) = path else {
        if !std::io::stdin().is_terminal() {
            return Err("Provide an owner password file or sign in from a terminal.".into());
        }
        return Ok(rpassword::prompt_password(
            "Gateway owner password (hidden): ",
        )?);
    };
    use rustix::fs::{Mode, OFlags, open};
    const LIMIT: u64 = 4096;
    let file = std::fs::File::from(open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.mode() & 0o7777 != 0o600
        || meta.uid() != rustix::process::geteuid().as_raw()
        || meta.len() > LIMIT
    {
        return Err("Use a private mode-0600 file owned by you for the owner password.".into());
    }
    let mut bytes = Vec::new();
    (&file).take(LIMIT + 1).read_to_end(&mut bytes)?;
    let after = file.metadata()?;
    if bytes.len() as u64 > LIMIT
        || (meta.ctime(), meta.ctime_nsec()) != (after.ctime(), after.ctime_nsec())
    {
        return Err("The owner password file changed or exceeded its size limit.".into());
    }
    Ok(String::from_utf8(bytes)?
        .trim_end_matches(['\r', '\n'])
        .to_owned())
}

impl Session {
    async fn connect(cli: &Cli) -> Result<Self, Box<dyn Error>> {
        let endpoint = endpoint(cli.url.clone())?;
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(90))
            .build()?;
        if let Some(owner) = &cli.owner {
            let password = owner_password(cli.owner_password_file.as_deref())?;
            let response = client
                .post(endpoint.join("/v1/auth/login")?)
                .json(&json!({ "username": owner, "password": password }))
                .send()
                .await
                .map_err(|_| "Cannot reach the Gateway operator listener.")?;
            if !response.status().is_success() {
                return Err("Gateway did not accept the operator credential.".into());
            }
            let login: SignedIn = response.json().await?;
            let session = Self {
                client,
                endpoint,
                token: login.token,
                sign_out: true,
            };
            if login.role != "owner" {
                session.close().await;
                return Err("Sign in as a Gateway owner to manage settings storage.".into());
            }
            Ok(session)
        } else {
            let token = env::var("GATEWAY_OPERATOR_TOKEN")
                .map_err(|_| "Pass --owner NAME or provide a managed owner session in GATEWAY_OPERATOR_TOKEN.")?;
            if token.len() != 64 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err("GATEWAY_OPERATOR_TOKEN must hold a Gateway operator session.".into());
            }
            Ok(Self {
                client,
                endpoint,
                token,
                sign_out: false,
            })
        }
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<reqwest::Response, Box<dyn Error>> {
        let mut request = self
            .client
            .request(method, self.endpoint.join(path)?)
            .bearer_auth(&self.token);
        if path.ends_with("/preview") {
            request = request.header("x-soulsteads-storage-review", "cli");
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request
            .send()
            .await
            .map_err(|_| "Gateway settings storage could not confirm a response.")?;
        if response.status().is_success() {
            Ok(response)
        } else {
            let body: Value = response.json().await.unwrap_or_default();
            Err(body
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("Gateway settings storage request failed.")
                .to_owned()
                .into())
        }
    }

    async fn close(&self) {
        if self.sign_out {
            let _ = self.request(Method::DELETE, "/v1/auth/session", None).await;
        }
    }

    async fn cancel(&self, ticket: uuid::Uuid) {
        let _ = self
            .request(
                Method::POST,
                &format!("{PATH}/cancel"),
                Some(json!({ "ticket": ticket })),
            )
            .await;
    }
}

fn intent_body(intent: Intent) -> Value {
    match intent {
        Intent::Local {} => json!({ "action": "local" }),
        Intent::Connect { scope, profile } => {
            json!({ "action": "connect", "scope": scope, "profile": profile })
        }
        Intent::Sync {} => json!({ "action": "sync" }),
        Intent::Pull {} => json!({ "action": "pull" }),
        Intent::Publish {} => json!({ "action": "publish" }),
    }
}

fn show_status(status: Status, json: bool) -> Result<(), Box<dyn Error>> {
    if json {
        println!("{}", serde_json::to_string_pretty(&status)?);
    } else {
        println!("{}", config_cli::status_text(&status));
    }
    Ok(())
}

async fn execute(
    session: &Session,
    args: StorageArgs,
    intent: Option<Intent>,
) -> Result<(), Box<dyn Error>> {
    let Some(intent) = intent else {
        let status = session
            .request(Method::GET, PATH, None)
            .await?
            .json()
            .await?;
        return show_status(status, args.json);
    };
    let review: Review = session
        .request(
            Method::POST,
            &format!("{PATH}/preview"),
            Some(intent_body(intent)),
        )
        .await?
        .json()
        .await?;
    match args.decision(
        &review.plan,
        "A changed timeout must pass Gateway's synthetic classifier checks before activation.",
    ) {
        Ok(Decision::Apply) => {
            let result = session
                .request(
                    Method::POST,
                    &format!("{PATH}/apply"),
                    Some(json!({ "ticket": review.ticket })),
                )
                .await?
                .json()
                .await?;
            show_status(result, args.json)
        }
        Ok(Decision::Report(report)) => {
            session.cancel(review.ticket).await;
            println!("{report}");
            Ok(())
        }
        Err(error) => {
            session.cancel(review.ticket).await;
            Err(error.into())
        }
    }
}

pub(crate) async fn run() -> Result<(), Box<dyn Error>> {
    let cli = Cli::parse_from(env::args_os().skip(1));
    let intent = cli.storage.request_for(Product::Gateway)?;
    let session = Session::connect(&cli).await?;
    let result = execute(&session, cli.storage, intent).await;
    session.close().await;
    result
}
