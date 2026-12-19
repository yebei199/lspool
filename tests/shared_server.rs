//! Runs the real server with a fake language server and raw LSP clients.
#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use lspool::config::Config;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::time::{sleep, timeout};

const PATIENCE: Duration = Duration::from_secs(20);

fn frame(message: &Value) -> String {
    let body = message.to_string();
    format!("Content-Length: {}\r\n\r\n{body}", body.len())
}

struct Fixture {
    dir: PathBuf,
}

impl Fixture {
    /// Start lspool on a socket in a fresh directory. The fake language server
    /// says `messages`, then records everything it's told in `heard`.
    fn start(name: &str, messages: &[Value]) -> Self {
        let dir = std::env::temp_dir().join(format!("lspool-{name}-{}", std::process::id()));
        fs::create_dir_all(dir.join("project/web")).unwrap();
        fs::create_dir_all(dir.join("other")).unwrap();

        let mut script = messages.iter().map(frame).collect::<String>();
        script.insert_str(
            0,
            &frame(&json!({
                "jsonrpc": "2.0",
                "id": "lspool:initialize_request",
                "result": { "capabilities": { "hoverProvider": true } },
            })),
        );
        fs::write(dir.join("script"), script).unwrap();

        let config = format!(
            "listen = {0:?}\nconnect = {0:?}\n",
            dir.join("socket").display().to_string()
        );
        let config = toml::from_str::<Config>(&config).unwrap();
        tokio::spawn(async move { lspool::server::run(&config).await.unwrap() });
        Self { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// Send `initialize` and return the response.
    async fn initialize(&self, folders: &[&str]) -> (LspClient, Value) {
        let socket = self.path("socket");
        let stream = until(|| {
            let socket = socket.clone();
            async move { UnixStream::connect(socket).await.ok() }
        })
        .await;
        let mut client = LspClient(BufReader::new(stream));
        let folders = folders
            .iter()
            .map(|name| json!({ "uri": format!("file://{}", self.path(name).display()), "name": name }))
            .collect::<Vec<_>>();
        let script = "echo >> spawned; cat ../script; exec cat > ../heard";
        client
            .send(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "processId": null,
                    "rootUri": null,
                    "capabilities": {},
                    "workspaceFolders": folders,
                    "initializationOptions": { "lspool": {
                        "version": "1", "method": "connect",
                        "server": "sh", "args": ["-c", script],
                    } },
                },
            }))
            .await;
        let response = client.receive().await;
        (client, response)
    }

    async fn join(&self, folders: &[&str]) -> LspClient {
        let (mut client, response) = self.initialize(folders).await;
        assert_eq!(response["result"]["capabilities"]["hoverProvider"], true);
        client
            .send(&json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }))
            .await;
        client
    }

    /// Wait until the fake server has been told `text`.
    async fn heard(&self, text: &str) {
        let path = self.path("heard");
        until(|| async { fs::read_to_string(&path).ok()?.contains(text).then_some(()) }).await
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn until<T, F: std::future::Future<Output = Option<T>>>(mut check: impl FnMut() -> F) -> T {
    timeout(PATIENCE, async {
        loop {
            if let Some(value) = check().await {
                return value;
            }
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("condition never became true")
}

struct LspClient(BufReader<UnixStream>);

impl LspClient {
    async fn send(&mut self, message: &Value) {
        self.0.write_all(frame(message).as_bytes()).await.unwrap();
        self.0.flush().await.unwrap();
    }

    async fn receive(&mut self) -> Value {
        timeout(PATIENCE, async {
            let mut length = 0;
            loop {
                let mut line = String::new();
                assert_ne!(self.0.read_line(&mut line).await.unwrap(), 0, "closed");
                match line.trim_end().split_once(": ") {
                    Some(("Content-Length", value)) => length = value.parse().unwrap(),
                    Some(_) => {}
                    None => break,
                }
            }
            let mut body = vec![0; length];
            self.0.read_exact(&mut body).await.unwrap();
            serde_json::from_slice(&body).unwrap()
        })
        .await
        .expect("no message arrived")
    }
}

fn request(id: &str, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

fn spawned(project: &Path) -> usize {
    fs::read_to_string(project.join("spawned"))
        .unwrap()
        .lines()
        .count()
}

#[tokio::test]
async fn second_client_joins_the_running_server_and_catches_up() {
    let registration = |id: &str| json!({ "id": id, "method": "workspace/didChangeWatchedFiles" });
    let fixture = Fixture::start(
        "join",
        &[
            request(
                "r",
                "client/registerCapability",
                json!({ "registrations": [registration("kept"), registration("gone")] }),
            ),
            request(
                "u",
                "client/unregisterCapability",
                json!({ "unregisterations": [registration("gone")] }),
            ),
            request("p", "window/workDoneProgress/create", json!({ "token": 1 })),
            json!({ "jsonrpc": "2.0", "method": "$/progress", "params": { "token": 1, "value": { "kind": "begin", "title": "Indexing" } } }),
            json!({ "jsonrpc": "2.0", "method": "$/progress", "params": { "token": 1, "value": { "kind": "end" } } }),
            request("c", "workspace/configuration", json!({ "items": [] })),
            request("x", "workspace/applyEdit", json!({})),
            json!({ "jsonrpc": "2.0", "method": "experimental/serverStatus", "params": { "quiescent": true } }),
            json!({ "jsonrpc": "2.0", "id": "client_id:0:n:7", "result": "answer" }),
            json!({ "jsonrpc": "2.0", "id": "client_id:0:n:8", "error": { "code": 1, "message": "refused" } }),
            json!({ "jsonrpc": "2.0", "id": "client_id:9:n:7", "result": "nobody" }),
            json!({ "jsonrpc": "2.0", "id": "drop:n:1", "result": null }),
            json!({ "jsonrpc": "2.0", "id": 3, "result": "untagged" }),
            json!({ "jsonrpc": "2.0", "method": "done", "params": {} }),
        ],
    );

    // A subfolder next to its root is still the same workspace.
    let mut first = fixture.join(&["project/web", "project"]).await;
    let mut got = Vec::new();
    while got.last().is_none_or(|m: &Value| m["method"] != "done") {
        got.push(first.receive().await);
    }
    let seen = got
        .iter()
        .map(|m| {
            m["method"]
                .as_str()
                .map_or_else(|| m["id"].to_string(), String::from)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        seen,
        [
            "client/registerCapability",
            "client/unregisterCapability",
            "window/workDoneProgress/create",
            "$/progress",
            "$/progress",
            "workspace/configuration",
            "experimental/serverStatus",
            "7",
            "8",
            "done",
        ]
    );
    // The client's own answer reaches the server under the original ID.
    first
        .send(&json!({ "jsonrpc": "2.0", "id": got[5]["id"], "result": ["my settings"] }))
        .await;
    fixture.heard("my settings").await;

    let mut second = fixture.join(&["project"]).await;
    let replayed = second.receive().await;
    assert_eq!(
        replayed["params"]["registrations"],
        json!([registration("kept")])
    );
    let status = second.receive().await;
    assert_eq!(status["method"], "experimental/serverStatus");
    assert_eq!(status["params"]["quiescent"], true);
    let created = second.receive().await;
    assert_eq!(created["method"], "window/workDoneProgress/create");
    for kind in ["begin", "end"] {
        let progress = second.receive().await;
        assert_eq!(progress["params"]["value"]["kind"], kind);
    }
    assert_eq!(spawned(&fixture.path("project")), 1);
}

#[tokio::test]
async fn separate_folders_are_refused_with_a_reason() {
    let fixture = Fixture::start("separate", &[]);
    let (_client, response) = fixture.initialize(&["project", "other"]).await;
    let message = response["error"]["message"].as_str().unwrap();
    assert!(message.contains("separate workspace folders"), "{message}");
}
