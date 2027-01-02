use anyhow::Result;
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct RegistryExtension {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub download_count: u64,
    #[serde(default)]
    pub repository: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ZedApiResponse {
    #[serde(default)]
    data: Vec<RegistryExtension>,
}

/// 查询 Zed 官方扩展索引 API（基于 Windows 原生 WinHTTP，自动复用系统代理与 TLS 证书库，超时严格限制）。
pub fn search_zed_registry(query: &str) -> Result<Vec<RegistryExtension>> {
    let mut path = "/extensions".to_string();
    let trimmed = query.trim();
    if !trimmed.is_empty() {
        path.push_str("?filter=");
        path.push_str(&url_encode(trimmed));
    }

    let body = https_get_bytes("api.zed.dev", &path, 6_000)?;
    let resp: ZedApiResponse = serde_json::from_slice(&body)?;
    Ok(resp.data)
}

#[cfg(windows)]
fn https_get_bytes(host: &str, path: &str, timeout_ms: i32) -> Result<Vec<u8>> {
    use std::ffi::c_void;

    use anyhow::{Context, bail};
    use windows::Win32::Networking::WinHttp::{
        INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
        WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders,
        WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    };
    use windows::core::PCWSTR;

    struct WinHttpHandle(*mut c_void);
    impl Drop for WinHttpHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
    let to_wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };

    let agent_w = to_wide("GlesCode/0.2");
    let host_w = to_wide(host);
    let verb_w = to_wide("GET");
    let path_w = to_wide(path);

    unsafe {
        let session = WinHttpOpen(
            PCWSTR(agent_w.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err(windows::core::Error::from_thread()).context("初始化 WinHTTP 会话失败");
        }
        let session = WinHttpHandle(session);
        let _ = WinHttpSetTimeouts(session.0, timeout_ms, timeout_ms, timeout_ms, timeout_ms);

        let connect = WinHttpConnect(
            session.0,
            PCWSTR(host_w.as_ptr()),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        );
        if connect.is_null() {
            return Err(windows::core::Error::from_thread()).context("连接扩展索引服务器失败");
        }
        let connect = WinHttpHandle(connect);

        let request = WinHttpOpenRequest(
            connect.0,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if request.is_null() {
            return Err(windows::core::Error::from_thread()).context("创建 HTTPS 请求失败");
        }
        let request = WinHttpHandle(request);

        WinHttpSendRequest(request.0, None, None, 0, 0, 0).context("发送 HTTPS 请求失败")?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).context("接收 HTTPS 响应失败")?;

        let mut status: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut c_void),
            &mut status_len,
            std::ptr::null_mut(),
        )
        .context("读取 HTTP 状态码失败")?;
        if !(200..300).contains(&status) {
            bail!("扩展索引服务返回错误状态码: HTTP {status}");
        }

        let mut body = Vec::new();
        loop {
            let mut avail: u32 = 0;
            WinHttpQueryDataAvailable(request.0, &mut avail).context("查询响应数据长度失败")?;
            if avail == 0 {
                break;
            }
            let to_read = avail as usize;
            if body.len().saturating_add(to_read) > MAX_RESPONSE_BYTES {
                bail!("扩展索引响应体积超出安全限制");
            }
            let start = body.len();
            body.resize(start + to_read, 0);
            let mut read_bytes: u32 = 0;
            WinHttpReadData(
                request.0,
                body[start..].as_mut_ptr() as *mut c_void,
                avail,
                &mut read_bytes,
            )
            .context("读取响应数据失败")?;
            body.truncate(start + read_bytes as usize);
            if read_bytes == 0 {
                break;
            }
        }
        Ok(body)
    }
}

#[cfg(not(windows))]
fn https_get_bytes(_host: &str, _path: &str, _timeout_ms: i32) -> Result<Vec<u8>> {
    anyhow::bail!("当前平台暂未实现内置 HTTPS 扩展索引客户端")
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_query_and_parses_registry_response() {
        assert_eq!(url_encode("rust theme"), "rust%20theme");
        let parsed: ZedApiResponse = serde_json::from_str(
            r#"{"data":[{"id":"one-dark","name":"One Dark","version":"1.0.0"}]}"#,
        )
        .unwrap();
        assert_eq!(parsed.data.len(), 1);
        assert_eq!(parsed.data[0].id, "one-dark");
    }
}
