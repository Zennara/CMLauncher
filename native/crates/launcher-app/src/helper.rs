//! Private pipe transport. Credentials never enter process arguments or application logs.
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
};

#[derive(Deserialize)]
pub struct Event {
    #[serde(default)]
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub protocol: Option<u32>,
    #[serde(default)]
    pub operations: Vec<String>,
    #[serde(default)]
    pub operation: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub challenge_id: String,
    #[serde(default)]
    pub qr_url: String,
    pub qr_session_ms: Option<u32>,
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub completed: u64,
    #[serde(default)]
    pub total: u64,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub refresh_token: String,
    #[serde(default)]
    pub steam_id: String,
    #[serde(default)]
    pub persona_name: String,
    #[serde(default)]
    pub avatar_hash: String,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub authenticated: Option<bool>,
}

pub struct Helper {
    child: Child,
    input: ChildStdin,
    pub events: Receiver<Result<Event, String>>,
}

pub fn default_path() -> PathBuf {
    let base = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    base.join("steam-helper").join(if cfg!(windows) {
        "SteamHelper.exe"
    } else {
        "SteamHelper"
    })
}

/// Bundled helpers follow the launcher when its package moves or upgrades.
pub fn saved_override(selected: &Path, bundled: &Path) -> Option<PathBuf> {
    if selected.as_os_str().is_empty() || selected == bundled {
        None
    } else {
        Some(selected.to_path_buf())
    }
}

impl Helper {
    pub fn start(path: &Path) -> Result<Self> {
        if !path.is_file() {
            bail!(
                "Steam helper not found at {}. Select the packaged SteamHelper in Settings.",
                path.display()
            );
        }
        let mut command = if path.extension().is_some_and(|e| e == "dll") {
            let mut cmd = Command::new("dotnet");
            cmd.arg(path);
            cmd
        } else {
            Command::new(path)
        };
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = command.spawn().context("Start Steam helper")?;
        let input = child.stdin.take().context("Open helper input")?;
        let output = child.stdout.take().context("Open helper output")?;
        let (tx, events) = mpsc::channel();
        thread::spawn(move || {
            let mut reader = BufReader::new(output);
            loop {
                // Bound a malformed helper response rather than accumulating indefinitely.
                let mut line = Vec::new();
                let result =
                    std::io::Read::take(&mut reader, 64 * 1024 + 1).read_until(b'\n', &mut line);
                match result {
                    Ok(0) => break,
                    Ok(_) if line.len() > 64 * 1024 => {
                        let _ = tx.send(Err(
                            "Steam helper response exceeded the protocol limit.".into()
                        ));
                        break;
                    }
                    Ok(_) => {
                        let event = serde_json::from_slice(&line)
                            .map_err(|_| "Invalid Steam helper response.".into());
                        if tx.send(event).is_err() {
                            return;
                        }
                    }
                    Err(_) => {
                        let _ = tx.send(Err("Steam helper pipe failed.".into()));
                        break;
                    }
                }
            }
            let _ = tx.send(Err(
                "Steam helper disconnected. Sign in again to continue.".into()
            ));
        });
        Ok(Self {
            child,
            input,
            events,
        })
    }

    pub fn send(&mut self, value: Value) -> Result<()> {
        serde_json::to_writer(&mut self.input, &value).context("Write helper request")?;
        self.input.write_all(b"\n")?;
        self.input.flush().context("Flush helper request")
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        // Never leave an authenticated helper running after the launcher exits.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bundled_helper_is_not_persisted_as_an_absolute_override() {
        let bundled = Path::new("new-package/steam-helper/SteamHelper.exe");
        assert!(saved_override(bundled, bundled).is_none());
        assert!(saved_override(Path::new(""), bundled).is_none());
        let custom = Path::new("custom-helper/SteamHelper.exe");
        assert_eq!(saved_override(custom, bundled), Some(custom.to_path_buf()));
    }
    #[test]
    fn progress_preserves_large_byte_counts_and_challenge_ids() {
        let event: Event = serde_json::from_str(r#"{"id":"download-1","type":"progress","completed":9007199254740993,"total":9007199254740994}"#).unwrap();
        assert_eq!(event.completed, 9_007_199_254_740_993);
        assert_eq!(event.total, 9_007_199_254_740_994);
        let event: Event = serde_json::from_str(
            r#"{"id":"login-1","type":"challenge","challenge_id":"guard-2","method":"email"}"#,
        )
        .unwrap();
        assert_eq!(event.challenge_id, "guard-2");
    }

    #[test]
    #[ignore = "requires CM_LAUNCHER_TEST_HELPER pointing to the built helper; no network/authentication"]
    fn real_helper_pipe_handshake_and_unauthenticated_download_rejection() {
        let path =
            std::env::var_os("CM_LAUNCHER_TEST_HELPER").expect("set CM_LAUNCHER_TEST_HELPER");
        let mut helper = Helper::start(Path::new(&path)).unwrap();
        helper
            .send(serde_json::json!({"id":"hello-42","command":"hello"}))
            .unwrap();
        let hello = helper
            .events
            .recv_timeout(std::time::Duration::from_secs(15))
            .unwrap()
            .unwrap();
        assert_eq!(hello.id, "hello-42");
        assert_eq!(hello.kind, "hello");
        assert_eq!(hello.protocol, Some(2));
        assert!(hello
            .operations
            .iter()
            .any(|operation| operation == "login_qr"));
        helper.send(serde_json::json!({"id":"download-43","command":"download","app_id":253430,"depot_id":253431,"manifest_id":"4451772915347819054","destination":"unused"})).unwrap();
        let error = helper
            .events
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap()
            .unwrap();
        assert_eq!(error.id, "download-43");
        assert_eq!(error.kind, "error");
        assert!(error.message.contains("Sign in"));
        helper
            .send(serde_json::json!({"id":"hello-44","command":"hello"}))
            .unwrap();
        assert_eq!(
            helper
                .events
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap()
                .unwrap()
                .id,
            "hello-44"
        );
    }
}
