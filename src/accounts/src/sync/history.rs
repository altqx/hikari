use serde::{Deserialize, Serialize};

use crate::client::{AccountClient, ConditionalGet};
use crate::error::AccountError;
use crate::sync::{SyncKindId, SyncPayload};

/// Metadata for one version retained in the server's rolling 20-version history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryVersion {
    pub version_id: String,
    pub etag: String,
    pub created_at: u64,
    pub bytes: u64,
}

/// Response from `GET /v1/sync/resources/:kind/history`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryList {
    pub kind: String,
    #[serde(default)]
    pub versions: Vec<HistoryVersion>,
}

/// Decrypted snapshot returned by `GET /v1/sync/resources/:kind/history/:version_id`.
#[derive(Debug, Clone, PartialEq)]
pub struct HistorySnapshot {
    pub kind: SyncKindId,
    pub version_id: String,
    pub etag: Option<String>,
    pub payload: SyncPayload,
}

/// Response from `POST /v1/sync/reset`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResetSyncResponse {
    pub sync_epoch: String,
}

#[derive(Serialize)]
struct ResetSyncRequest<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    kinds: Option<Vec<&'a str>>,
}

/// Lists up to 20 server-retained versions for `kind`, ordered newest-first.
pub fn list_history(client: &AccountClient, kind: SyncKindId) -> Result<HistoryList, AccountError> {
    let path = format!("/v1/sync/resources/{}/history", kind.api_name());
    match client.get_with_etag(&path, None)? {
        ConditionalGet::Ok(res) => serde_json::from_slice(&res.body)
            .map_err(|e| AccountError::InvalidResponse(format!("invalid history list JSON: {e}"))),
        ConditionalGet::NotModified => Err(AccountError::InvalidResponse(
            "unexpected 304 for unconditional history request".to_owned(),
        )),
    }
}

/// Fetches a specific historical snapshot for `kind` and `version_id`.
pub fn fetch_history_version(
    client: &AccountClient,
    kind: SyncKindId,
    version_id: &str,
) -> Result<HistorySnapshot, AccountError> {
    if !is_safe_version_id(version_id) {
        return Err(AccountError::BadRequest {
            code: "invalid_request".to_owned(),
            message: "invalid history version_id".to_owned(),
        });
    }
    let path = format!(
        "/v1/sync/resources/{}/history/{version_id}",
        kind.api_name()
    );
    match client.get_with_etag(&path, None)? {
        ConditionalGet::Ok(res) => {
            let payload: SyncPayload = serde_json::from_slice(&res.body).map_err(|e| {
                AccountError::InvalidResponse(format!("invalid history snapshot JSON: {e}"))
            })?;
            Ok(HistorySnapshot {
                kind,
                version_id: res.version_id.unwrap_or_else(|| version_id.to_owned()),
                etag: res.etag,
                payload,
            })
        }
        ConditionalGet::NotModified => Err(AccountError::InvalidResponse(
            "unexpected 304 for unconditional history snapshot".to_owned(),
        )),
    }
}

/// Resets remote sync state via `POST /v1/sync/reset` (never touches Cloud styles).
pub fn reset_sync(
    client: &AccountClient,
    kinds: Option<&[SyncKindId]>,
) -> Result<ResetSyncResponse, AccountError> {
    let req = ResetSyncRequest {
        kinds: kinds.map(|list| list.iter().map(|k| k.api_name()).collect()),
    };
    client.post_json_authed("/v1/sync/reset", &req)
}

fn is_safe_version_id(version_id: &str) -> bool {
    !version_id.is_empty()
        && version_id.len() <= 128
        && version_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}
