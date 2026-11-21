use crate::{unix_millis, SourceError};
use reqwest::{
    blocking::Client,
    header::{HeaderValue, RETRY_AFTER},
    redirect, retry, StatusCode,
};
use std::{
    io::Read,
    time::{Duration, Instant, SystemTime},
};

const ENDPOINT: &str = "https://hookscreener.com/v1/p/derivatives/funding/rates";
const MAX_BYTES: u64 = 4 * 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

pub(super) enum Response {
    Rates(Vec<u8>),
    Rejected(SourceError),
    Deferred { until: i64, seconds: u64 },
}

pub(super) fn client() -> Result<Client, SourceError> {
    Client::builder()
        .https_only(true)
        .redirect(redirect::Policy::none())
        .retry(retry::never())
        .connect_timeout(Duration::from_secs(5))
        .timeout(REQUEST_TIMEOUT)
        .build()
        .map_err(|_| SourceError::Network)
}

pub(super) fn fetch(client: &Client, key: HeaderValue) -> Result<Response, SourceError> {
    let deadline = Instant::now() + REQUEST_TIMEOUT;
    let response = client
        .get(ENDPOINT)
        .header("X-API-Key", key)
        .send()
        .map_err(|e| {
            if e.is_timeout() {
                SourceError::Timeout
            } else {
                SourceError::Network
            }
        })?;
    decode_response(response, deadline)
}

fn decode_response(
    mut response: reqwest::blocking::Response,
    deadline: Instant,
) -> Result<Response, SourceError> {
    let status = response.status();
    if status == StatusCode::TOO_MANY_REQUESTS
        || (status == StatusCode::SERVICE_UNAVAILABLE
            && response.headers().contains_key(RETRY_AFTER))
    {
        return retry_after(response.headers().get(RETRY_AFTER), SystemTime::now());
    }
    match status {
        StatusCode::OK => {}
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            return Ok(Response::Rejected(SourceError::AccessDenied))
        }
        StatusCode::SERVICE_UNAVAILABLE => {
            return Ok(Response::Rejected(SourceError::ServiceUnavailable))
        }
        s if s.is_server_error() => return Err(SourceError::ServiceUnavailable),
        _ => return Err(SourceError::InvalidResponse),
    }
    if response
        .content_length()
        .is_some_and(|size| size > MAX_BYTES)
    {
        return Err(SourceError::InvalidResponse);
    }
    let mut body = Vec::new();
    let mut chunk = [0; 16 * 1024];
    loop {
        if Instant::now() >= deadline {
            return Err(SourceError::Timeout);
        }
        let n = response.read(&mut chunk).map_err(|e| {
            if e.kind() == std::io::ErrorKind::TimedOut {
                SourceError::Timeout
            } else {
                SourceError::Network
            }
        })?;
        if n == 0 {
            break;
        }
        if (body.len() + n) as u64 > MAX_BYTES {
            return Err(SourceError::InvalidResponse);
        }
        body.extend_from_slice(&chunk[..n]);
    }
    Ok(Response::Rates(body))
}

fn retry_after(header: Option<&HeaderValue>, now: SystemTime) -> Result<Response, SourceError> {
    let now_ms = unix_millis(now)?;
    let until = header
        .and_then(|value| value.to_str().ok())
        .and_then(|value| {
            if let Ok(seconds) = value.parse::<u64>() {
                let ms = i64::try_from(seconds)
                    .unwrap_or(i64::MAX)
                    .saturating_mul(1_000);
                return Some(now_ms.saturating_add(ms));
            }
            httpdate::parse_http_date(value)
                .ok()
                .and_then(|time| unix_millis(time).ok())
        })
        .unwrap_or_else(|| now_ms.saturating_add(crate::quota::DAY_MS))
        .max(now_ms.saturating_add(1_000));
    let seconds = (until - now_ms).unsigned_abs().div_ceil(1_000);
    Ok(Response::Deferred { until, seconds })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    fn decode(status: u16, body: Vec<u8>, deadline: Instant) -> Result<Response, SourceError> {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            loop {
                line.clear();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
            }
            write!(
                stream,
                "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            // The reader intentionally drops oversized and unsuccessful responses.
            let _ = stream.write_all(&body);
        });
        let client = Client::builder()
            .no_proxy()
            .redirect(redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let response = client.get(url).send().unwrap();
        let result = decode_response(response, deadline);
        server.join().unwrap();
        result
    }

    #[test]
    fn classifies_auth_redirect_server_and_throttle_responses_without_exposing_bodies() {
        for (status, expected) in [
            (401, SourceError::AccessDenied),
            (403, SourceError::AccessDenied),
            (503, SourceError::ServiceUnavailable),
        ] {
            assert!(
                matches!(decode(status, b"private diagnostic".to_vec(), Instant::now()), Ok(Response::Rejected(e)) if e == expected)
            );
        }
        assert!(matches!(
            decode(302, Vec::new(), Instant::now()),
            Err(SourceError::InvalidResponse)
        ));
        assert!(matches!(
            decode(502, Vec::new(), Instant::now()),
            Err(SourceError::ServiceUnavailable)
        ));
        assert!(matches!(
            decode(429, Vec::new(), Instant::now()),
            Ok(Response::Deferred {
                seconds: 86_400,
                ..
            })
        ));
    }

    #[test]
    fn enforces_size_and_deadline_on_a_successful_response() {
        let deadline = Instant::now() + REQUEST_TIMEOUT;
        assert!(
            matches!(decode(200,b"{}".to_vec(),deadline), Ok(Response::Rates(body)) if body == b"{}")
        );
        assert!(matches!(
            decode(200, vec![0; MAX_BYTES as usize + 1], deadline),
            Err(SourceError::InvalidResponse)
        ));
        assert!(matches!(
            decode(200, vec![0; 1], Instant::now()),
            Err(SourceError::Timeout)
        ));
    }

    #[test]
    fn understands_both_retry_after_formats_and_a_missing_header() {
        let now = UNIX_EPOCH + Duration::from_secs(100);
        let date = httpdate::fmt_http_date(now + Duration::from_secs(12));
        for (header, expected) in [
            (Some("10"), 10),
            (Some(date.as_str()), 12),
            (Some("bad"), 86_400),
            (None, 86_400),
            (Some("0"), 1),
        ] {
            let header = header.map(|value| HeaderValue::from_str(value).unwrap());
            assert!(
                matches!(retry_after(header.as_ref(), now), Ok(Response::Deferred { seconds, .. }) if seconds == expected)
            );
        }
    }
}
