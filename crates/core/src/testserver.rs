//! A one-request-per-connection HTTP server for tests.
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Clone, Debug)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Request {
    pub fn header(&self, name: &str) -> &str {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map_or("", |(_, v)| v)
    }
}

pub struct Reply(pub u16, pub Vec<(&'static str, String)>, pub String);

pub fn reply(status: u16, body: impl Into<String>) -> Reply {
    Reply(status, vec![], body.into())
}

pub struct Server {
    pub url: String,
    seen: Arc<Mutex<Vec<Request>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Server {
    pub async fn start(handler: impl Fn(&Request) -> Reply + Send + Sync + 'static) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let task = tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut data = Vec::new();
                let head = loop {
                    if let Some(at) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                        break at;
                    }
                    if socket.read_buf(&mut data).await.unwrap_or(0) == 0 {
                        break 0;
                    }
                };
                if head == 0 {
                    continue;
                }
                let text = String::from_utf8(data[..head].to_vec()).unwrap();
                let mut lines = text.split("\r\n");
                let mut first = lines.next().unwrap().split(' ');
                let (method, target) = (first.next().unwrap().to_string(), first.next().unwrap());
                let (path, query) = target.split_once('?').unwrap_or((target, ""));
                let mut request = Request {
                    method,
                    path: path.into(),
                    query: query.into(),
                    headers: lines.filter_map(|l| l.split_once(": ")).map(|(n, v)| (n.into(), v.into())).collect(),
                    body: String::new(),
                };
                let length: usize = request.header("content-length").parse().unwrap_or(0);
                while data.len() < head + 4 + length && socket.read_buf(&mut data).await.unwrap_or(0) > 0 {}
                request.body = String::from_utf8_lossy(&data[head + 4..]).into_owned();
                let Reply(status, headers, body) = handler(&request);
                log.lock().unwrap().push(request);
                if status == 0 {
                    continue; // a dropped connection
                }
                let mut out = format!("HTTP/1.1 {status} Test\r\nConnection: close\r\n");
                if status != 204 {
                    out += &format!("Content-Length: {}\r\n", body.len());
                }
                for (name, value) in headers {
                    out += &format!("{name}: {value}\r\n");
                }
                out += "\r\n";
                out += &body;
                let _ = socket.write_all(out.as_bytes()).await;
                let _ = socket.shutdown().await;
            }
        });
        Server { url, seen, task }
    }

    pub fn requests(&self) -> Vec<Request> {
        self.seen.lock().unwrap().clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}
