//! Minimal HTTP/1.1 handling for the local studio server.
//!
//! It serves one request per connection, bounds every input and supports only
//! what the bundled page needs.

use std::io::{BufRead, BufReader, Read, Write};

/// Largest accepted request line plus headers.
pub const MAX_HEAD_BYTES: u64 = 16 * 1024;
/// Largest accepted request body.
pub const MAX_BODY_BYTES: usize = 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    /// Path without the query string.
    pub path: String,
    pub host: Option<String>,
    pub origin: Option<String>,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadError {
    Malformed,
    HeadTooLarge,
    BodyTooLarge,
}

impl ReadError {
    pub fn status(self) -> u16 {
        match self {
            ReadError::Malformed => 400,
            ReadError::HeadTooLarge => 431,
            ReadError::BodyTooLarge => 413,
        }
    }
}

pub fn read_request(stream: impl Read) -> Result<Request, ReadError> {
    let mut reader = BufReader::new(stream);
    let mut head = (&mut reader).take(MAX_HEAD_BYTES);
    let mut line = String::new();
    let mut next_line = |line: &mut String| -> Result<(), ReadError> {
        line.clear();
        let read = head.read_line(line).map_err(|_| ReadError::Malformed)?;
        if line.ends_with('\n') {
            line.truncate(line.trim_end_matches(['\r', '\n']).len());
            Ok(())
        } else if read == 0 && head.limit() > 0 {
            Err(ReadError::Malformed)
        } else if head.limit() == 0 {
            Err(ReadError::HeadTooLarge)
        } else {
            Err(ReadError::Malformed)
        }
    };

    next_line(&mut line)?;
    let mut parts = line.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(ReadError::Malformed);
    };
    if !version.starts_with("HTTP/1.") || !target.starts_with('/') {
        return Err(ReadError::Malformed);
    }
    let mut request = Request {
        method: method.to_string(),
        path: target.split('?').next().unwrap_or_default().to_string(),
        host: None,
        origin: None,
        content_type: None,
        body: Vec::new(),
    };
    let mut content_length = None;
    loop {
        next_line(&mut line)?;
        if line.is_empty() {
            break;
        }
        let (name, value) = line.split_once(':').ok_or(ReadError::Malformed)?;
        let value = value.trim().to_string();
        match name.to_ascii_lowercase().as_str() {
            "host" => request.host = Some(value),
            "origin" => request.origin = Some(value),
            "content-type" => request.content_type = Some(value),
            "content-length" => {
                let length: usize = value.parse().map_err(|_| ReadError::Malformed)?;
                if content_length.replace(length).is_some() {
                    return Err(ReadError::Malformed);
                }
            }
            // Chunked bodies are not needed by the bundled page.
            "transfer-encoding" => return Err(ReadError::Malformed),
            _ => {}
        }
    }
    let length = content_length.unwrap_or(0);
    if length > MAX_BODY_BYTES {
        return Err(ReadError::BodyTooLarge);
    }
    request.body = vec![0; length];
    reader
        .read_exact(&mut request.body)
        .map_err(|_| ReadError::Malformed)?;
    Ok(request)
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

pub fn write_response(
    mut stream: impl Write,
    status: u16,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status} {}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\
         Cache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Referrer-Policy: no-referrer\r\n\
         Content-Security-Policy: default-src 'self'; \
         img-src 'self' data: blob: https://tiles.openfreemap.org https://s3.amazonaws.com; \
         connect-src 'self' https://tiles.openfreemap.org https://s3.amazonaws.com; \
         frame-ancestors 'none'\r\n\
         Referrer-Policy: no-referrer\r\n\r\n",
        reason(status),
        body.len()
    )?;
    stream.write_all(body)?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_post_with_body() {
        let raw = b"POST /api/run?x=1 HTTP/1.1\r\nHost: localhost:1\r\nContent-Length: 2\r\n\r\n{}";
        let request = read_request(&raw[..]).expect("valid");
        assert_eq!(request.method, "POST");
        assert_eq!(request.path, "/api/run");
        assert_eq!(request.host.as_deref(), Some("localhost:1"));
        assert_eq!(request.body, b"{}");
    }

    #[test]
    fn rejects_oversized_and_malformed_requests() {
        let head = format!("GET / HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(20_000));
        assert_eq!(read_request(head.as_bytes()), Err(ReadError::HeadTooLarge));
        let body = format!(
            "POST / HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
            MAX_BODY_BYTES + 1
        );
        assert_eq!(read_request(body.as_bytes()), Err(ReadError::BodyTooLarge));
        for raw in [
            "GET / HTTP/1.1",
            "GET\r\n\r\n",
            "GET / HTTP/1.1\r\nContent-Length: -1\r\n\r\n",
            "POST / HTTP/1.1\r\nContent-Length: 4\r\n\r\nab",
            "POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n",
        ] {
            assert_eq!(
                read_request(raw.as_bytes()),
                Err(ReadError::Malformed),
                "{raw}"
            );
        }
    }
}
