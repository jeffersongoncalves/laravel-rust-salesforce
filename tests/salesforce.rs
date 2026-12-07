use laravel::config::Env;
use laravel::http::client;
use laravel::testing::prelude::*;
use laravel_rust_salesforce::{Salesforce, SalesforceConfig, SalesforceError};
use serde_json::{Value, json};

fn salesforce() -> Salesforce {
    Salesforce::new(SalesforceConfig {
        client_id: "cid".into(),
        client_secret: "csec".into(),
        username: "ann@acme.com".into(),
        password: "pass".into(),
        security_token: "TOK".into(),
        ..SalesforceConfig::default()
    })
}

fn app() -> Application {
    Application::configure()
        .replace_env(Env::from_iter([("CACHE_STORE", "memory")]))
        .create()
}

fn token() -> Value {
    json!({ "access_token": "00D!tok", "instance_url": "https://acme.my.salesforce.com" })
}

#[tokio::test]
async fn signs_in_once_and_calls_the_api() {
    app()
        .scope(async || {
            let http = client::fake()
                .with("login.salesforce.com/*", token())
                .with("*/query*", json!({ "totalSize": 1, "records": [{ "Id": "001" }] }))
                .with("*/sobjects/Account", json!({ "id": "001", "success": true }))
                .with("*", client::response().status(204));
            let salesforce = salesforce();
            let result = salesforce.query("SELECT Id FROM Account").await?;
            assert_eq!(result["totalSize"], 1);
            salesforce.sobject("Account").create(&json!({ "Name": "Acme" })).await?;
            salesforce.sobject("Account").update("001", &json!({ "Name": "Acme Inc" })).await?;

            let sent = http.sent();
            assert_eq!(sent.len(), 4, "one sign-in, then cached");
            assert_eq!(sent[0].url(), "https://login.salesforce.com/services/oauth2/token");
            assert_eq!(
                sent[0].body(),
                b"grant_type=password&client_id=cid&client_secret=csec&username=ann%40acme.com&password=passTOK"
            );
            assert_eq!(
                sent[1].url(),
                "https://acme.my.salesforce.com/services/data/v59.0/query?q=SELECT+Id+FROM+Account"
            );
            assert_eq!(sent[1].header("authorization"), Some("Bearer 00D!tok"));
            assert_eq!(sent[2].json::<Value>().unwrap(), json!({ "Name": "Acme" }));
            assert_eq!(sent[3].method(), "PATCH");
            assert_eq!(sent[3].url(), "https://acme.my.salesforce.com/services/data/v59.0/sobjects/Account/001");
            Ok::<(), laravel::Error>(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn signs_in_again_after_a_401() {
    app()
        .scope(async || {
            let http = client::fake()
                .with("login.salesforce.com/*", token())
                .with(
                    "*/describe",
                    client::sequence()
                        .push(client::response().status(401).json(json!([{ "errorCode": "INVALID_SESSION_ID", "message": "Session expired" }])))
                        .push(json!({ "name": "Contact" })),
                );
            let described = salesforce().sobject("Contact").describe().await?;
            assert_eq!(described["name"], "Contact");
            let urls: Vec<String> = http.sent().iter().map(|r| r.url().to_owned()).collect();
            assert_eq!(urls.iter().filter(|u| u.contains("oauth2/token")).count(), 2);
            Ok::<(), laravel::Error>(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn reports_errors() {
    app()
        .scope(async || {
            let _http = client::fake().with(
                "*",
                client::response()
                    .status(400)
                    .json(json!({ "error": "invalid_grant", "error_description": "authentication failure" })),
            );
            match salesforce().query("SELECT Id FROM Lead").await {
                Err(SalesforceError::Api { status, message, .. }) => {
                    assert_eq!((status, message.as_str()), (400, "authentication failure"));
                }
                other => panic!("{other:?}"),
            }
            Ok::<(), laravel::Error>(())
        })
        .await
        .unwrap();
}
