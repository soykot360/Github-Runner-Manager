//! Lets the runners of a user reach only chosen websites. The firewall keeps their user on this computer; this proxy,
//! which runs as another user, passes on what goes to a listed website. It reads names, never the encrypted content.
use super::request::Request;
use crate::json;
use anyhow::{Context, Result, bail};
use regex::Regex;
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::pin::pin;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

pub const MAX_SITES: usize = 200;
const PORT: u16 = 47813;
/// Who may reach what, by user ID.
pub(super) const RULES: &str = "/etc/github-runner-manager/sites.json";
const MAX_HEAD: usize = 32 << 10;
const PATIENCE: Duration = Duration::from_secs(30);
/// For one address of a website, before the next one.
const PATIENCE_EACH: Duration = Duration::from_secs(5);
const MAX_CONNECTIONS: usize = 2048;
/// So that one user can't keep the others waiting.
const MAX_OF_USER: usize = 512;

/// What GitHub says a runner needs for jobs, actions, caches, artifacts and packages.
const GITHUB: [&str; 6] = ["github.com", "*.github.com", "*.githubusercontent.com", "ghcr.io", "*.ghcr.io", "*.blob.core.windows.net"];

pub(super) type Rules = BTreeMap<i64, Vec<String>>;

/// The websites of a request, and GitHub's own.
pub(super) fn allowed(request: &Request) -> Vec<String> {
    let host = request.target.host.to_lowercase();
    let own = if ["", "github.com"].contains(&&*host) { vec![] } else { vec![format!("*.{host}"), host] };
    GITHUB.iter().map(|s| (*s).to_owned()).chain(own).chain(request.sites().unwrap_or_default().into_iter().map(str::to_owned)).collect()
}

pub(super) fn site_problems(request: &Request) -> Vec<String> {
    static SITE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\*\.)?([a-z0-9_]([a-z0-9_-]{0,61}[a-z0-9_])?\.)*[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?(:[1-9][0-9]{0,4})?$").unwrap());
    let Some(sites) = request.sites() else { return vec![] };
    let mut problems: Vec<String> = sites
        .iter()
        .filter(|site| site.len() > 253 || !SITE.is_match(site) || site.rsplit_once(':').is_some_and(|(_, port)| port.parse::<u16>().is_err()))
        .map(|site| format!("website {site:?}: use a name such as example.com, or *.example.com for everything below it"))
        .collect();
    if sites.len() > MAX_SITES {
        problems.push(format!("list at most {MAX_SITES} websites"));
    }
    if !request.is_restricted() {
        problems.push("the website limit needs the restricted profile, which also keeps jobs from the services that look up names for them".into());
    }
    if request.docker {
        problems.push("containers can't use the website limit; turn Docker off, or limit the ports instead".into());
    }
    if request.env.keys().any(|name| name.to_uppercase().ends_with("_PROXY")) {
        problems.push("the website limit is a proxy of its own; remove the proxy variables".into());
    }
    problems
}

/// Sends the runner and its jobs through the proxy; programs differ in which spelling they read.
pub(super) fn proxy_variables() -> BTreeMap<String, String> {
    let proxy = format!("http://127.0.0.1:{PORT}");
    let all = [("HTTP_PROXY", &*proxy), ("HTTPS_PROXY", &proxy), ("NO_PROXY", "localhost,127.0.0.1,::1")];
    all.into_iter().flat_map(|(name, value)| [name.to_owned(), name.to_lowercase()].map(|name| (name, value.to_owned()))).collect()
}

/// Whether one of the entries covers the host. Without a port an entry means the ports of the web.
fn covers(sites: &[String], host: &str, port: u16) -> bool {
    sites.iter().any(|site| {
        let (name, ports) = match site.rsplit_once(':') {
            Some((name, own)) => (name, own.parse() == Ok(port)),
            None => (site.as_str(), [80, 443].contains(&port)),
        };
        ports && match name.strip_prefix('*') {
            Some(end) => host.len() > end.len() && host.ends_with(end),
            None => host == name,
        }
    })
}

/// The user at the other end of a connection inside this computer. Many programs, such as those in .NET and Java, use
/// IPv6 sockets for IPv4 too, which only the table for those lists.
fn user_of(table: &str, peer: SocketAddrV4, own: SocketAddrV4) -> Option<i64> {
    let mapped = if table.contains("remote_address") { format!("{:016X}{:08X}", 0, u32::from_ne_bytes([0, 0, 255, 255])) } else { String::new() };
    let text = |address: SocketAddrV4| format!("{mapped}{:08X}:{:04X}", u32::from_ne_bytes(address.ip().octets()), address.port());
    let ends = [text(peer), text(own)];
    table.lines().map(|line| line.split_whitespace().collect::<Vec<_>>()).find(|f| f.len() > 7 && f[1] == ends[0] && f[2] == ends[1] && f[3] == "01")?[7].parse().ok()
}

/// What this connection may reach; none when its user has no rules.
async fn rules_for(client: &TcpStream) -> Result<Option<(i64, Vec<String>)>> {
    let (SocketAddr::V4(peer), SocketAddr::V4(own)) = (client.peer_addr()?, client.local_addr()?) else { return Ok(None) };
    let mut user = None;
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        user = user.or(user_of(&tokio::fs::read_to_string(table).await.unwrap_or_default(), peer, own));
    }
    let Some(user) = user else { return Ok(None) };
    let mut rules: Rules = json::decode(&tokio::fs::read(RULES).await?)?;
    Ok(rules.remove(&user).map(|sites| (user, sites)))
}

struct Asked {
    host: String,
    port: u16,
    /// What the website gets first; none for a tunnel.
    head: Option<Vec<u8>>,
}

/// Reads the head of a proxy request.
fn asked(head: &str) -> Option<Asked> {
    let (first, fields) = head.split_once("\r\n")?;
    let [method, address, version] = first.split(' ').collect::<Vec<_>>()[..] else { return None };
    let split = |authority: &str, port: u16| {
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, given)) => (host, given.parse().ok()?),
            None => (authority, port),
        };
        let host = host.strip_suffix('.').unwrap_or(host).to_lowercase();
        (!host.is_empty() && host.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))).then_some((host, port))
    };
    if method == "CONNECT" {
        let (host, port) = split(address, 443)?;
        return Some(Asked { host, port, head: None });
    }
    let rest = address.get(..7).filter(|s| s.eq_ignore_ascii_case("http://")).map(|_| &address[7..])?;
    let (authority, path) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
    let (host, port) = split(authority, 80)?;
    let slash = if path.starts_with('/') { "" } else { "/" };
    let mut new = format!("{method} {slash}{path} {version}\r\n");
    for field in fields.split("\r\n").filter(|f| !f.is_empty()) {
        let name = field.split(':').next().unwrap_or_default().trim().to_lowercase();
        if !["connection", "keep-alive", "host"].contains(&&*name) && !name.starts_with("proxy-") {
            new += &format!("{field}\r\n");
        }
    }
    new += &format!("Host: {authority}\r\nConnection: close\r\n\r\n"); // one website for each connection
    Some(Asked { host, port, head: Some(new.into_bytes()) })
}

async fn refuse(client: &mut TcpStream, status: &str, why: &str) -> Result<()> {
    let text = format!("GitHub Runner Manager: {why}\n");
    let answer = format!("HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
    Ok(client.write_all(answer.as_bytes()).await?)
}

/// Connects as browsers do: IPv4 gets its turn a moment after IPv6, so a network where one of them is dead costs no time.
async fn reach(host: &str, port: u16) -> Result<TcpStream> {
    first_of(tokio::net::lookup_host((host, port)).await?.collect()).await
}

async fn first_of(found: Vec<SocketAddr>) -> Result<TcpStream> {
    let (six, four): (Vec<_>, Vec<_>) = found.into_iter().partition(SocketAddr::is_ipv6);
    let wait = Duration::from_millis(if six.is_empty() { 0 } else { 250 });
    let one_by_one = async |addresses: Vec<SocketAddr>, wait| {
        tokio::time::sleep(wait).await;
        for address in addresses {
            if let Ok(Ok(site)) = tokio::time::timeout(PATIENCE_EACH, TcpStream::connect(address)).await {
                return Some(site);
            }
        }
        None
    };
    let (mut six, mut four) = (pin!(one_by_one(six, Duration::ZERO)), pin!(one_by_one(four, wait)));
    tokio::select! {
        Some(site) = &mut six => Ok(site),
        Some(site) = &mut four => Ok(site),
        else => bail!("none of its addresses answered"),
    }
}

async fn pass_on(mut client: TcpStream, rules: Option<(i64, Vec<String>)>) -> Result<()> {
    let mut data = Vec::with_capacity(4 << 10);
    let patience = tokio::time::Instant::now() + PATIENCE;
    let end = loop {
        if let Some(at) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        if data.len() > MAX_HEAD {
            return refuse(&mut client, "431 Request Header Fields Too Large", "the request is too long").await;
        }
        if tokio::time::timeout_at(patience, client.read_buf(&mut data)).await?? == 0 {
            return Ok(());
        }
    };
    let Some(asked) = std::str::from_utf8(&data[..end]).ok().and_then(asked) else {
        return refuse(&mut client, "400 Bad Request", "this is no proxy request").await;
    };
    let (host, port) = (asked.host.as_str(), asked.port);
    let Some((user, sites)) = rules else {
        return refuse(&mut client, "403 Forbidden", "this user has no list of websites").await;
    };
    if !covers(&sites, host, port) {
        eprintln!("user {user}: refused {host}:{port}"); // so a missing website is found in the journal
        return refuse(&mut client, "403 Forbidden", &format!("{host}:{port} is not one of the websites this runner may reach")).await;
    }
    let mut site = match tokio::time::timeout(PATIENCE, reach(host, port)).await {
        Ok(Ok(site)) => site,
        Ok(Err(e)) => return refuse(&mut client, "502 Bad Gateway", &format!("could not reach {host}: {e}")).await,
        Err(_) => return refuse(&mut client, "504 Gateway Timeout", &format!("{host} did not answer")).await,
    };
    match asked.head {
        Some(head) => site.write_all(&head).await?,
        None => client.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").await?,
    }
    site.write_all(&data[end..]).await?;
    copy_bidirectional(&mut client, &mut site).await?;
    Ok(())
}

/// What the system runs for as long as a runner has a list of websites.
pub async fn filter(cancel: &CancellationToken) -> Result<()> {
    if !cfg!(target_os = "linux") {
        bail!("the website limit needs Linux");
    }
    let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, PORT)).await {
        Err(e) if e.kind() == ErrorKind::AddrInUse => bail!("another program uses port {PORT}, which the website limit needs"),
        bound => bound.context("could not start the website limit")?,
    };
    let room = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let own: Arc<Mutex<BTreeMap<i64, Arc<Semaphore>>>> = Arc::default();
    loop {
        let place = room.clone().acquire_owned().await?;
        let client = tokio::select! {
            () = cancel.cancelled() => return Ok(()),
            accepted = listener.accept() => accepted,
        };
        let Ok((client, _)) = client else {
            tokio::time::sleep(Duration::from_millis(100)).await; // such as no free file descriptor
            continue;
        };
        let own = own.clone();
        tokio::spawn(async move {
            let _place = place;
            match rules_for(&client).await {
                Ok(rules) => {
                    let user = rules.as_ref().map_or(-1, |(user, _)| *user); // those without rules share one share
                    let share = own.lock().unwrap().entry(user).or_insert_with(|| Arc::new(Semaphore::new(MAX_OF_USER))).clone();
                    let Ok(_share) = share.try_acquire() else { return };
                    _ = pass_on(client, rules).await; // a connection either end cut is no news
                }
                Err(e) => eprintln!("could not read the rules: {e:#}"),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(sites: &[&str]) -> Vec<String> {
        sites.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn only_listed_websites_are_covered() {
        let sites = list(&["example.com", "*.npmjs.org", "build.lan:8443"]);
        for (host, port, want) in [
            ("example.com", 443, true),
            ("example.com", 80, true),
            ("example.com", 22, false),
            ("www.example.com", 443, false),
            ("badexample.com", 443, false),
            ("registry.npmjs.org", 443, true),
            ("a.b.npmjs.org", 443, true),
            ("npmjs.org", 443, false),
            ("evilnpmjs.org", 443, false),
            (".npmjs.org", 443, false),
            ("example.com.evil.net", 443, false),
            ("build.lan", 8443, true),
            ("build.lan", 443, false),
        ] {
            assert_eq!(covers(&sites, host, port), want, "{host}:{port}");
        }
    }

    #[test]
    fn proxy_requests_are_read() {
        let of = |head: &str| asked(head).map(|a| (a.host, a.port, a.head.map(|h| String::from_utf8(h).unwrap())));
        assert_eq!(of("CONNECT Example.COM.:443 HTTP/1.1\r\nHost: other\r\n\r\n"), Some(("example.com".into(), 443, None)));
        let plain = of("GET http://example.com:8080/a?b HTTP/1.1\r\nHost: evil.net\r\nProxy-Authorization: x\r\nConnection: keep-alive\r\nAccept: */*\r\n\r\n");
        let head = "GET /a?b HTTP/1.1\r\nAccept: */*\r\nHost: example.com:8080\r\nConnection: close\r\n\r\n";
        assert_eq!(plain, Some(("example.com".into(), 8080, Some(head.into()))), "the website must be the one that was checked");
        assert_eq!(of("GET http://example.com?q HTTP/1.1\r\n\r\n").unwrap().2.unwrap().lines().next(), Some("GET /?q HTTP/1.1"));
        for bad in ["GET / HTTP/1.1\r\n\r\n", "CONNECT [::1]:443 HTTP/1.1\r\n\r\n", "CONNECT a@b:443 HTTP/1.1\r\n\r\n", "GET http://user@host/ HTTP/1.1\r\n\r\n", "CONNECT x:99999 HTTP/1.1\r\n\r\n", "x\r\n\r\n", "GET htt\u{e9}://a HTTP/1.1\r\n\r\n"] {
            assert!(asked(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn lists_are_checked() {
        let request = |outbound: &str| Request { outbound: outbound.into(), ..Request::default() };
        for good in ["sites:", "sites:example.com,*.npmjs.org,build.lan:8443,localhost,10.0.0.5", "web", ""] {
            assert!(site_problems(&request(good)).is_empty(), "{good}");
        }
        for bad in ["sites:*", "sites:Example.com", "sites:https://a.b", "sites:a..b", "sites:a.b:0", "sites:a.b:70000", "sites:*.*.com", "sites:a b", "sites:-a.com"] {
            assert_eq!(site_problems(&request(bad)).len(), 1, "{bad}");
        }
        assert!(!site_problems(&Request { profile: "standard".into(), ..request("sites:") }).is_empty());
        assert!(!site_problems(&Request { docker: true, ..request("sites:") }).is_empty());
        assert!(!site_problems(&Request { env: [("https_proxy".into(), "x".into())].into(), ..request("sites:") }).is_empty());
        assert!(allowed(&request("sites:a.b")).ends_with(&list(&["a.b"])));
    }

    #[tokio::test]
    async fn a_dead_address_does_not_hold_up_the_others() {
        let site = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let live = site.local_addr().unwrap();
        let dead: SocketAddr = "[2001:db8::2]:443".parse().unwrap(); // reserved for documentation: nobody answers
        let began = std::time::Instant::now();
        assert_eq!(first_of(vec![dead, dead, live]).await.unwrap().peer_addr().unwrap(), live);
        assert!(began.elapsed() < Duration::from_secs(3));
        assert!(first_of(vec![]).await.is_err());
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn connections_are_passed_on_or_refused() {
        let site = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = site.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut client, _)) = site.accept().await {
                let mut data = [0; 4];
                client.read_exact(&mut data).await.unwrap();
                client.write_all(&[b"got ", &data[..]].concat()).await.unwrap();
            }
        });
        let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
        // As .NET connects: an IPv6 socket for an IPv4 address.
        let mapped = TcpStream::connect(format!("[::ffff:127.0.0.1]:{}", proxy.local_addr().unwrap().port())).await.unwrap();
        let (served, _) = proxy.accept().await.unwrap();
        let (SocketAddr::V4(peer), SocketAddr::V4(own)) = (served.peer_addr().unwrap(), served.local_addr().unwrap()) else { panic!() };
        let me = Some(i64::from(rustix::process::geteuid().as_raw()));
        let of = |table: &str| user_of(&std::fs::read_to_string(table).unwrap(), peer, own);
        assert_eq!((of("/proc/net/tcp"), of("/proc/net/tcp6")), (None, me));
        drop(mapped);
        let ask = async |sites: Option<Vec<String>>, text: String| {
            let mut client = TcpStream::connect(proxy.local_addr().unwrap()).await.unwrap();
            let (served, _) = proxy.accept().await.unwrap();
            let (SocketAddr::V4(peer), SocketAddr::V4(own)) = (served.peer_addr().unwrap(), served.local_addr().unwrap()) else { panic!() };
            let user = user_of(&std::fs::read_to_string("/proc/net/tcp").unwrap(), peer, own);
            assert_eq!(user, Some(i64::from(rustix::process::geteuid().as_raw())));
            tokio::spawn(pass_on(served, sites.map(|s| (1, s))));
            client.write_all(text.as_bytes()).await.unwrap();
            let mut answer = String::new();
            client.read_to_string(&mut answer).await.unwrap();
            answer
        };
        let open = Some(list(&[&format!("localhost:{port}")]));
        let connect = format!("CONNECT localhost:{port} HTTP/1.1\r\n\r\nping");
        assert!(ask(open.clone(), connect.clone()).await.ends_with("\r\n\r\ngot ping"));
        assert_eq!(ask(open, format!("GET http://localhost:{port}/ HTTP/1.1\r\n\r\n")).await, "got GET ");
        for (sites, why) in [(Some(list(&["localhost"])), "not one of the websites"), (None, "no list of websites")] {
            let answer = ask(sites, connect.clone()).await;
            assert!(answer.starts_with("HTTP/1.1 403 ") && answer.contains(why), "{answer}");
        }
    }
}
