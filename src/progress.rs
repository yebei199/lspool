//! Work done progress reported by a language server
//!
//! Servers report indexing once. A client joining later has to be told what is
//! still running, and that the last one has ended: some clients wait for that
//! before they use the server.

use serde_json::Value;

use crate::lsp::jsonrpc::{Message, Notification, Request};

/// Progress a server never ends must not pile up, and everything replayed has
/// to fit in the channel of a client which isn't being read yet.
const MAX_ACTIVE: usize = 16;

/// Messages which make up one progress, in order
struct Progress {
    token: Value,
    messages: Vec<Message>,
}

#[derive(Default)]
pub struct ProgressLog {
    active: Vec<Progress>,
    last_ended: Option<Progress>,
}

impl ProgressLog {
    /// Remember a `window/workDoneProgress/create` request
    pub fn created(&mut self, req: &Request) {
        if self.active.len() == MAX_ACTIVE {
            self.active.remove(0);
        }
        self.active.push(Progress {
            token: req.params["token"].clone(),
            messages: vec![req.clone().into()],
        });
    }

    /// Remember the start and the end of a progress from its `$/progress`
    ///
    /// Tokens not created by the server belong to a request of one client and
    /// are ignored.
    pub fn progressed(&mut self, notif: &Notification) {
        let token = &notif.params["token"];
        let Some(index) = self.active.iter().position(|p| p.token == *token) else {
            return;
        };
        match notif.params["value"]["kind"].as_str() {
            Some("begin") => self.active[index].messages.push(notif.clone().into()),
            Some("end") => {
                let mut ended = self.active.remove(index);
                ended.messages.push(notif.clone().into());
                self.last_ended = Some(ended);
            }
            _ => {}
        }
    }

    /// Messages which bring a new client up to date
    pub fn replay(&self) -> impl Iterator<Item = &Message> {
        // While something is running its end is still to come.
        let ended = self.last_ended.iter().filter(|_| self.active.is_empty());
        self.active.iter().chain(ended).flat_map(|p| &p.messages)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::lsp::jsonrpc::{RequestId, Version};

    fn create(log: &mut ProgressLog, token: usize) {
        log.created(&Request {
            jsonrpc: Version,
            method: "window/workDoneProgress/create".into(),
            params: json!({ "token": token }),
            id: RequestId::Number(token as i64),
        });
    }

    fn progress(log: &mut ProgressLog, token: usize, kind: &str) {
        log.progressed(&Notification {
            jsonrpc: Version,
            method: "$/progress".into(),
            params: json!({ "token": token, "value": { "kind": kind } }),
        });
    }

    fn replay(log: &ProgressLog) -> Vec<String> {
        log.replay()
            .map(|message| match message {
                Message::Request(req) => format!("create {}", req.params["token"]),
                Message::Notification(notif) => format!(
                    "{} {}",
                    notif.params["value"]["kind"].as_str().unwrap(),
                    notif.params["token"]
                ),
                _ => unreachable!(),
            })
            .collect()
    }

    #[test]
    fn running_progress_hides_ended_one() {
        let mut log = ProgressLog::default();
        create(&mut log, 1);
        progress(&mut log, 1, "begin");
        progress(&mut log, 1, "report");
        assert_eq!(replay(&log), ["create 1", "begin 1"]);
        progress(&mut log, 1, "end");
        assert_eq!(replay(&log), ["create 1", "begin 1", "end 1"]);
        create(&mut log, 2);
        progress(&mut log, 2, "begin");
        assert_eq!(replay(&log), ["create 2", "begin 2"]);
    }

    #[test]
    fn progress_of_client_requests_is_ignored() {
        let mut log = ProgressLog::default();
        progress(&mut log, 7, "begin");
        progress(&mut log, 7, "end");
        assert!(replay(&log).is_empty());
    }

    #[test]
    fn progress_never_ended_does_not_pile_up() {
        let mut log = ProgressLog::default();
        for token in 0..1000 {
            create(&mut log, token);
            progress(&mut log, token, "begin");
        }
        assert_eq!(replay(&log).len(), 2 * MAX_ACTIVE);
    }
}
