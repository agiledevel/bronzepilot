//! Complete-response limits for the fixture's private API client.

use std::{future::poll_fn, pin::Pin, time::Duration};

use http_body::Body as _;
use kube::{Client, client::Body};
use serde::de::DeserializeOwned;
use tokio::time::{Instant, timeout_at};
use zeroize::Zeroizing;

const RESPONSE_BYTES: usize = 8 * 1024 * 1024;
pub(super) const REQUEST_LIMIT: Duration = Duration::from_secs(30);

pub(super) type FixtureRequest = Result<http::Request<Vec<u8>>, kube::core::request::Error>;

/// Safe request outcomes. A lost or unusable response cannot prove refusal.
pub(super) enum RequestError {
    NotSent,
    Status(u16),
    Lost,
}

/// Reads at most one bounded response, including error responses, with an
/// absolute deadline from dispatch through the last body frame.
pub(super) async fn request(
    client: &Client,
    request: FixtureRequest,
    limit: Duration,
) -> Result<Zeroizing<Vec<u8>>, RequestError> {
    let request = request.map_err(|_| RequestError::NotSent)?;
    let deadline = Instant::now() + limit;
    timeout_at(deadline, async {
        let response = client
            .send(request.map(Body::from))
            .await
            .map_err(|_| RequestError::Lost)?;
        let status = response.status();
        let mut body = response.into_body();
        let mut bytes = Zeroizing::new(Vec::new());
        while let Some(frame) = poll_fn(|cx| Pin::new(&mut body).poll_frame(cx)).await {
            let frame = frame.map_err(|_| RequestError::Lost)?;
            if Instant::now() >= deadline {
                return Err(RequestError::Lost);
            }
            if let Some(data) = frame.data_ref() {
                if data.len() > RESPONSE_BYTES - bytes.len() {
                    return Err(RequestError::Lost);
                }
                bytes.extend_from_slice(data);
            }
        }
        if Instant::now() >= deadline {
            return Err(RequestError::Lost);
        }
        if status.is_success() {
            Ok(bytes)
        } else {
            Err(RequestError::Status(status.as_u16()))
        }
    })
    .await
    .unwrap_or(Err(RequestError::Lost))
}

/// Decodes a complete response. Malformed JSON leaves the mutation effect unknown.
pub(super) fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, RequestError> {
    serde_json::from_slice(bytes).map_err(|_| RequestError::Lost)
}
