use super::access::access_status;
use super::*;
use crate::testserver::{Reply, Request, Server, reply};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

const RUNNER_TOKEN: &str = r#"{"token":"short-lived-fixture","expires_at":"2099-12-01T14:00:00Z"}"#;

async fn serve(handler: impl Fn(&Request) -> Reply + Send + Sync + 'static) -> (Server, Client) {
    let server = Server::start(handler).await;
    let mut client = Client::new("fixture").unwrap();
    client.base = server.url.clone();
    client.retry_delay = Duration::ZERO;
    (server, client)
}

/// Generated for these tests; it belongs to no GitHub App.
fn test_key() -> AppKey {
    use aws_lc_rs::encoding::AsDer;
    use aws_lc_rs::rsa::KeySize;
    use base64::{Engine, engine::general_purpose::STANDARD};
    let pair = KeyPairFixture::generate(KeySize::Rsa2048).unwrap();
    let der: aws_lc_rs::encoding::Pkcs8V1Der = pair.as_der().unwrap();
    AppKey::parse(STANDARD.encode(der.as_ref()).as_bytes()).unwrap()
}
use aws_lc_rs::rsa::KeyPair as KeyPairFixture;

#[test]
fn runner_endpoints() {
    for (scope, target, want) in [
        ("repo", "owner/project", "/repos/owner/project/actions/runners"),
        ("org", "company", "/orgs/company/actions/runners"),
        ("repo", "owner/../project", ""),
        ("org", "../evil", ""),
        ("repo", "owner/project?x=y", ""),
        ("enterprise", "example-group", ""),
    ] {
        assert_eq!(runner_endpoint(scope, target).unwrap_or_default(), want, "{scope} {target}");
    }
}

#[tokio::test]
async fn gets_and_rejects_redirects() {
    let other = Server::start(|_| reply(200, "{}")).await;
    let destination = other.url.clone();
    let (server, client) = serve(move |r| match r.path.as_str() {
        "/redirect" => Reply(302, vec![("Location", destination.clone())], String::new()),
        _ => reply(200, r#"{"login":"example","id":7}"#),
    })
    .await;
    assert_eq!(client.get::<User>("/user").await.unwrap(), User { login: "example".into(), id: 7 });
    assert!(client.get::<User>("/redirect").await.is_err());
    assert!(other.requests().is_empty(), "the redirect was followed");
    assert!(client.get::<User>("//evil.example").await.is_err());
    let seen = server.requests();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].header("authorization"), "Bearer fixture");
    assert_eq!(seen[0].header("user-agent"), "GitHub-Runner-Manager");
}

#[tokio::test]
async fn runner_groups_and_token_requests() {
    let (server, client) = serve(|r| match (r.method.as_str(), r.path.as_str()) {
        ("GET", "/orgs/example/actions/runner-groups") => reply(
            200,
            r#"{"total_count":1,"runner_groups":[{"id":7,"name":"Restricted","visibility":"selected","default":false,"allows_public_repositories":false}]}"#,
        ),
        ("POST", "/repos/example/project/actions/runners/registration-token") => reply(201, RUNNER_TOKEN),
        ("POST", "/repos/example/project/actions/runners/remove-token") => reply(403, r#"{"message":"sensitive-response-fixture"}"#),
        _ => reply(404, ""),
    })
    .await;
    let groups = client.runner_groups("org", "example").await.unwrap();
    assert_eq!((groups.len(), groups[0].id, groups[0].name.as_str(), groups[0].visibility.as_str()), (1, 7, "Restricted", "selected"));
    assert!(server.requests()[0].query.contains("per_page=100"));
    assert!(client.runner_groups("enterprise", "example-group").await.is_err());

    let token = client.registration_token("repo", "example/project").await.unwrap();
    assert_eq!(token.value(), "short-lived-fixture");
    for shown in [serde_json::to_string(&token).unwrap(), format!("{token}"), format!("{token:?}")] {
        assert!(!shown.contains(token.value()), "token leaked: {shown}");
    }
    let refused = client.removal_token("repo", "example/project").await.unwrap_err();
    assert!(!format!("{refused:?}").contains("sensitive-response-fixture"));
}

#[test]
fn enterprise_hosts_are_refused() {
    for host in ["ghe.example.com", "octo.ghe.com"] {
        let error = Client::new_for_host("token", host).err().unwrap().to_string();
        assert!(error.contains("never contacts"), "{error}");
        assert!(legacy_host(host));
    }
    for host in ["", "github.com"] {
        assert_eq!(Client::new_for_host("token", host).unwrap().base, API);
    }
    assert!(!legacy_host("github.com") && !legacy_host("bad_host"));
}

#[tokio::test]
async fn inspects_a_runner() {
    let (server, client) = serve(|r| match r.path.as_str() {
        "/orgs/example/actions/runners/42" => reply(
            200,
            r#"{"id":42,"name":"build-east","os":"linux","status":"online","busy":true,"version":null,"labels":[{"id":1,"name":"X64","type":"read-only"},{"id":17,"name":"gpu","type":"custom"}]}"#,
        ),
        "/orgs/example/actions/runners/43" => reply(200, r#"{"id":42,"name":"wrong-runner","status":"online"}"#),
        "/orgs/example/actions/runners/44" => reply(200, r#"{"id":44,"name":"no-labels","status":"online","labels":null}"#),
        _ => reply(404, ""),
    })
    .await;
    for id in ["0", "-1", "+42", "2/42", "9223372036854775808"] {
        assert!(client.inspect_runner("org", "example", id).await.is_err(), "accepted {id}");
    }
    assert!(server.requests().is_empty(), "an invalid runner ID reached GitHub");
    let runner = client.inspect_runner("org", "example", "42").await.unwrap();
    assert_eq!((runner.id, runner.busy, runner.status.as_str(), runner.labels.len()), (42, true, "online", 2));
    assert_eq!(runner.labels[1].kind, "custom");
    assert!(client.inspect_runner("org", "example", "43").await.is_err());
    assert!(client.inspect_runner("org", "example", "44").await.is_err());
}

#[tokio::test]
async fn runner_tokens_retry_server_errors() {
    // The last case: a refusal is not retried.
    for (statuses, calls, ok) in [(vec![502, 500, 201], 3, true), (vec![500, 500, 500, 201], 3, false), (vec![403, 201], 1, false)] {
        let count = AtomicUsize::new(0);
        let answers = statuses.clone();
        let (server, client) = serve(move |_| {
            let status = answers[count.fetch_add(1, Ordering::SeqCst)];
            reply(status, if status == 201 { RUNNER_TOKEN } else { "" })
        })
        .await;
        assert_eq!(client.removal_token("repo", "example/project").await.is_ok(), ok, "{statuses:?}");
        assert_eq!(server.requests().len(), calls, "{statuses:?}");
    }
}

#[test]
fn app_jwt_is_signed_and_short_lived() {
    use aws_lc_rs::signature::{RSA_PKCS1_2048_8192_SHA256, UnparsedPublicKey};
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let key = test_key();
    let now = jiff::Timestamp::from_second(1_800_000_000).unwrap();
    let token = App::new(42, key.clone()).jwt(now).unwrap();
    let (unsigned, signature) = token.rsplit_once('.').unwrap();
    UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, key.public_key())
        .verify(unsigned.as_bytes(), &URL_SAFE_NO_PAD.decode(signature).unwrap())
        .expect("signature");
    let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(unsigned.split_once('.').unwrap().1).unwrap()).unwrap();
    let (iat, exp) = (claims["iat"].as_i64().unwrap(), claims["exp"].as_i64().unwrap());
    assert_eq!(claims["iss"], "42");
    assert!(exp - iat <= 600 && iat <= now.as_second());
    assert!(App::new(0, key).jwt(now).is_err());
}

#[test]
fn app_key_forms() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let key = test_key();
    let pem = format!("-----BEGIN RSA PRIVATE KEY-----\n{}\n-----END RSA PRIVATE KEY-----\n", key.encode());
    for (form, data) in [("vault", key.encode()), ("pkcs1", pem)] {
        assert_eq!(AppKey::parse(data.as_bytes()).unwrap_or_else(|e| panic!("{form}: {e}")).encode(), key.encode());
    }
    assert!(STANDARD.decode(key.encode()).unwrap().len() < 1300, "too large for Windows Credential Manager");
    assert!(AppKey::parse(b"ghp_notakey").is_err());
}

#[tokio::test]
async fn installation_token_is_cached_and_used() {
    let expires = jiff::Timestamp::now() + jiff::SignedDuration::from_hours(1);
    let server = Server::start(move |r| match (r.method.as_str(), r.path.as_str()) {
        ("POST", "/app/installations/7/access_tokens") => reply(201, format!(r#"{{"token":"ghs_installation","expires_at":"{expires}"}}"#)),
        ("GET", "/repos/o/r/actions/runners") => reply(200, r#"{"total_count":0,"runners":[]}"#),
        _ => reply(404, ""),
    })
    .await;
    let mut app = App::new(1, test_key());
    app.base = server.url.clone();
    let client = app.installation(7, User { login: "octo-org".into(), id: 0 }, "Organization").unwrap();
    for _ in 0..3 {
        client.get::<Value>("/repos/o/r/actions/runners").await.unwrap();
    }
    let seen = server.requests();
    let (minted, used): (Vec<_>, Vec<_>) = seen.iter().partition(|r| r.method == "POST");
    assert_eq!((minted.len(), used.len()), (1, 3));
    assert_eq!(minted[0].header("authorization").matches('.').count(), 2, "not signed with the App JWT");
    assert!(used.iter().all(|r| r.header("authorization") == "Bearer ghs_installation"));
    assert_eq!(client.organizations().await.unwrap()[0]["login"], "octo-org");
}

#[tokio::test]
async fn access_probes_are_read_only_and_do_not_assume_write() {
    let (server, client) = serve(|r| match r.path.as_str() {
        "/user" => Reply(200, vec![("GitHub-Authentication-Token-Expiration", "2027-01-01 00:00:00 UTC".into())], r#"{"id":1,"login":"tester"}"#.into()),
        "/repos/acme/project" => reply(200, r#"{"id":2}"#),
        "/repos/acme/project/actions/runners" => Reply(200, vec![("X-Accepted-GitHub-Permissions", "administration=read".into())], String::new()),
        _ => reply(404, ""),
    })
    .await;
    let report = client.validate_access("repo", "acme", "project").await.unwrap();
    assert_eq!((report.user.login.as_str(), report.expires_at.as_str()), ("tester", "2027-01-01T00:00:00Z"));
    let found: Vec<_> = report.capabilities.iter().map(|c| (c.status.as_str(), c.required.as_str())).collect();
    assert_eq!(found.len(), 5);
    assert_eq!(found[2], ("available", "administration=read"));
    assert_eq!(found[3].0, "unverified");
    assert!(server.requests().iter().all(|r| r.method == "GET"));
}

#[test]
fn classifies_refusals() {
    for (status, header, body, want) in [
        (401, None, "", "invalid_credential"),
        (403, Some(("x-github-sso", "required; url=https://example.invalid")), "", "sso_required"),
        (403, Some(("x-ratelimit-remaining", "0")), "", "rate_limited"),
        (403, None, r#"{"message":"The token is awaiting organization approval"}"#, "organization_approval_required"),
        (403, None, r#"{"message":null}"#, "missing_permission"),
        (404, None, "", "missing_or_hidden"),
        (500, None, "", "unverified"),
    ] {
        let mut headers = HeaderMap::new();
        if let Some((name, value)) = header {
            headers.insert(name, value.parse().unwrap());
        }
        assert_eq!(access_status(StatusCode::from_u16(status).unwrap(), &headers, body.as_bytes()), want, "{status} {body}");
    }
}

#[tokio::test]
async fn identity_reports_limited_discovery() {
    let (_server, client) = serve(|r| match r.path.as_str() {
        "/user" => reply(200, r#"{"id":1,"login":"tester"}"#),
        "/user/repos" => reply(200, "[]"),
        "/user/orgs" => reply(403, ""),
        _ => reply(404, ""),
    })
    .await;
    let report = client.validate_access("identity", "", "").await.unwrap();
    assert_eq!(report.capabilities[1].status, "available");
    assert_eq!(report.capabilities[2].status, "missing_permission");
}

#[tokio::test]
async fn manages_runners() {
    let (server, client) = serve(|r| match r.path.as_str() {
        "/repos/o/r/actions/runners/5/labels" => {
            reply(200, r#"{"labels":[{"id":1,"name":"self-hosted","type":"read-only"},{"id":2,"name":"gpu","type":"custom"}]}"#)
        }
        "/repos/o/app" => reply(200, r#"{"id":99}"#),
        "/repos/o/r/actions/runs" => reply(200, r#"{"workflow_runs":[{"id":3}]}"#),
        "/orgs/acme/repos" => reply(200, r#"[{"full_name":"o/r"},{"full_name":"o/off"},{"full_name":"o/new"},{"full_name":"../x"}]"#),
        "/orgs/none/repos" => reply(200, "[]"),
        "/orgs/closed/repos" => reply(200, r#"[{"full_name":"o/off"}]"#),
        "/repos/o/off/actions/runs" => reply(404, "{}"),
        "/repos/o/new/actions/runs" => reply(200, r#"{"workflow_runs":[{"id":4}]}"#),
        "/repos/o/new/actions/runs/4/jobs" => reply(200, r#"{"jobs":[{"id":18,"runner_name":"mine","started_at":"2026-12-05T10:00:00Z"}]}"#),
        "/repos/o/r/actions/runs/3/jobs" => reply(
            200,
            r#"{"jobs":[{"id":8,"runner_name":"mine","conclusion":null,"html_url":"https://github.com/o/r/actions/runs/3/job/8"},{"id":9,"runner_name":"other"}]}"#,
        ),
        _ => reply(204, ""),
    })
    .await;
    let labels = client.set_labels("repo", "o/r", "5", &["gpu".into()]).await.unwrap();
    assert_eq!((labels.len(), labels[0].kind.as_str()), (2, "read-only"));
    assert!(client.set_labels("repo", "o/r", "5", &["bad label".into()]).await.is_err());
    client.delete_runner("org", "acme", "5").await.unwrap();
    assert!(client.delete_runner("org", "acme", "05").await.is_err(), "non-canonical runner ID accepted");
    client.set_group_membership("org", "acme", 4, 5, false).await.unwrap();
    assert!(client.set_group_membership("repo", "o/r", 4, 5, true).await.is_err());
    client.set_group_repository("acme", 4, "o/app", true).await.unwrap();
    let jobs = client.runner_jobs("o/r", "mine", 0).await.unwrap();
    assert_eq!((jobs.len(), jobs[0].id, jobs[0].url.is_empty()), (1, 8, false));
    // Of an organization: the repositories that can be read count, newest job first.
    let jobs = client.organization_jobs("acme", "mine", 10).await.unwrap();
    assert_eq!(jobs.iter().map(|job| job.id).collect::<Vec<_>>(), [18, 8]);
    assert!(client.organization_jobs("none", "mine", 10).await.unwrap().is_empty());
    assert!(client.organization_jobs("closed", "mine", 10).await.is_err());
    assert!(client.organization_jobs("a/b", "mine", 10).await.is_err());
    let calls: Vec<_> = server.requests().iter().map(|r| format!("{} {} {}", r.method, r.path, r.body)).collect();
    for want in [
        r#"PUT /repos/o/r/actions/runners/5/labels {"labels":["gpu"]}"#,
        "DELETE /orgs/acme/actions/runners/5 ",
        "DELETE /orgs/acme/actions/runner-groups/4/runners/5 ",
        "GET /repos/o/app ",
        "PUT /orgs/acme/actions/runner-groups/4/repositories/99 ",
    ] {
        assert!(calls.iter().any(|c| c == want), "missing {want} in {calls:?}");
    }
    assert!(required_permission("enterprise").is_empty() && !required_permission("org").is_empty());
}

#[tokio::test]
async fn workflow_operations() {
    let (server, client) = serve(|r| match format!("{} {}", r.method, r.path).as_str() {
        "GET /repos/acme/app/actions/runs" => {
            reply(200, r#"{"workflow_runs":[{"id":7,"status":"in_progress","conclusion":null,"head_branch":"main","display_title":"probe x1"}]}"#)
        }
        "POST /repos/acme/app/actions/workflows/build.yml/dispatches" => reply(200, r#"{"workflow_run_id":42}"#),
        "POST /repos/acme/app/actions/workflows/legacy.yml/dispatches" => reply(204, ""),
        "POST /repos/acme/app/actions/runs/7/cancel" => reply(202, ""),
        "POST /repos/acme/app/actions/runs/7/rerun-failed-jobs" => reply(201, ""),
        _ => reply(404, ""),
    })
    .await;
    let runs = client.workflow_runs("acme/app", "in_progress", 5).await.unwrap();
    assert_eq!((runs.len(), runs[0].id, runs[0].title.as_str()), (1, 7, "probe x1"));
    assert_eq!(server.requests()[0].query, "per_page=5&status=in_progress");
    let inputs = BTreeMap::from([("target".to_string(), "prod".to_string())]);
    assert_eq!(client.dispatch_workflow("acme/app", "build.yml", "main", &inputs).await.unwrap(), 42);
    assert_eq!(server.requests()[1].body, r#"{"ref":"main","inputs":{"target":"prod"}}"#);
    let none = BTreeMap::new();
    assert_eq!(client.dispatch_workflow("acme/app", "legacy.yml", "main", &none).await.unwrap(), 0);
    client.cancel_run("acme/app", 7).await.unwrap();
    client.rerun_run("acme/app", 7, true).await.unwrap();
    for (workflow, git_ref) in [("../x.yml", "main"), ("build.yml", "a..b"), ("build.sh", "main")] {
        assert!(client.dispatch_workflow("acme/app", workflow, git_ref, &none).await.is_err(), "accepted {workflow} {git_ref}");
    }
    assert!(client.cancel_run("acme/app", 0).await.is_err());
    assert_eq!(server.requests().len(), 5, "invalid requests reached GitHub");
}

#[tokio::test]
async fn lists_every_page() {
    let (server, client) = serve(|r| {
        let count = if r.query.ends_with("page=1") { 100 } else { 3 };
        reply(200, format!(r#"{{"runners":[{}]}}"#, vec![r#"{"id":1}"#; count].join(",")))
    })
    .await;
    assert_eq!(client.list("/orgs/o/actions/runners", true).await.unwrap().len(), 103);
    assert_eq!(server.requests().len(), 2);
    assert!(client.list("/orgs/o/actions/runners", false).await.is_err());
}
