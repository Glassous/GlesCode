use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use lsp_types::{
    CompletionContext, CompletionResponse, Diagnostic, GotoDefinitionResponse, Hover,
    InitializeResult, LocationLink, Position, PublishDiagnosticsParams, Uri,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LspServerConfig {
    pub language_id: String,
    pub command: String,
    pub args: Vec<String>,
}

/// 语言服务器推送给宿主工作台的异步通知事件。
#[derive(Debug, Clone)]
pub enum LspEvent {
    Diagnostics {
        uri: String,
        version: Option<i32>,
        diagnostics: Vec<Diagnostic>,
    },
    Progress {
        token: String,
        title: Option<String>,
        message: Option<String>,
        percentage: Option<u32>,
        done: bool,
    },
    ServerExited {
        reason: String,
    },
}

/// 将本地路径（含 Windows 盘符、空格与中文 UTF-8 字符）转换为标准 `file:///` URI。
pub fn path_to_file_uri(path: &Path) -> Result<Uri> {
    let raw = path.to_string_lossy();
    let stripped = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        raw.into_owned()
    };

    let slash_path = stripped.replace('\\', "/");
    let mut encoded = String::with_capacity(slash_path.len() + 16);

    if let Some(unc_rest) = slash_path.strip_prefix("//") {
        encoded.push_str("file://");
        percent_encode_path(&mut encoded, unc_rest, false);
    } else {
        encoded.push_str("file://");
        if !slash_path.starts_with('/') {
            encoded.push('/');
        }
        percent_encode_path(&mut encoded, &slash_path, true);
    }

    Uri::from_str(&encoded).map_err(|e| anyhow!("构造 file URI 失败 ({encoded}): {e}"))
}

fn percent_encode_path(out: &mut String, input: &str, preserve_windows_drive_colon: bool) {
    let bytes = input.as_bytes();
    let drive_colon_idx = if preserve_windows_drive_colon {
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            Some(1usize)
        } else if bytes.len() >= 3
            && bytes[0] == b'/'
            && bytes[1].is_ascii_alphabetic()
            && bytes[2] == b':'
        {
            Some(2usize)
        } else {
            None
        }
    } else {
        None
    };

    for (idx, &b) in bytes.iter().enumerate() {
        let is_unreserved = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/');
        if is_unreserved || drive_colon_idx == Some(idx) {
            out.push(b as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(out, "%{b:02X}");
        }
    }
}

/// 将 `file:///` URI 还原为本地路径，正确解码空格、中文 UTF-8 与 Windows 盘符（含 `%3A`）。
pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri
        .strip_prefix("file://localhost")
        .or_else(|| uri.strip_prefix("file://"))?;
    let mut decoded_bytes = Vec::with_capacity(rest.len());
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            if let Ok(val) = u8::from_str_radix(hex, 16) {
                decoded_bytes.push(val);
                i += 3;
                continue;
            }
        }
        decoded_bytes.push(bytes[i]);
        i += 1;
    }
    let decoded = String::from_utf8(decoded_bytes).ok()?;

    #[cfg(windows)]
    {
        if let Some(after_slash) = decoded.strip_prefix('/') {
            let b = after_slash.as_bytes();
            if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
                return Some(PathBuf::from(after_slash.replace('/', "\\")));
            }
        }
        if !decoded.starts_with('/') {
            // UNC: file://server/share/file -> \\server\share\file
            return Some(PathBuf::from(format!("\\\\{}", decoded.replace('/', "\\"))));
        }
        Some(PathBuf::from(decoded.replace('/', "\\")))
    }

    #[cfg(not(windows))]
    {
        Some(PathBuf::from(decoded))
    }
}

/// 将 UTF-8 字节偏移转换为标准 LSP UTF-16 行列（支持中文、Emoji 代理对与 CRLF）。
pub fn byte_offset_to_utf16_position(text: &str, byte_offset: usize) -> Position {
    let clamped = byte_offset.min(text.len());
    let mut safe_offset = clamped;
    while safe_offset > 0 && !text.is_char_boundary(safe_offset) {
        safe_offset -= 1;
    }
    let prefix = &text[..safe_offset];
    let mut line = 0u32;
    let mut col_utf16 = 0u32;
    let mut chars = prefix.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\n' {
            line += 1;
            col_utf16 = 0;
        } else if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                // CRLF 视为单一换行，等待紧随的 \n 递增行号
            } else {
                line += 1;
                col_utf16 = 0;
            }
        } else {
            col_utf16 += ch.len_utf16() as u32;
        }
    }
    Position::new(line, col_utf16)
}

/// 将标准 LSP UTF-16 行列还原为 UTF-8 字节偏移（支持中文、Emoji 代理对与 CRLF）。
pub fn utf16_position_to_byte_offset(text: &str, pos: Position) -> usize {
    let mut byte_idx = 0usize;

    // 定位到目标行起始字节
    for (cur_line, segment) in text.split_inclusive('\n').enumerate() {
        if cur_line as u32 == pos.line {
            let line_content = segment
                .strip_suffix("\r\n")
                .or_else(|| segment.strip_suffix('\n'))
                .unwrap_or(segment);
            let mut utf16 = 0u32;
            for (rel_byte, ch) in line_content.char_indices() {
                if utf16 >= pos.character {
                    return byte_idx + rel_byte;
                }
                utf16 += ch.len_utf16() as u32;
            }
            return byte_idx + line_content.len();
        }
        byte_idx += segment.len();
    }
    text.len()
}

/// 将 `textDocument/definition` 的三种标准响应格式统一归一化为 `Vec<LocationLink>`。
pub fn normalize_definition_response(resp: GotoDefinitionResponse) -> Vec<LocationLink> {
    match resp {
        GotoDefinitionResponse::Scalar(loc) => vec![LocationLink {
            origin_selection_range: None,
            target_uri: loc.uri,
            target_range: loc.range,
            target_selection_range: loc.range,
        }],
        GotoDefinitionResponse::Array(locs) => locs
            .into_iter()
            .map(|loc| LocationLink {
                origin_selection_range: None,
                target_uri: loc.uri,
                target_range: loc.range,
                target_selection_range: loc.range,
            })
            .collect(),
        GotoDefinitionResponse::Link(links) => links,
    }
}

/// 读取单帧标准 LSP JSON-RPC 消息（兼容大小写头名与额外 Content-Type 头）。
pub fn read_lsp_message<R: Read>(reader: &mut BufReader<R>) -> Result<Option<Value>> {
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
            if content_length.is_some() {
                break;
            }
            continue;
        }
        if let Some((name, val)) = trimmed.split_once(':')
            && name.trim().eq_ignore_ascii_case("content-length")
        {
            content_length = val.trim().parse().ok();
        }
    }
    let len = content_length.context("LSP 消息缺少 Content-Length 头")?;
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf)?;
    Ok(Some(serde_json::from_slice(&buf)?))
}

/// 写入单帧标准 LSP JSON-RPC 消息。
pub fn write_lsp_message<W: Write>(writer: &mut W, payload: &Value) -> Result<()> {
    let body = serde_json::to_vec(payload)?;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    writer.write_all(header.as_bytes())?;
    writer.write_all(&body)?;
    writer.flush()?;
    Ok(())
}

type PendingMap = HashMap<i64, mpsc::Sender<Result<Value>>>;
type EventCallback = Arc<dyn Fn(LspEvent) + Send + Sync>;

struct LspSessionInner {
    writer: Mutex<Option<Box<dyn Write + Send>>>,
    child: Mutex<Option<Child>>,
    pending: Mutex<PendingMap>,
    next_id: AtomicI64,
    exited: AtomicBool,
    trigger_characters: Mutex<Vec<String>>,
}

/// 通用原生异步/多线程 LSP 会话（stdin 写入与 stdout 读取完全解耦，支持取消请求、诊断与进度）。
#[derive(Clone)]
pub struct LspSession {
    inner: Arc<LspSessionInner>,
}

impl LspSession {
    /// 启动外部语言服务器子进程（受工作区信任保护，Windows 下隐藏控制台黑框）。
    pub fn spawn(
        command: &str,
        args: &[String],
        workspace_root: &Path,
        on_event: EventCallback,
    ) -> Result<Self> {
        let mut cmd = Command::new(command);
        cmd.args(args)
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
        let mut child = cmd
            .spawn()
            .with_context(|| format!("启动语言服务器失败: {command}"))?;
        let stdin = child
            .stdin
            .take()
            .context("无法获取语言服务器 stdin 管道")?;
        let stdout = child
            .stdout
            .take()
            .context("无法获取语言服务器 stdout 管道")?;
        Ok(Self::from_parts(
            Box::new(stdin),
            stdout,
            Some(child),
            on_event,
        ))
    }

    /// 通过内存/管道读写流创建会话，用于确定性进程内 Mock LSP 集成测试。
    pub fn from_streams<R, W>(reader: R, writer: W, on_event: EventCallback) -> Self
    where
        R: Read + Send + 'static,
        W: Write + Send + 'static,
    {
        Self::from_parts(Box::new(writer), reader, None, on_event)
    }

    fn from_parts<R>(
        writer: Box<dyn Write + Send>,
        reader: R,
        child: Option<Child>,
        on_event: EventCallback,
    ) -> Self
    where
        R: Read + Send + 'static,
    {
        let inner = Arc::new(LspSessionInner {
            writer: Mutex::new(Some(writer)),
            child: Mutex::new(child),
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicI64::new(1),
            exited: AtomicBool::new(false),
            trigger_characters: Mutex::new(vec![".".into(), ":".into(), ">".into()]),
        });

        let reader_inner = Arc::clone(&inner);
        thread::Builder::new()
            .name("gles-lsp-reader".into())
            .spawn(move || {
                let mut buf = BufReader::new(reader);
                let exit_reason = loop {
                    match read_lsp_message(&mut buf) {
                        Ok(Some(msg)) => {
                            Self::handle_incoming(&reader_inner, &on_event, msg);
                        }
                        Ok(None) => break "语言服务器已关闭输出流".to_string(),
                        Err(e) => break format!("读取语言服务器输出失败: {e}"),
                    }
                };
                reader_inner.exited.store(true, Ordering::SeqCst);
                let waiters: Vec<_> = reader_inner.pending.lock().drain().collect();
                for (_, tx) in waiters {
                    let _ = tx.send(Err(anyhow!("{exit_reason}")));
                }
                on_event(LspEvent::ServerExited {
                    reason: exit_reason,
                });
            })
            .expect("spawn gles-lsp-reader thread");

        Self { inner }
    }

    fn handle_incoming(inner: &Arc<LspSessionInner>, on_event: &EventCallback, msg: Value) {
        let has_id = msg.get("id").is_some() && !msg["id"].is_null();
        let method = msg.get("method").and_then(|v| v.as_str());

        match (has_id, method) {
            // 服务端向客户端发起的请求：必须回复，避免语言服务器死等
            (true, Some(method_name)) => {
                let req_id = msg["id"].clone();
                let reply = match method_name {
                    "workspace/configuration" => {
                        let count = msg
                            .get("params")
                            .and_then(|p| p.get("items"))
                            .and_then(|i| i.as_array())
                            .map(|a| a.len())
                            .unwrap_or(0);
                        json!({
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "result": vec![json!({}); count],
                        })
                    }
                    "window/workDoneProgress/create"
                    | "client/registerCapability"
                    | "client/unregisterCapability" => {
                        json!({
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "result": Value::Null,
                        })
                    }
                    _ => json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "result": Value::Null,
                    }),
                };
                let _ = Self::write_inner(inner, &reply);
            }
            // 对客户端请求的响应
            (true, None) => {
                if let Some(id) = msg.get("id").and_then(|v| v.as_i64())
                    && let Some(tx) = inner.pending.lock().remove(&id)
                {
                    if let Some(err) = msg.get("error") {
                        let message = err
                            .get("message")
                            .and_then(|m| m.as_str())
                            .unwrap_or("LSP 请求返回错误");
                        let code = err.get("code").and_then(|c| c.as_i64()).unwrap_or(0);
                        let _ = tx.send(Err(anyhow!("LSP 错误 ({code}): {message}")));
                    } else {
                        let res = msg.get("result").cloned().unwrap_or(Value::Null);
                        let _ = tx.send(Ok(res));
                    }
                }
            }
            // 服务端推送的通知
            (false, Some(method_name)) => {
                let params = msg.get("params").cloned().unwrap_or(Value::Null);
                match method_name {
                    "textDocument/publishDiagnostics" => {
                        if let Ok(parsed) =
                            serde_json::from_value::<PublishDiagnosticsParams>(params)
                        {
                            on_event(LspEvent::Diagnostics {
                                uri: parsed.uri.to_string(),
                                version: parsed.version,
                                diagnostics: parsed.diagnostics,
                            });
                        }
                    }
                    "$/progress" => {
                        let token = params
                            .get("token")
                            .map(|t| {
                                t.as_str()
                                    .map(|s| s.to_string())
                                    .unwrap_or_else(|| t.to_string())
                            })
                            .unwrap_or_default();
                        if let Some(val) = params.get("value") {
                            let kind = val.get("kind").and_then(|k| k.as_str()).unwrap_or("");
                            let title = val
                                .get("title")
                                .and_then(|s| s.as_str())
                                .map(|s| s.to_string());
                            let message = val
                                .get("message")
                                .and_then(|s| s.as_str())
                                .map(|s| s.to_string());
                            let percentage = val
                                .get("percentage")
                                .and_then(|n| n.as_u64())
                                .map(|n| n as u32);
                            let done = kind == "end";
                            on_event(LspEvent::Progress {
                                token,
                                title,
                                message,
                                percentage,
                                done,
                            });
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn write_inner(inner: &LspSessionInner, payload: &Value) -> Result<()> {
        if inner.exited.load(Ordering::SeqCst) {
            return Err(anyhow!("语言服务器已退出"));
        }
        let mut guard = inner.writer.lock();
        let writer = guard.as_mut().context("LSP stdin 不可用")?;
        write_lsp_message(writer, payload)
    }

    pub fn is_exited(&self) -> bool {
        self.inner.exited.load(Ordering::SeqCst)
    }

    pub fn trigger_characters(&self) -> Vec<String> {
        self.inner.trigger_characters.lock().clone()
    }

    /// 发起请求并立即返回请求 ID 与等待通道，便于上层按最新请求取消旧请求。
    pub fn start_request(
        &self,
        method: &str,
        params: Value,
    ) -> Result<(i64, mpsc::Receiver<Result<Value>>)> {
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        self.inner.pending.lock().insert(id, tx);
        let msg = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        if let Err(err) = Self::write_inner(&self.inner, &msg) {
            self.inner.pending.lock().remove(&id);
            return Err(err);
        }
        Ok((id, rx))
    }

    /// 发送请求并等待响应（带超时与自动清理 pending 槽位）。
    pub fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        let (id, rx) = self.start_request(method, params)?;
        match rx.recv_timeout(timeout) {
            Ok(res) => res,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let _ = self.cancel_request(id);
                Err(anyhow!("LSP 请求超时: {method}"))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                self.inner.pending.lock().remove(&id);
                Err(anyhow!("LSP 请求中断: {method}"))
            }
        }
    }

    /// 向服务端发送 `$/cancelRequest` 并立即解除本地等待者。
    pub fn cancel_request(&self, id: i64) -> Result<()> {
        if let Some(tx) = self.inner.pending.lock().remove(&id) {
            let _ = tx.send(Err(anyhow!("LSP 请求已取消")));
        }
        self.notify("$/cancelRequest", json!({ "id": id }))
    }

    pub fn notify(&self, method: &str, params: Value) -> Result<()> {
        let msg = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        Self::write_inner(&self.inner, &msg)
    }

    /// 执行标准 `initialize` + `initialized` 握手，并记录补全触发字符。
    pub fn initialize(&self, workspace_root: &Path, timeout: Duration) -> Result<InitializeResult> {
        let root_uri = path_to_file_uri(workspace_root)?;
        let root_name = workspace_root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("workspace")
            .to_string();

        let params = json!({
            "processId": std::process::id(),
            "clientInfo": {
                "name": "GlesCode",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "rootPath": workspace_root.to_string_lossy(),
            "rootUri": root_uri.to_string(),
            "workspaceFolders": [{
                "uri": root_uri.to_string(),
                "name": root_name,
            }],
            "capabilities": {
                "workspace": {
                    "workspaceFolders": true,
                    "configuration": true,
                },
                "window": {
                    "workDoneProgress": true,
                },
                "textDocument": {
                    "synchronization": {
                        "dynamicRegistration": false,
                        "willSave": false,
                        "willSaveWaitUntil": false,
                        "didSave": true,
                    },
                    "completion": {
                        "dynamicRegistration": false,
                        "completionItem": {
                            "snippetSupport": false,
                            "commitCharactersSupport": true,
                            "documentationFormat": ["markdown", "plaintext"],
                            "deprecatedSupport": true,
                            "preselectSupport": true,
                        },
                        "contextSupport": true,
                    },
                    "hover": {
                        "dynamicRegistration": false,
                        "contentFormat": ["markdown", "plaintext"],
                    },
                    "definition": {
                        "dynamicRegistration": false,
                        "linkSupport": true,
                    },
                    "publishDiagnostics": {
                        "relatedInformation": true,
                        "versionSupport": true,
                    },
                },
            },
        });

        let raw = self.request("initialize", params, timeout)?;
        let result: InitializeResult =
            serde_json::from_value(raw).context("解析 LSP initialize 结果失败")?;

        if let Some(comp) = &result.capabilities.completion_provider
            && let Some(chars) = &comp.trigger_characters
            && !chars.is_empty()
        {
            *self.inner.trigger_characters.lock() = chars.clone();
        }

        self.notify("initialized", json!({}))?;
        Ok(result)
    }

    pub fn did_open(
        &self,
        uri: &Uri,
        language_id: &str,
        version: i32,
        text: &str,
    ) -> Result<()> {
        self.notify(
            "textDocument/didOpen",
            json!({
                "textDocument": {
                    "uri": uri.to_string(),
                    "languageId": language_id,
                    "version": version,
                    "text": text,
                }
            }),
        )
    }

    pub fn did_change_full(&self, uri: &Uri, version: i32, text: &str) -> Result<()> {
        self.notify(
            "textDocument/didChange",
            json!({
                "textDocument": {
                    "uri": uri.to_string(),
                    "version": version,
                },
                "contentChanges": [{
                    "text": text,
                }],
            }),
        )
    }

    pub fn did_save(&self, uri: &Uri, text: Option<&str>) -> Result<()> {
        let mut params = json!({
            "textDocument": {
                "uri": uri.to_string(),
            }
        });
        if let Some(t) = text {
            params["text"] = Value::String(t.to_string());
        }
        self.notify("textDocument/didSave", params)
    }

    pub fn did_close(&self, uri: &Uri) -> Result<()> {
        self.notify(
            "textDocument/didClose",
            json!({
                "textDocument": {
                    "uri": uri.to_string(),
                }
            }),
        )
    }

    pub fn completion(
        &self,
        uri: &Uri,
        position: Position,
        context: Option<CompletionContext>,
        timeout: Duration,
        in_flight_slot: Option<&Mutex<Option<i64>>>,
    ) -> Result<Option<CompletionResponse>> {
        let mut params = json!({
            "textDocument": { "uri": uri.to_string() },
            "position": position,
        });
        if let Some(ctx) = context {
            params["context"] = serde_json::to_value(ctx)?;
        }
        let (id, rx) = self.start_request("textDocument/completion", params)?;
        if let Some(slot) = in_flight_slot {
            let prev = slot.lock().replace(id);
            if let Some(old_id) = prev {
                let _ = self.cancel_request(old_id);
            }
        }
        let val = match rx.recv_timeout(timeout) {
            Ok(res) => res?,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let _ = self.cancel_request(id);
                return Err(anyhow!("补全请求超时"));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                self.inner.pending.lock().remove(&id);
                return Err(anyhow!("补全请求已中断"));
            }
        };
        if let Some(slot) = in_flight_slot {
            let mut g = slot.lock();
            if *g == Some(id) {
                *g = None;
            }
        }
        if val.is_null() {
            return Ok(None);
        }
        Ok(Some(serde_json::from_value(val)?))
    }

    pub fn definition(
        &self,
        uri: &Uri,
        position: Position,
        timeout: Duration,
        in_flight_slot: Option<&Mutex<Option<i64>>>,
    ) -> Result<Vec<LocationLink>> {
        let params = json!({
            "textDocument": { "uri": uri.to_string() },
            "position": position,
        });
        let (id, rx) = self.start_request("textDocument/definition", params)?;
        if let Some(slot) = in_flight_slot {
            let prev = slot.lock().replace(id);
            if let Some(old_id) = prev {
                let _ = self.cancel_request(old_id);
            }
        }
        let val = match rx.recv_timeout(timeout) {
            Ok(res) => res?,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let _ = self.cancel_request(id);
                return Err(anyhow!("跳转定义请求超时"));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                self.inner.pending.lock().remove(&id);
                return Err(anyhow!("跳转定义请求已中断"));
            }
        };
        if let Some(slot) = in_flight_slot {
            let mut g = slot.lock();
            if *g == Some(id) {
                *g = None;
            }
        }
        if val.is_null() {
            return Ok(Vec::new());
        }
        let parsed: GotoDefinitionResponse = serde_json::from_value(val)?;
        Ok(normalize_definition_response(parsed))
    }

    pub fn hover(
        &self,
        uri: &Uri,
        position: Position,
        timeout: Duration,
    ) -> Result<Option<Hover>> {
        let params = json!({
            "textDocument": { "uri": uri.to_string() },
            "position": position,
        });
        let val = self.request("textDocument/hover", params, timeout)?;
        if val.is_null() {
            return Ok(None);
        }
        Ok(Some(serde_json::from_value(val)?))
    }

    /// 优雅关闭语言服务器并彻底回收子进程，避免残留后台进程。
    pub fn shutdown(&self) {
        if !self.inner.exited.swap(true, Ordering::SeqCst) {
            let _ = self.request_while_closing("shutdown", Value::Null, Duration::from_millis(350));
            let msg = json!({
                "jsonrpc": "2.0",
                "method": "exit",
                "params": Value::Null,
            });
            if let Some(w) = self.inner.writer.lock().as_mut() {
                let _ = write_lsp_message(w, &msg);
            }
        }
        // 关闭 stdin 促使服务端退出
        self.inner.writer.lock().take();
        // 清理所有未完成等待者
        let waiters: Vec<_> = self.inner.pending.lock().drain().collect();
        for (_, tx) in waiters {
            let _ = tx.send(Err(anyhow!("语言服务器正在关闭")));
        }
        if let Some(mut child) = self.inner.child.lock().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn request_while_closing(&self, method: &str, params: Value, timeout: Duration) -> Result<()> {
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        self.inner.pending.lock().insert(id, tx);
        let msg = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        if let Some(w) = self.inner.writer.lock().as_mut() {
            write_lsp_message(w, &msg)?;
        }
        let _ = rx.recv_timeout(timeout);
        self.inner.pending.lock().remove(&id);
        Ok(())
    }
}

impl Drop for LspSessionInner {
    fn drop(&mut self) {
        self.exited.store(true, Ordering::SeqCst);
        self.writer.lock().take();
        if let Some(mut child) = self.child.lock().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// 兼容旧版调用的轻量级原生 LSP stdio 客户端。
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
        let mut child = self.child.lock();
        let stdin = child.stdin.as_mut().context("LSP stdin 不可用")?;
        write_lsp_message(stdin, payload)
    }

    pub fn read_message<R: Read>(reader: &mut BufReader<R>) -> Result<Option<Value>> {
        read_lsp_message(reader)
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

/// 进程内同步管道（供确定性 Mock LSP 集成测试使用，无需外部运行时）。
#[cfg(test)]
struct ChannelStream {
    rx: mpsc::Receiver<Vec<u8>>,
    buf: Vec<u8>,
    pos: usize,
}

#[cfg(test)]
impl Read for ChannelStream {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.pos >= self.buf.len() {
            match self.rx.recv() {
                Ok(chunk) => {
                    self.buf = chunk;
                    self.pos = 0;
                }
                Err(_) => return Ok(0),
            }
        }
        let n = (self.buf.len() - self.pos).min(out.len());
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

#[cfg(test)]
struct ChannelWriter {
    tx: mpsc::Sender<Vec<u8>>,
}

#[cfg(test)]
impl Write for ChannelWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.tx
            .send(buf.to_vec())
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::BrokenPipe, "closed"))?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
fn duplex_pipe() -> (ChannelStream, ChannelWriter) {
    let (tx, rx) = mpsc::channel();
    (
        ChannelStream {
            rx,
            buf: Vec::new(),
            pos: 0,
        },
        ChannelWriter { tx },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use tempfile::tempdir;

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

    #[test]
    fn converts_windows_paths_with_spaces_and_chinese_to_and_from_file_uri() {
        #[cfg(windows)]
        {
            let p = Path::new(r"C:\项目 目录\Gles Code\测试文件.rs");
            let uri = path_to_file_uri(p).unwrap();
            let s = uri.to_string();
            assert!(s.starts_with("file:///C:/"));
            assert!(s.contains("%20"));
            assert!(!s.contains(' '));
            let back = file_uri_to_path(&s).unwrap();
            assert_eq!(back, p);

            // 验证带 verbatim \\?\ 前缀与小写 %3A 编码的兼容解码
            let verbatim = Path::new(r"\\?\D:\work space\中文.py");
            let v_uri = path_to_file_uri(verbatim).unwrap();
            assert_eq!(
                file_uri_to_path(v_uri.as_str()).unwrap(),
                PathBuf::from(r"D:\work space\中文.py")
            );
            assert_eq!(
                file_uri_to_path("file:///c%3A/demo/a%20b.ts").unwrap(),
                PathBuf::from(r"c:\demo\a b.ts")
            );
        }
    }

    #[test]
    fn converts_utf16_positions_with_chinese_emoji_and_crlf() {
        let text = "let 中文 = \"🚀\";\r\nfn next_line() {}\r\n";
        // "let " = 4, "中文" = 2 UTF-16 units (6 UTF-8 bytes), " = \"" = 4, "🚀" = 2 UTF-16 units (4 UTF-8 bytes)
        let rocket_end = text.find("\";").unwrap();
        let pos = byte_offset_to_utf16_position(text, rocket_end);
        assert_eq!(pos, Position::new(0, 4 + 2 + 4 + 2));
        assert_eq!(utf16_position_to_byte_offset(text, pos), rocket_end);

        let fn_start = text.find("fn next_line").unwrap();
        let pos2 = byte_offset_to_utf16_position(text, fn_start + 3);
        assert_eq!(pos2, Position::new(1, 3));
        assert_eq!(utf16_position_to_byte_offset(text, pos2), fn_start + 3);
    }

    #[test]
    fn mock_lsp_covers_six_languages_lifecycle_cancel_and_crash_recovery() {
        let (c2s_read, c2s_write) = duplex_pipe();
        let (s2c_read, mut s2c_write) = duplex_pipe();

        let opened_langs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let cancelled_ids: Arc<Mutex<Vec<i64>>> = Arc::new(Mutex::new(Vec::new()));
        let saved_uris: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let closed_uris: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

        let opened_ref = Arc::clone(&opened_langs);
        let cancel_ref = Arc::clone(&cancelled_ids);
        let saved_ref = Arc::clone(&saved_uris);
        let closed_ref = Arc::clone(&closed_uris);

        let tmp = tempdir().unwrap();
        let target_file = tmp.path().join("helper.rs");
        let target_uri = path_to_file_uri(&target_file).unwrap();
        let target_uri_str = target_uri.to_string();

        // 启动确定性进程内 Mock LSP 服务端线程
        let server_handle = thread::spawn(move || {
            let mut reader = BufReader::new(c2s_read);
            while let Ok(Some(msg)) = read_lsp_message(&mut reader) {
                let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
                let id = msg.get("id").cloned();
                match method {
                    "initialize" => {
                        // 先向客户端发一条 server-to-client 请求，验证自动回复不死锁
                        let _ = write_lsp_message(
                            &mut s2c_write,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": 9001,
                                "method": "workspace/configuration",
                                "params": { "items": [{ "section": "demo" }] }
                            }),
                        );
                        let _ = write_lsp_message(
                            &mut s2c_write,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "capabilities": {
                                        "textDocumentSync": 1,
                                        "completionProvider": { "triggerCharacters": [".", ":"] },
                                        "definitionProvider": true,
                                        "hoverProvider": true
                                    }
                                }
                            }),
                        );
                    }
                    "initialized" => {
                        // 推送索引进度通知
                        let _ = write_lsp_message(
                            &mut s2c_write,
                            &json!({
                                "jsonrpc": "2.0",
                                "method": "$/progress",
                                "params": {
                                    "token": "idx-1",
                                    "value": { "kind": "begin", "title": "索引项目", "percentage": 50 }
                                }
                            }),
                        );
                    }
                    "textDocument/didOpen" => {
                        let td = &msg["params"]["textDocument"];
                        let lang = td["languageId"].as_str().unwrap_or("").to_string();
                        let uri = td["uri"].as_str().unwrap_or("").to_string();
                        let ver = td["version"].as_i64().unwrap_or(1);
                        opened_ref.lock().push(lang);
                        // 推送一条诊断
                        let _ = write_lsp_message(
                            &mut s2c_write,
                            &json!({
                                "jsonrpc": "2.0",
                                "method": "textDocument/publishDiagnostics",
                                "params": {
                                    "uri": uri,
                                    "version": ver,
                                    "diagnostics": [{
                                        "range": {
                                            "start": { "line": 0, "character": 0 },
                                            "end": { "line": 0, "character": 3 }
                                        },
                                        "severity": 1,
                                        "message": "模拟类型错误"
                                    }]
                                }
                            }),
                        );
                    }
                    "textDocument/didChange" => {
                        let td = &msg["params"]["textDocument"];
                        let uri = td["uri"].as_str().unwrap_or("");
                        let ver = td["version"].as_i64().unwrap_or(2);
                        let _ = write_lsp_message(
                            &mut s2c_write,
                            &json!({
                                "jsonrpc": "2.0",
                                "method": "textDocument/publishDiagnostics",
                                "params": {
                                    "uri": uri,
                                    "version": ver,
                                    "diagnostics": []
                                }
                            }),
                        );
                    }
                    "textDocument/didSave" => {
                        if let Some(u) = msg["params"]["textDocument"]["uri"].as_str() {
                            saved_ref.lock().push(u.to_string());
                        }
                    }
                    "textDocument/didClose" => {
                        if let Some(u) = msg["params"]["textDocument"]["uri"].as_str() {
                            closed_ref.lock().push(u.to_string());
                        }
                    }
                    "textDocument/completion" => {
                        let _ = write_lsp_message(
                            &mut s2c_write,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": [{
                                    "label": "gles_symbol",
                                    "kind": 3,
                                    "detail": "fn() -> usize"
                                }]
                            }),
                        );
                    }
                    "textDocument/definition" => {
                        let _ = write_lsp_message(
                            &mut s2c_write,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "uri": target_uri_str,
                                    "range": {
                                        "start": { "line": 4, "character": 0 },
                                        "end": { "line": 4, "character": 10 }
                                    }
                                }
                            }),
                        );
                    }
                    "textDocument/hover" => {
                        let _ = write_lsp_message(
                            &mut s2c_write,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "contents": { "kind": "markdown", "value": "`fn gles_symbol()`" }
                                }
                            }),
                        );
                    }
                    "$/cancelRequest" => {
                        if let Some(cid) = msg["params"]["id"].as_i64() {
                            cancel_ref.lock().push(cid);
                        }
                    }
                    "simulate/hang_then_crash" => {
                        // 模拟服务端突然崩溃（直接跳出循环关闭 stdout）
                        break;
                    }
                    "shutdown" => {
                        let _ = write_lsp_message(
                            &mut s2c_write,
                            &json!({ "jsonrpc": "2.0", "id": id, "result": Value::Null }),
                        );
                    }
                    "exit" => break,
                    _ => {}
                }
            }
        });

        let events: Arc<Mutex<Vec<LspEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let events_ref = Arc::clone(&events);
        let session = LspSession::from_streams(
            s2c_read,
            c2s_write,
            Arc::new(move |ev| {
                events_ref.lock().push(ev);
            }),
        );

        let init = session
            .initialize(tmp.path(), Duration::from_secs(2))
            .unwrap();
        assert!(init.capabilities.definition_provider.is_some());
        assert_eq!(session.trigger_characters(), vec![".", ":"]);

        // 覆盖 6 门重点语言（含 JSX / TSX）的 didOpen / didChange / didSave / didClose
        for (file, lsp_id) in [
            ("a.rs", "rust"),
            ("a.py", "python"),
            ("a.js", "javascript"),
            ("a.jsx", "javascriptreact"),
            ("a.ts", "typescript"),
            ("a.tsx", "typescriptreact"),
            ("a.c", "c"),
            ("a.cpp", "cpp"),
        ] {
            let uri = path_to_file_uri(&tmp.path().join(file)).unwrap();
            session.did_open(&uri, lsp_id, 1, "demo").unwrap();
            session.did_change_full(&uri, 2, "demo_v2").unwrap();
            session.did_save(&uri, Some("demo_v2")).unwrap();
            session.did_close(&uri).unwrap();
        }

        let main_uri = path_to_file_uri(&tmp.path().join("a.rs")).unwrap();
        let comp = session
            .completion(&main_uri, Position::new(0, 2), None, Duration::from_secs(2), None)
            .unwrap()
            .unwrap();
        match comp {
            CompletionResponse::Array(items) => assert_eq!(items[0].label, "gles_symbol"),
            _ => panic!("expected array completion"),
        }

        let defs = session
            .definition(&main_uri, Position::new(0, 2), Duration::from_secs(2), None)
            .unwrap();
        assert_eq!(defs.len(), 1);
        assert_eq!(
            file_uri_to_path(defs[0].target_uri.as_str()).unwrap(),
            target_file
        );
        assert_eq!(defs[0].target_selection_range.start.line, 4);

        let hover = session
            .hover(&main_uri, Position::new(0, 2), Duration::from_secs(2))
            .unwrap();
        assert!(hover.is_some());

        // 测试取消请求通知
        let (cid, _rx) = session.start_request("custom/slow", json!({})).unwrap();
        session.cancel_request(cid).unwrap();

        // 触发模拟崩溃，验证 pending 请求立即报错且触发 ServerExited 而不死锁
        let crash_res =
            session.request("simulate/hang_then_crash", json!({}), Duration::from_secs(2));
        assert!(crash_res.is_err());

        let _ = server_handle.join();
        assert_eq!(opened_langs.lock().len(), 8);
        assert_eq!(saved_uris.lock().len(), 8);
        assert_eq!(closed_uris.lock().len(), 8);
        assert!(cancelled_ids.lock().contains(&cid));

        // 确认诊断、进度与退出事件均已收到
        let evs = events.lock();
        assert!(evs.iter().any(|e| matches!(e, LspEvent::Progress { .. })));
        assert!(evs.iter().any(|e| matches!(e, LspEvent::Diagnostics { diagnostics, .. } if !diagnostics.is_empty())));
        assert!(evs.iter().any(|e| matches!(e, LspEvent::ServerExited { .. })));
    }

    /// 真实 `rust-analyzer` 临时项目集成测试：
    /// 仅当本机 PATH 存在 `rust-analyzer` 时运行，验证真实握手、跨文件跳转定义与优雅退出。
    #[test]
    fn real_rust_analyzer_temp_project_end_to_end() {
        let probe = Command::new("rust-analyzer").arg("--version").output();
        if !probe.is_ok_and(|o| o.status.success()) {
            eprintln!("跳过真实 rust-analyzer 集成测试：本机未安装 rust-analyzer");
            return;
        }

        let tmp = tempdir().unwrap();
        std::fs::write(
            tmp.path().join("Cargo.toml"),
            "[package]\nname = \"ra_smoke\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(tmp.path().join("src")).unwrap();
        let helper_path = tmp.path().join("src").join("helper.rs");
        let main_path = tmp.path().join("src").join("main.rs");
        let helper_code = "pub fn compute_magic_answer(x: i32) -> i32 {\n    x + 42\n}\n";
        let main_code = "mod helper;\nfn main() {\n    let v = helper::compute_magic_answer(1);\n    let _ = v;\n}\n";
        std::fs::write(&helper_path, helper_code).unwrap();
        std::fs::write(&main_path, main_code).unwrap();

        let events: Arc<Mutex<Vec<LspEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let ev_ref = Arc::clone(&events);
        let session = LspSession::spawn(
            "rust-analyzer",
            &[],
            tmp.path(),
            Arc::new(move |ev| {
                ev_ref.lock().push(ev);
            }),
        )
        .unwrap();

        let init = session
            .initialize(tmp.path(), Duration::from_secs(15))
            .unwrap();
        assert!(init.capabilities.definition_provider.is_some());

        let helper_uri = path_to_file_uri(&helper_path).unwrap();
        let main_uri = path_to_file_uri(&main_path).unwrap();
        session.did_open(&helper_uri, "rust", 1, helper_code).unwrap();
        session.did_open(&main_uri, "rust", 1, main_code).unwrap();

        // 轮询等待 rust-analyzer 索引完成并响应跨文件跳转到 helper.rs
        let target_offset = main_code.find("compute_magic_answer").unwrap() + 4;
        let target_pos = byte_offset_to_utf16_position(main_code, target_offset);
        let mut found_helper = false;
        for _ in 0..30 {
            if let Ok(links) = session.definition(&main_uri, target_pos, Duration::from_secs(5), None)
                && links.iter().any(|l| {
                    file_uri_to_path(l.target_uri.as_str())
                        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                        .as_deref()
                        == Some("helper.rs")
                })
            {
                found_helper = true;
                break;
            }
            thread::sleep(Duration::from_millis(500));
        }

        // 同时验证补全可返回真实符号
        let comp_offset = main_code.find("compute_magic_answer").unwrap() + 7;
        let comp_pos = byte_offset_to_utf16_position(main_code, comp_offset);
        let comp = session
            .completion(&main_uri, comp_pos, None, Duration::from_secs(5), None)
            .ok()
            .flatten();

        session.shutdown();
        assert!(session.is_exited());
        assert!(
            found_helper,
            "rust-analyzer 应能跨文件跳转到 src/helper.rs 中的 compute_magic_answer"
        );
        assert!(
            comp.is_some(),
            "rust-analyzer 应能返回有效补全结果"
        );
    }
}
