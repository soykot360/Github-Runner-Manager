use super::*;
use crate::archive::tests::{Item, tar_gz};
use crate::testserver::{Server, reply};
use std::fs;
use tar::EntryType::{Directory, Regular, Symlink};

fn platform(os: &str, arch: &str) -> Platform {
    Platform { os: os.into(), arch: arch.into(), ubuntu: if os == "linux" { "24.04".into() } else { String::new() } }
}

/// Serves each address with its fixed answer.
async fn publisher(routes: Vec<(String, String)>) -> (Server, Web) {
    let server = Server::start(move |r| match routes.iter().find(|(url, _)| url == r.header("x-url")) {
        Some((_, body)) => reply(200, body.clone()),
        None => reply(404, ""),
    })
    .await;
    let web = Web::to(&server);
    (server, web)
}

#[test]
fn versions() {
    for (version, spec, want) in
        [("22.1.3", "22", true), ("22.1.3", "22.1", true), ("22.10.0", "22.1", false), ("22.1.3", "v22.1.3", true), ("3.12.2", "", true)]
    {
        assert_eq!(matches(version, spec), want, "{version} {spec}");
    }
    let all = ["1.9.9", "1.10.0", "1.2.0"].map(String::from);
    assert_eq!(newest(&all, "1").unwrap(), "1.10.0");
    assert_eq!(newest(&all, "2").unwrap_err().to_string(), "no published version matches \"2\"");
    for (spec, ok) in [("22.x", false), ("22.1", true), ("lts", true), ("v22", true), ("", true), ("1..2", false), ("-1", false), ("21.0.5-11.0.LTS", true), ("21-..", false), ("21-a/b", false)] {
        assert_eq!(valid_spec(spec).is_ok(), ok, "{spec}");
    }
    assert_eq!(Tool::lookup("ruby").unwrap_err().to_string(), "unknown toolchain \"ruby\"; choose dotnet, go, java, node, python");
}

#[test]
fn extraction_stays_inside() {
    let dir = tempfile::tempdir().unwrap();
    let stop = CancellationToken::new();
    let good = [
        Item("node-v1/", Directory, ""),
        Item("node-v1/bin/node", Regular, "#!"),
        Item("node-v1/bin/npm", Symlink, "../lib/npm.js"),
        Item("node-v1/lib/npm.js", Regular, "x"),
    ];
    let dest = dir.path().join("good");
    extract(&stop, &tar_gz(dir.path(), &good), "tar.gz", 1, &dest).unwrap();
    assert_eq!(fs::read_to_string(dest.join("bin/node")).unwrap(), "#!");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(dest.join("bin/node")).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(fs::read_link(dest.join("bin/npm")).unwrap(), Path::new("../lib/npm.js"));
    }
    for bad in [
        Item("x/bin/evil", Symlink, "../../../etc/passwd"),
        Item("x/bin/evil", Symlink, "/etc/passwd"),
        Item("x/bin/evil", Symlink, "a/../../../b"),
        Item("../escape", Regular, "x"),
    ] {
        let name = format!("{} -> {}", bad.0, bad.2);
        let dest = dir.path().join("bad");
        assert!(extract(&stop, &tar_gz(dir.path(), &[bad]), "tar.gz", 1, &dest).is_err(), "accepted {name}");
        assert!(!dest.exists(), "{name} left files behind");
    }
}

#[tokio::test]
async fn node_catalog_and_verified_download() {
    let archive = "node archive bytes";
    let sum: String = aws_lc_rs::digest::digest(&SHA256, archive.as_bytes()).as_ref().iter().map(|b| format!("{b:02x}")).collect();
    let (_server, web) = publisher(vec![
        ("https://nodejs.org/dist/index.json".into(), r#"[{"version":"v22.2.0","lts":false,"files":["linux-x64","osx-arm64-tar"]},{"version":"v20.12.1","lts":"Iron","files":["linux-x64","osx-arm64-tar"]},{"version":"v20.11.0","lts":"Iron","files":["linux-x64"]}]"#.into()),
        ("https://nodejs.org/dist/v20.12.1/SHASUMS256.txt".into(), format!("{sum}  node-v20.12.1-darwin-arm64.tar.gz\n")),
        ("https://nodejs.org/dist/v20.12.1/node-v20.12.1-darwin-arm64.tar.gz".into(), archive.into()),
    ])
    .await;
    let mac = platform("darwin", "arm64");
    assert_eq!(Tool::Node.versions_from(&web, &mac).await.unwrap(), ["22.2.0", "20.12.1"]);
    let mut artifact = Tool::Node.resolve_from(&web, "lts", &mac).await.unwrap();
    assert_eq!((artifact.version.as_str(), artifact.arch.as_str(), artifact.strip), ("20.12.1", "arm64", 1));
    let dir = tempfile::tempdir().unwrap();
    let path = download_from(&web, &artifact, dir.path()).await.unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), archive);
    fs::remove_file(path).unwrap();
    artifact.size = 5; // longer than its publisher says
    assert!(download_from(&web, &artifact, dir.path()).await.unwrap_err().to_string().contains("does not match"));
    artifact.size = 0;
    artifact.sha256 = "0".repeat(64);
    assert!(download_from(&web, &artifact, dir.path()).await.unwrap_err().to_string().contains("does not match"));
    artifact.sha256.clear();
    assert!(download_from(&web, &artifact, dir.path()).await.unwrap_err().to_string().contains("no digest"));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0, "a refused download was kept");
}

#[tokio::test]
async fn go_catalog() {
    let index = format!(
        r#"[{{"version":"go1.23.1","stable":true,"files":[{{"filename":"go1.23.1.linux-amd64.tar.gz","os":"linux","arch":"amd64","sha256":"{}","size":5,"kind":"archive"}}]}},{{"version":"go1.24rc1","stable":false,"files":[]}}]"#,
        "a".repeat(64)
    );
    let (_server, web) = publisher(vec![("https://go.dev/dl/?mode=json&include=all".into(), index)]).await;
    let linux = platform("linux", "amd64");
    let artifact = Tool::Go.resolve_from(&web, "1.23", &linux).await.unwrap();
    assert_eq!((artifact.version.as_str(), artifact.size, artifact.arch.as_str()), ("1.23.1", 5, "x64"));
    assert_eq!(artifact.url, "https://go.dev/dl/go1.23.1.linux-amd64.tar.gz");
    assert!(Tool::Go.resolve_from(&web, "1.24", &linux).await.is_err(), "unstable releases are not offered");
}

/// GHRUNNER_TEST_NETWORK=1 resolves every catalog against the real publishers.
#[tokio::test]
async fn published_catalogs() {
    if std::env::var_os("GHRUNNER_TEST_NETWORK").is_none() {
        return;
    }
    let mut checks = tokio::task::JoinSet::new();
    for (os, arch) in [("linux", "amd64"), ("darwin", "arm64"), ("windows", "amd64")] {
        for tool in Tool::ALL {
            checks.spawn(async move {
                let artifact = tool.resolve("latest", &platform(os, arch)).await.map_err(|e| format!("{tool:?} {os}: {e:#}"))?;
                println!("{}", serde_json::to_string(&artifact).unwrap());
                if artifact.sha256.len() == 64 || artifact.sha512.len() == 128 { Ok(()) } else { Err(format!("{tool:?} {os}: no digest")) }
            });
        }
    }
    let failed: Vec<_> = checks.join_all().await.into_iter().filter_map(Result::err).collect();
    assert!(failed.is_empty(), "{failed:#?}");
}
