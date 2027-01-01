use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicI64, Ordering};

use anyhow::{Context, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LspServerConfig {
    pub language_id: String,
    pub command: String,
    pub args: Vec<String>,
}

/// 轻量级原生 LSP stdio 客户端（受工作区信任保护，仅在受信任目录按需启动）。
pub struct LspClient {
    child: Mutex<Child>,
    next_id: AtomicI64,
}

impl LspClient {
    pub fn spawn(config: &LspServerConfig, workspace_root: &Path) -> Result<Self> {
        let mut cmd = Command::new(&config.command);
        cmd.args(&config.args)
            .current_dir(workspace_root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let child = cmd
            .spawn()
            .with_context(|| format!("启动语言服务器失败: {}", config.command))?;
        Ok(Self {
            child: Mutex::new(child),
            next_id: AtomicI64::new(1),
        })
    }

    pub fn send_request(&self, method: &str, params: Value) -> Result<i64> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let msg = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        self.write_frame(&msg)?;
        Ok(id)
    }

    pub fn send_notification(&self, method: &str, params: Value) -> Result<()> {
        let msg = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        self.write_frame(&msg)
    }

    fn write_frame(&self, payload: &Value) -> Result<()> {
        let body = serde_json::to_vec(payload)?;
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        let mut child = self.child.lock();
        let stdin = child.stdin.as_mut().context("LSP stdin 不可用")?;
        stdin.write_all(header.as_bytes())?;
        stdin.write_all(&body)?;
        stdin.flush()?;
        Ok(())
    }

    pub fn read_message<R: Read>(reader: &mut BufReader<R>) -> Result<Option<Value>> {
        let mut content_length: Option<usize> = None;
        let mut line = String::new();
        loop {
            line.clear();
            let n = reader.read_line(&mut line)?;
            if n == 0 {
                return Ok(None);
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                break;
            }
            if let Some(len_str) = trimmed
                .strip_prefix("Content-Length:")
                .or_else(|| trimmed.strip_prefix("content-length:"))
            {
                content_length = len_str.trim().parse().ok();
            }
        }
        let len = content_length.context("LSP 消息缺少 Content-Length 头")?;
        let mut buf = vec![0u8; len];
        reader.read_exact(&mut buf)?;
        Ok(Some(serde_json::from_slice(&buf)?))
    }

    pub fn shutdown(&self) {
        let _ = self.send_request("shutdown", Value::Null);
        let _ = self.send_notification("exit", Value::Null);
        let mut child = self.child.lock();
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Drop for LspClient {
    fn drop(&mut self) {
        let mut child = self.child.lock();
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn parses_lsp_jsonrpc_frame() {
        let payload = br#"{"jsonrpc":"2.0","id":1,"result":{"capabilities":{}}}"#;
        let raw = format!("Content-Length: {}\r\n\r\n", payload.len())
            .into_bytes()
            .into_iter()
            .chain(payload.iter().copied())
            .collect::<Vec<_>>();
        let mut reader = BufReader::new(Cursor::new(raw));
        let msg = LspClient::read_message(&mut reader).unwrap().unwrap();
        assert_eq!(msg["id"], 1);
    }
}
