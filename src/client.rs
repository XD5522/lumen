//! CLI 与守护进程通信用的轻量本地 HTTP 客户端（仅访问 127.0.0.1，无 TLS 依赖）。

use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ClientError {
    #[error("守护进程未运行或无法连接（127.0.0.1:{port}：{reason}）。请先执行 `lumen start` 或 `lumen open` 启动。")]
    Unavailable { port: u16, reason: String },
    #[error("{message}")]
    Api { status: u16, message: String },
    #[error("守护进程响应异常：{0}")]
    Protocol(String),
}

impl ClientError {
    pub fn is_unavailable(&self) -> bool {
        matches!(self, ClientError::Unavailable { .. })
    }
}

#[derive(Clone, Debug)]
pub struct ApiClient {
    port: u16,
    connect_timeout: Duration,
    io_timeout: Duration,
}

impl ApiClient {
    /// 普通命令：连接超时较短，读写超时足够等待后端重试/同步完成。
    pub fn new(port: u16) -> Self {
        Self {
            port,
            connect_timeout: Duration::from_millis(700),
            io_timeout: Duration::from_secs(40),
        }
    }

    /// 健康探针：超时更短，用来判断守护进程是否存活。
    pub fn probe_client(port: u16) -> Self {
        Self {
            port,
            connect_timeout: Duration::from_millis(350),
            io_timeout: Duration::from_millis(1200),
        }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn probe(&self) -> Result<Value, ClientError> {
        self.get("/api/health")
    }

    pub fn get(&self, path: &str) -> Result<Value, ClientError> {
        self.request("GET", path, None)
    }

    pub fn post(&self, path: &str, body: Value) -> Result<Value, ClientError> {
        self.request("POST", path, Some(&body))
    }

    pub fn patch(&self, path: &str, body: Value) -> Result<Value, ClientError> {
        self.request("PATCH", path, Some(&body))
    }

    pub fn delete(&self, path: &str) -> Result<Value, ClientError> {
        self.request("DELETE", path, None)
    }

    pub fn request(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, ClientError> {
        let body_bytes: Vec<u8> = match body {
            Some(v) => serde_json::to_vec(v).map_err(|e| ClientError::Protocol(format!("序列化请求失败：{e}")))?,
            None => Vec::new(),
        };
        let addr = SocketAddr::from(([127, 0, 0, 1], self.port));
        let mut stream = TcpStream::connect_timeout(&addr, self.connect_timeout).map_err(|e| ClientError::Unavailable {
            port: self.port,
            reason: e.to_string(),
        })?;
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(self.io_timeout));
        let _ = stream.set_write_timeout(Some(self.io_timeout));

        let head = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAccept: application/json\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            self.port,
            body_bytes.len()
        );
        stream
            .write_all(head.as_bytes())
            .and_then(|_| stream.write_all(&body_bytes))
            .and_then(|_| stream.flush())
            .map_err(|e| ClientError::Protocol(format!("发送请求失败：{e}")))?;

        let mut raw = Vec::new();
        stream
            .read_to_end(&mut raw)
            .map_err(|e| ClientError::Protocol(format!("读取响应失败：{e}")))?;
        parse_http_response(&raw)
    }
}

/// 解析极简 HTTP 响应（支持 Content-Length、Connection: close 与 chunked）。
pub fn parse_http_response(raw: &[u8]) -> Result<Value, ClientError> {
    let header_end = find_bytes(raw, b"\r\n\r\n")
        .ok_or_else(|| ClientError::Protocol("响应缺少 HTTP 头部结束标记".to_string()))?;
    let head = std::str::from_utf8(&raw[..header_end])
        .map_err(|_| ClientError::Protocol("响应头不是有效 UTF-8".to_string()))?;
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    let mut parts = status_line.split_whitespace();
    let _http_version = parts.next();
    let status: u16 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| ClientError::Protocol(format!("无法解析状态行：{status_line}")))?;
    let mut chunked = false;
    let mut body_len: Option<usize> = None;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let name = name.trim().to_ascii_lowercase();
            let value = value.trim();
            if name == "transfer-encoding" && value.to_ascii_lowercase().contains("chunked") {
                chunked = true;
            } else if name == "content-length" {
                body_len = value.parse().ok();
            }
        }
    }
    let decoded: Vec<u8>;
    let mut body = &raw[header_end + 4..];
    if chunked {
        decoded = decode_chunked(body)?;
        body = &decoded;
    } else if let Some(len) = body_len {
        if body.len() >= len {
            body = &body[..len];
        }
    }

    if (200..300).contains(&status) {
        if body.is_empty() {
            return Ok(json!({}));
        }
        return serde_json::from_slice(body)
            .map_err(|e| ClientError::Protocol(format!("守护进程返回的 JSON 无效：{e}")));
    }
    let parsed: Option<Value> = serde_json::from_slice(body).ok();
    let message = parsed
        .as_ref()
        .and_then(|v| v.get("error"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| {
            let text = String::from_utf8_lossy(body).trim().to_string();
            if text.is_empty() { format!("HTTP {status}") } else { text }
        });
    Err(ClientError::Api { status, message })
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn decode_chunked(mut data: &[u8]) -> Result<Vec<u8>, ClientError> {
    let mut out = Vec::new();
    loop {
        let line_end = find_bytes(data, b"\r\n")
            .ok_or_else(|| ClientError::Protocol("chunked 响应缺少块长度".to_string()))?;
        let line = std::str::from_utf8(&data[..line_end])
            .map_err(|_| ClientError::Protocol("chunked 块长度不是 UTF-8".to_string()))?;
        let size_text = line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_text, 16)
            .map_err(|_| ClientError::Protocol(format!("chunked 块长度无效：{size_text}")))?;
        data = &data[line_end + 2..];
        if size == 0 {
            break;
        }
        let end = size
            .checked_add(2)
            .ok_or_else(|| ClientError::Protocol("chunked 块长度溢出".to_string()))?;
        if data.len() < end {
            return Err(ClientError::Protocol("chunked 响应不完整".to_string()));
        }
        out.extend_from_slice(&data[..size]);
        data = &data[end..];
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_json_success_with_content_length() {
        let raw = b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 11\r\n\r\n{\"ok\":true}";
        let v = parse_http_response(raw).unwrap();
        assert_eq!(v["ok"], true);
    }

    #[test]
    fn parses_json_success_with_chunked_encoding() {
        let raw = b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n7\r\n{\"ok\":1\r\n1\r\n}\r\n0\r\n\r\n";
        let v = parse_http_response(raw).unwrap();
        assert_eq!(v["ok"], 1);
    }

    #[test]
    fn extracts_api_error_message() {
        let raw = "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\ncontent-length: 42\r\n\r\n{\"error\":\"亮度必须在 1 到 100 之间\"}".as_bytes();
        // content-length above is deliberately not exact; parser trusts the actual body when shorter than declared.
        let err = parse_http_response(raw).unwrap_err();
        match err {
            ClientError::Api { status, message } => {
                assert_eq!(status, 400);
                assert!(message.contains("亮度必须"));
            }
            other => panic!("unexpected error: {other}"),
        }
    }

    #[test]
    fn unavailable_error_is_flagged() {
        let err = ClientError::Unavailable { port: 1, reason: "refused".into() };
        assert!(err.is_unavailable());
        assert!(err.to_string().contains("lumen start"));
    }

    #[test]
    fn chunked_size_overflow_is_a_protocol_error_not_a_panic() {
        let raw = b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\nffffffffffffffff\r\n";
        let err = parse_http_response(raw).unwrap_err();
        assert!(matches!(err, ClientError::Protocol(_)), "unexpected error: {err:?}");
    }
}
