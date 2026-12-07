![Laravel Rust Salesforce](banners/laravel-rust-salesforce.png)

# Laravel Rust Salesforce

[![Release](https://img.shields.io/github/v/release/jeffersongoncalves/laravel-rust-salesforce?style=flat-square)](https://github.com/jeffersongoncalves/laravel-rust-salesforce/releases)
[![Tests](https://img.shields.io/github/actions/workflow/status/jeffersongoncalves/laravel-rust-salesforce/tests.yml?branch=main&label=tests&style=flat-square)](https://github.com/jeffersongoncalves/laravel-rust-salesforce/actions/workflows/tests.yml)
[![License](https://img.shields.io/github/license/jeffersongoncalves/laravel-rust-salesforce?style=flat-square)](LICENSE.md)

[Salesforce](https://www.salesforce.com/) REST API client for [Laravel for Rust](https://laravel.com/rust): SOQL queries, SOSL search and sObject CRUD. Signs in with the OAuth username-password flow, caches the session (token + instance URL) for two hours, and signs in again once when the API answers 401.

Rust port of [jeffersongoncalves/laravel-salesforce](https://github.com/jeffersongoncalves/laravel-salesforce). Same flow and cache key (`salesforce.access_token`); failures are `Err` with Salesforce's status and message.

> Laravel for Rust is in beta (0.x). This crate follows it and may break with it until 1.0.

## Installation

```toml
[dependencies]
laravel-rust-salesforce = { git = "https://github.com/jeffersongoncalves/laravel-rust-salesforce" }
```

```rust
providers.add(laravel_rust_salesforce::SalesforceServiceProvider);
```

| Env | Default | |
|---|---|---|
| `SALESFORCE_CLIENT_ID` | empty | Connected app consumer key |
| `SALESFORCE_CLIENT_SECRET` | empty | Connected app consumer secret |
| `SALESFORCE_USERNAME` | empty | |
| `SALESFORCE_PASSWORD` | empty | |
| `SALESFORCE_SECURITY_TOKEN` | empty | Appended to the password |
| `SALESFORCE_LOGIN_URL` | `https://login.salesforce.com` | `https://test.salesforce.com` for sandboxes |
| `SALESFORCE_API_VERSION` | `v59.0` | |

The session lives in the app's default cache store.

## Usage

```rust
use laravel::container::Inject;
use laravel_rust_salesforce::Salesforce;
use serde_json::json;

async fn crm(salesforce: Inject<Salesforce>) -> laravel::Result<()> {
    let accounts = salesforce.query("SELECT Id, Name FROM Account WHERE Industry = 'Retail' LIMIT 10").await?;
    let found = salesforce.search("FIND {Acme} IN NAME FIELDS RETURNING Account(Id, Name)").await?;

    let leads = salesforce.sobject("Lead");
    let created = leads.create(&json!({ "LastName": "Doe", "Company": "Acme" })).await?;
    let id = created["id"].as_str().unwrap_or_default();
    leads.update(id, &json!({ "Status": "Working - Contacted" })).await?;
    let lead = leads.find(id, &["Id", "Status"]).await?;
    Ok(())
}
```

| Call | |
|---|---|
| `query(soql)`, `search(sosl)` | |
| `sobject(name).find(id, fields)`, `.create(&data)`, `.update(id, &data)`, `.delete(id)`, `.describe()` | |
| `request(method, path, query, body)` | Anything else under `/services/data/<version>` |

## Errors

`Result<_, SalesforceError>`: `Api { status, message, body }` (also for a failed sign-in), `Http(..)`, `Cache(..)`.

## Testing

```bash
cargo test
```

## License

The MIT License (MIT). See [LICENSE](LICENSE.md).
