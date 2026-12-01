use crate::{Error, Venue};
use reqwest::{redirect, retry, Client, Request, StatusCode};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::time::Duration;
use zeroize::Zeroizing;

const MAX_RESPONSE_BYTES: usize = 256 * 1024;

pub(super) fn client() -> Result<Client, Error> {
    Client::builder()
        .https_only(true)
        .redirect(redirect::Policy::none())
        .retry(retry::never())
        .no_proxy()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| Error::Unavailable)
}

pub(super) async fn get<T: for<'de> Deserialize<'de>>(
    client: &Client,
    request: Request,
    venue: Venue,
) -> Result<T, Error> {
    get_with_time(client, request, venue)
        .await
        .map(|(value, _)| value)
}

pub(super) async fn get_with_time<T: for<'de> Deserialize<'de>>(
    client: &Client,
    request: Request,
    venue: Venue,
) -> Result<(T, Option<i64>), Error> {
    let mut response = client
        .execute(request)
        .await
        .map_err(|_| Error::Unavailable)?;
    let status = response.status();
    if status == StatusCode::TOO_MANY_REQUESTS
        || status.is_server_error()
        || status.is_redirection()
    {
        return Err(http_error(status));
    }
    if response
        .content_length()
        .is_some_and(|bytes| bytes > MAX_RESPONSE_BYTES as u64)
    {
        return Err(http_error(status));
    }
    let mut body = Zeroizing::new(Vec::new());
    while let Some(chunk) = response.chunk().await.map_err(|_| Error::Unavailable)? {
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(http_error(status));
        }
        body.extend_from_slice(&chunk);
    }
    decode_with_time(venue, status, &body)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BybitEnvelope<'a> {
    ret_code: i32,
    time: Option<i64>,
    #[serde(borrow)]
    result: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct OkxEnvelope<'a> {
    #[serde(borrow)]
    code: &'a str,
    #[serde(borrow)]
    data: Option<&'a RawValue>,
}

fn http_error(status: StatusCode) -> Error {
    match status {
        StatusCode::UNAUTHORIZED => Error::Rejected,
        StatusCode::FORBIDDEN => Error::IpRestricted,
        StatusCode::TOO_MANY_REQUESTS => Error::RateLimited,
        status if status.is_server_error() => Error::Unavailable,
        _ => Error::InvalidResponse,
    }
}

#[cfg(test)]
pub(super) fn decode<T: for<'de> Deserialize<'de>>(
    venue: Venue,
    status: StatusCode,
    body: &[u8],
) -> Result<T, Error> {
    decode_with_time(venue, status, body).map(|(value, _)| value)
}

pub(super) fn decode_with_time<T: for<'de> Deserialize<'de>>(
    venue: Venue,
    status: StatusCode,
    body: &[u8],
) -> Result<(T, Option<i64>), Error> {
    let fallback = http_error(status);
    let (value, time) = match venue {
        Venue::Bybit => {
            let reply: BybitEnvelope<'_> = serde_json::from_slice(body).map_err(|_| fallback)?;
            match reply.ret_code {
                0 => (reply.result, reply.time),
                -1 | 10002 => return Err(Error::Clock),
                // Bybit also returns 10003 for an invalid/revoked key.
                -2015 | 33004 | 10003 | 10004 | 10007 => return Err(Error::Rejected),
                10005 | 10008 | 10024 | 10027 | 110067 | 110088 => return Err(Error::Restricted),
                10009 | 10010 => return Err(Error::IpRestricted),
                429 | 10006 => return Err(Error::RateLimited),
                10000 | 10016 => return Err(Error::Unavailable),
                _ => return Err(fallback),
            }
        }
        Venue::Okx => {
            let reply: OkxEnvelope<'_> = serde_json::from_slice(body).map_err(|_| fallback)?;
            match reply.code {
                "0" => (reply.data, None),
                "50101" => return Err(Error::WrongEnvironment),
                "50102" | "50112" => return Err(Error::Clock),
                "50105" | "50111" | "50113" | "50114" | "50119" => return Err(Error::Rejected),
                "50019" | "50030" | "50100" | "50120" | "50123" => return Err(Error::Restricted),
                "50110" | "50118" | "50121" => return Err(Error::IpRestricted),
                "50011" => return Err(Error::RateLimited),
                "50001" | "50004" | "50013" | "50026" => return Err(Error::Unavailable),
                _ => return Err(fallback),
            }
        }
    };
    if status != StatusCode::OK {
        return Err(fallback);
    }
    serde_json::from_str(value.ok_or(Error::InvalidResponse)?.get())
        .map(|value| (value, time))
        .map_err(|_| Error::InvalidResponse)
}
