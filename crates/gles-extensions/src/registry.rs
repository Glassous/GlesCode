use std::time::Duration;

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

/// 查询 Zed 官方扩展索引 API（超时严格限制，离线时不阻塞工作台）。
pub fn search_zed_registry(query: &str) -> Result<Vec<RegistryExtension>> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(6))
        .user_agent("GlesCode/0.2")
        .build()?;

    let mut url = "https://api.zed.dev/extensions".to_string();
    let trimmed = query.trim();
    if !trimmed.is_empty() {
        url.push_str("?filter=");
        url.push_str(&url_encode(trimmed));
    }

    let resp: ZedApiResponse = client.get(&url).send()?.error_for_status()?.json()?;
    Ok(resp.data)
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
