//! Salesforce REST API client for Laravel for Rust: SOQL queries, SOSL search and sObject CRUD.
//! Signs in with the OAuth username-password flow and caches the session (token + instance URL)
//! for two hours, signing in again once when the API answers 401.

use std::fmt;

use laravel::config::{Config, Env};
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;
use laravel::http::client::{self, PendingRequest};
use laravel::time::ToSpan;
use serde_json::{Value, json};

const SESSION_CACHE_KEY: &str = "salesforce.access_token";

/// Package config, read from `SALESFORCE_*` env vars.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SalesforceConfig {
    /// `SALESFORCE_LOGIN_URL`, default `https://login.salesforce.com` (`https://test.salesforce.com`
    /// for sandboxes).
    pub login_url: String,
    /// Connected app consumer key, `SALESFORCE_CLIENT_ID`.
    pub client_id: String,
    /// Connected app consumer secret, `SALESFORCE_CLIENT_SECRET`.
    pub client_secret: String,
    /// `SALESFORCE_USERNAME`.
    pub username: String,
    /// `SALESFORCE_PASSWORD`.
    pub password: String,
    /// `SALESFORCE_SECURITY_TOKEN`, appended to the password.
    pub security_token: String,
    /// `SALESFORCE_API_VERSION`, default `v59.0`.
    pub api_version: String,
}

impl Default for SalesforceConfig {
    fn default() -> Self {
        Self {
            login_url: "https://login.salesforce.com".into(),
            client_id: String::new(),
            client_secret: String::new(),
            username: String::new(),
            password: String::new(),
            security_token: String::new(),
            api_version: "v59.0".into(),
        }
    }
}

/// A failed call.
#[derive(Debug)]
pub enum SalesforceError {
    /// Salesforce refused the call or the sign-in: the first error's `message` (or
    /// `error_description` / `error`), the HTTP status and the whole body.
    Api {
        status: u16,
        message: String,
        body: Value,
    },
    Http(client::Error),
    /// The session cache failed.
    Cache(laravel::Error),
}

impl fmt::Display for SalesforceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Api { message, .. } => f.write_str(message),
            Self::Http(error) => write!(f, "Salesforce request failed: {error}"),
            Self::Cache(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for SalesforceError {}

pub type Result<T> = std::result::Result<T, SalesforceError>;

fn api_error(status: u16, body: Value) -> SalesforceError {
    let message = body[0]["message"]
        .as_str()
        .or_else(|| body["error_description"].as_str())
        .or_else(|| body["error"].as_str())
        .map_or_else(
            || format!("Salesforce API error (HTTP {status})."),
            str::to_owned,
        );
    SalesforceError::Api {
        status,
        message,
        body,
    }
}

/// Salesforce REST API client.
#[derive(Debug, Clone, Default)]
pub struct Salesforce {
    config: SalesforceConfig,
}

#[allow(clippy::missing_errors_doc)]
impl Salesforce {
    #[must_use]
    pub fn new(config: SalesforceConfig) -> Self {
        Self { config }
    }

    /// `(access_token, instance_url)`, from the cache or a fresh sign-in.
    async fn session(&self) -> Result<(String, String)> {
        let cached = laravel::cache::get::<Value>(SESSION_CACHE_KEY)
            .await
            .map_err(SalesforceError::Cache)?;
        if let Some(session) = cached
            && let (Some(token), Some(url)) = (
                session["access_token"].as_str(),
                session["instance_url"].as_str(),
            )
        {
            return Ok((token.to_owned(), url.to_owned()));
        }
        let password = format!("{}{}", self.config.password, self.config.security_token);
        let response = PendingRequest::new()
            .accept_json()
            .post(format!(
                "{}/services/oauth2/token",
                self.config.login_url.trim_end_matches('/')
            ))
            .form([
                ("grant_type", "password"),
                ("client_id", self.config.client_id.as_str()),
                ("client_secret", self.config.client_secret.as_str()),
                ("username", self.config.username.as_str()),
                ("password", password.as_str()),
            ])
            .send()
            .await
            .map_err(SalesforceError::Http)?;
        let body: Value = response.json().unwrap_or(Value::Null);
        if response.failed() {
            return Err(api_error(response.status().as_u16(), body));
        }
        let token = body["access_token"].as_str().unwrap_or_default().to_owned();
        let url = body["instance_url"].as_str().unwrap_or_default().to_owned();
        laravel::cache::put(
            SESSION_CACHE_KEY,
            &json!({ "access_token": token, "instance_url": url }),
            2.hours(),
        )
        .await
        .map_err(SalesforceError::Cache)?;
        Ok((token, url))
    }

    /// Any call under `/services/data/<version>`; `body` is sent as JSON. Answers without a body
    /// (`204` on update/delete) come back as `Value::Null`.
    pub async fn request(
        &self,
        method: &str,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<Value> {
        let path = format!("/services/data/{}{path}", self.config.api_version);
        for attempt in 0..2 {
            let (token, instance_url) = self.session().await?;
            let http = PendingRequest::new()
                .base_url(instance_url.trim_end_matches('/'))
                .token(&token)
                .accept_json();
            let mut request = match method {
                "POST" => http.post(&path),
                "PATCH" => http.patch(&path),
                "DELETE" => http.delete(&path),
                _ => http.get(&path),
            }
            .query(query.to_vec());
            if let Some(body) = body {
                request = request.json(body);
            }
            let response = request.send().await.map_err(SalesforceError::Http)?;
            let status = response.status().as_u16();
            if status == 401 && attempt == 0 {
                laravel::cache::forget(SESSION_CACHE_KEY)
                    .await
                    .map_err(SalesforceError::Cache)?;
                continue;
            }
            let body: Value = response.json().unwrap_or(Value::Null);
            if response.failed() {
                return Err(api_error(status, body));
            }
            return Ok(body);
        }
        unreachable!("the second attempt always returns")
    }

    /// A SOQL query (`SELECT Id, Name FROM Account LIMIT 10`).
    pub async fn query(&self, soql: &str) -> Result<Value> {
        self.request("GET", "/query", &[("q", soql)], None).await
    }

    /// A SOSL search (`FIND {Acme} IN NAME FIELDS RETURNING Account(Id, Name)`).
    pub async fn search(&self, sosl: &str) -> Result<Value> {
        self.request("GET", "/search", &[("q", sosl)], None).await
    }

    /// One sObject type (`Account`, `Contact`, `Lead`, `My_Object__c`, ...).
    #[must_use]
    pub const fn sobject<'a>(&'a self, name: &'a str) -> SObject<'a> {
        SObject { client: self, name }
    }
}

/// Records of one sObject type.
pub struct SObject<'a> {
    client: &'a Salesforce,
    name: &'a str,
}

#[allow(clippy::missing_errors_doc)]
impl SObject<'_> {
    /// A record, optionally with only some `fields`.
    pub async fn find(&self, id: &str, fields: &[&str]) -> Result<Value> {
        let fields = fields.join(",");
        let query: &[(&str, &str)] = if fields.is_empty() {
            &[]
        } else {
            &[("fields", &fields)]
        };
        self.client
            .request("GET", &format!("/sobjects/{}/{id}", self.name), query, None)
            .await
    }

    /// Answers `{"id": "...", "success": true, "errors": []}`.
    pub async fn create(&self, data: &Value) -> Result<Value> {
        self.client
            .request("POST", &format!("/sobjects/{}", self.name), &[], Some(data))
            .await
    }

    pub async fn update(&self, id: &str, data: &Value) -> Result<()> {
        self.client
            .request(
                "PATCH",
                &format!("/sobjects/{}/{id}", self.name),
                &[],
                Some(data),
            )
            .await
            .map(drop)
    }

    pub async fn delete(&self, id: &str) -> Result<()> {
        self.client
            .request(
                "DELETE",
                &format!("/sobjects/{}/{id}", self.name),
                &[],
                None,
            )
            .await
            .map(drop)
    }

    /// Fields, relationships and metadata of the type.
    pub async fn describe(&self) -> Result<Value> {
        self.client
            .request(
                "GET",
                &format!("/sobjects/{}/describe", self.name),
                &[],
                None,
            )
            .await
    }
}

/// Reads `SALESFORCE_*` and registers a shared [`Salesforce`] (`Inject<Salesforce>`).
pub struct SalesforceServiceProvider;

impl ServiceProvider for SalesforceServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        let defaults = SalesforceConfig::default();
        let filled = |key: &str| env.get::<String>(key).filter(|v| !v.is_empty());
        config.set(SalesforceConfig {
            login_url: filled("SALESFORCE_LOGIN_URL").unwrap_or(defaults.login_url),
            client_id: filled("SALESFORCE_CLIENT_ID").unwrap_or_default(),
            client_secret: filled("SALESFORCE_CLIENT_SECRET").unwrap_or_default(),
            username: filled("SALESFORCE_USERNAME").unwrap_or_default(),
            password: filled("SALESFORCE_PASSWORD").unwrap_or_default(),
            security_token: filled("SALESFORCE_SECURITY_TOKEN").unwrap_or_default(),
            api_version: filled("SALESFORCE_API_VERSION").unwrap_or(defaults.api_version),
        });
    }

    fn register(&self, app: &mut Registrar) {
        let config = app.config().section::<SalesforceConfig>().clone();
        app.instance(Salesforce::new(config));
    }
}
