/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Pushes `golf live` progress events and content-addressed transfer blobs to the project's
//! private ChatGPT Site Worker (`/api/events` and `/api/blobs/<sha256>`).
//!
//! Secrets reach curl on stdin. Hosted Codex projects retain their write key locally;
//! Site access tokens stay in process memory.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::io::Read;
use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use base64::Engine;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use sha2::Digest;
use sha2::Sha256;

use super::Live;
use super::calls;
use super::http;
use super::invalid;
use crate::project::now;
use crate::site::site_origin;

/// Maximum bytes per event accepted by the Site Worker (leaves headroom below its 64 KiB cap).
const MAX_EVENT_JSON_BYTES: usize = 60 * 1024;
/// Maximum response to a GET from the Site (selection or presence), including the JSON envelope
/// and curl's status footer.
const MAX_SELECTION_RESPONSE_BYTES: usize = 1_048_576 + 4096;
/// How long `golf live selection` waits for the Site.
const SELECTION_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a command's begin waits for the Site to say whether a page is open.
const PRESENCE_TIMEOUT: Duration = Duration::from_secs(1);
/// A Site page polls every 2 s; one seen within this time counts as open, as a local page does.
const SITE_PAGE_OPEN: Duration = Duration::from_secs(5);
/// Maximum bytes per single blob PUT (4 MiB). Larger transfers are uploaded in verified chunks.
const MAX_BLOB_CHUNK_BYTES: usize = 4 * 1024 * 1024;
pub(crate) const MAX_FILE_BYTES: u64 = (256 * MAX_BLOB_CHUNK_BYTES) as u64;
const PUSH_WAIT: Duration = Duration::from_millis(500);
/// Allows a loopback HTTP origin for local Worker development.
const ALLOW_INSECURE_ENV: &str = "GOLF_LIVE_ALLOW_INSECURE_SITE_PUSH";

/// Input accepted by `golf live site-connect` on stdin.
#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConnectInput {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rotate_write_key: bool,
    pub url: Option<String>,
    pub bearer_token: Option<String>,
    pub write_key: Option<String>,
}

/// Public status reported in `golf live status` (never contains secret credentials).
#[derive(Clone, Debug, Default)]
struct PushStatus {
    url: Option<String>,
    write_key_sha256: Option<String>,
    pushed_progress_id: u64,
    pushed_events: u64,
    blobs_uploaded: u64,
    last_ok_at: Option<u64>,
    last_error_kind: Option<String>,
    last_error: Option<String>,
}

/// The active connection, including the in-memory Site access token.
#[derive(Clone)]
struct Credentials {
    project_id: Option<String>,
    url: Option<String>,
    bearer_token: Option<String>,
    write_key: String,
    write_key_sha256: String,
    session_id: String,
    retained: bool,
}

#[derive(Default)]
pub(crate) struct SitePush {
    creds: Mutex<Option<Arc<Credentials>>>,
    status: Mutex<PushStatus>,
    started: Mutex<bool>,
    /// Until when the Site's last answer counts a page as open: [`SITE_PAGE_OPEN`] after the
    /// page poll it reported. The Site is not asked again before then.
    page_open_until: Mutex<Option<Instant>>,
    /// Whether a failure to ask the Site for its pages was logged since the Site was connected.
    presence_failure_logged: AtomicBool,
}

#[derive(Debug)]
struct PushError {
    kind: &'static str,
    message: String,
    retryable: bool,
}

impl PushError {
    fn local(error: impl std::fmt::Display) -> Self {
        Self::new("local", error.to_string(), true)
    }

    fn new(kind: &'static str, message: impl Into<String>, retryable: bool) -> Self {
        Self {
            kind,
            message: message.into(),
            retryable,
        }
    }
}

fn generate_write_key() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|_| io::Error::other("could not generate a Site write key"))?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn validate_header_value(name: &str, value: &str) -> io::Result<String> {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed
            .bytes()
            .any(|b| !b.is_ascii_graphic() || matches!(b, b'"' | b'\\'))
    {
        return Err(invalid(format!(
            "{name} must be non-empty without quotes or newlines"
        )));
    }
    Ok(trimmed.to_owned())
}

mod retained_key;
pub(crate) use retained_key::VERIFIER;

impl Credentials {
    fn updated(
        previous: Option<&Self>,
        input: ConnectInput,
        recorded: Option<&crate::project::ChatgptSite>,
    ) -> io::Result<Self> {
        let project_id = recorded.map(|site| site.project_id.clone());
        let previous = previous
            .filter(|c| c.project_id == project_id || (c.project_id.is_none() && c.url.is_none()));
        let url = input
            .url
            .or_else(|| previous.and_then(|c| c.url.clone()))
            .or_else(|| recorded.and_then(|site| site.url.clone()))
            .map(|url| {
                site_origin(
                    &url,
                    std::env::var(ALLOW_INSECURE_ENV).as_deref() == Ok("1"),
                )
            })
            .transpose()?;
        // An unbound key can be prepared before the first deployment.
        let same_site = previous.filter(|c| c.url == url || c.url.is_none());
        let bearer_token = input
            .bearer_token
            .map(|token| validate_header_value("bearer_token", &token))
            .transpose()?
            .or_else(|| same_site.and_then(|c| c.bearer_token.clone()));
        if bearer_token.is_some() && url.is_none() {
            return Err(invalid("A bearer token requires a Site URL"));
        }
        let write_key = input
            .write_key
            .map(|key| validate_header_value("write_key", &key))
            .transpose()?
            .or_else(|| same_site.map(|c| c.write_key.clone()))
            .map_or_else(generate_write_key, Ok)?;
        let session_id = same_site
            .filter(|c| c.write_key == write_key)
            .map_or_else(|| http::random_hex(16), |c| c.session_id.clone());
        Ok(Self {
            project_id,
            url,
            bearer_token,
            write_key_sha256: sha256_hex(write_key.as_bytes()),
            write_key,
            session_id,
            retained: false,
        })
    }
}

impl Live {
    pub(crate) fn connect_site(self: &Arc<Self>, mut input: ConnectInput) -> io::Result<Value> {
        let record = self.project.read()?;
        let mut guard = calls::lock(&self.site_push.creds);
        let hosted = record.chatgpt_site.is_some()
            && crate::setup::hosted_codex_setup(
                &self.project.root,
                &|k| std::env::var(k).ok(),
                &record,
            );
        let recorded = record.chatgpt_site;
        if input.rotate_write_key && (!hosted || input.write_key.is_some()) {
            return Err(invalid(
                "Rotation requires hosted Codex setup and no explicit write_key.",
            ));
        }
        let mut key_source = "process";
        if hosted
            && input.write_key.is_none()
            && let Some(site) = &recorded
        {
            if let Some(url) = &input.url
                && Some(site_origin(url, false)?).as_ref() != site.url.as_ref()
            {
                return Err(invalid(
                    "Site origin mismatch. Record the intended Site URL before reconnecting.",
                ));
            }
            if let Some(token) = &input.bearer_token {
                validate_header_value("bearer_token", token)?;
                if site.url.is_none() {
                    return Err(invalid(
                        "Record the Site origin before supplying its bearer token.",
                    ));
                }
            }
            let (key, source) = retained_key::resolve(&self.project, site, input.rotate_write_key)?;
            key_source = source;
            input.write_key = Some(key);
            input.url.clone_from(&site.url);
        } else if input.write_key.is_some() {
            key_source = "explicit";
        }
        let previous = guard.as_deref().filter(|c| {
            !hosted
                || c.url.is_none()
                || recorded.as_ref().and_then(|s| s.url.as_ref()) == c.url.as_ref()
        });
        let mut next = Credentials::updated(previous, input, recorded.as_ref())?;
        next.retained = hosted && key_source != "explicit";
        let effective_url = next.url.clone();
        let write_key_sha256 = next.write_key_sha256.clone();
        {
            let mut status = calls::lock(&self.site_push.status);
            if guard
                .as_ref()
                .is_none_or(|c| c.session_id != next.session_id)
            {
                *status = PushStatus::default();
            }
            status.url.clone_from(&effective_url);
            status.write_key_sha256 = Some(write_key_sha256.clone());
            status.last_error_kind = None;
            status.last_error = None;
        }
        *guard = Some(Arc::new(next));
        drop(guard);
        self.site_push.forget_presence();

        if effective_url.is_some() {
            let mut started = calls::lock(&self.site_push.started);
            if !*started {
                let live = self.clone();
                std::thread::Builder::new()
                    .name("golf-live-site-push".into())
                    .spawn(move || push_loop(&live))?;
                *started = true;
            }
        }
        self.changed.notify_all();

        Ok(json!({
            "write_key_source": key_source,
            "connected": effective_url.is_some(),
            "url": effective_url,
            "write_key_sha256": write_key_sha256,
            "site_push": self.site_push.snapshot(),
        }))
    }
}

impl SitePush {
    pub(crate) fn get_selection(&self) -> io::Result<Option<(Value, u64)>> {
        let Some(response) = self.get("api/selection", "selection", SELECTION_TIMEOUT)? else {
            return Ok(None);
        };
        let at = response["at"]
            .as_u64()
            .ok_or_else(|| invalid("Site selection has no at"))?;
        let value = response["golf_selection"].clone();
        super::validate_selection(&value)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        Ok(Some((value, at)))
    }

    pub(crate) fn get_runtime(&self) -> io::Result<Option<Value>> {
        Ok(self
            .get("api/runtime", "runtime", SELECTION_TIMEOUT)?
            .map(|value| value["renderer_stage"].clone()))
    }

    /// Whether someone has a page of the connected Site open: the Site's Worker saw a page poll
    /// `api/events` within [`SITE_PAGE_OPEN`]. A Site that does not answer within
    /// [`PRESENCE_TIMEOUT`] does not count, nor does a Site without a URL.
    /// A page the Site reported counts as open until [`SITE_PAGE_OPEN`] after it polled, without
    /// asking again.
    pub(crate) fn page_open(&self) -> bool {
        if calls::lock(&self.page_open_until).is_some_and(|until| Instant::now() < until) {
            return true;
        }
        match self.get("api/presence", "presence", PRESENCE_TIMEOUT) {
            Ok(Some(response)) => match page_open_for(&response, SITE_PAGE_OPEN) {
                Some(open) => {
                    *calls::lock(&self.page_open_until) = Some(Instant::now() + open);
                    true
                }
                None => false,
            },
            Ok(None) => false,
            Err(error) => {
                if !self.presence_failure_logged.swap(true, Ordering::SeqCst) {
                    eprintln!(
                        "golf live: cannot ask the Site whether a page is open, so builds send \
                         their parts only to local pages: {error}"
                    );
                }
                false
            }
        }
    }

    /// Forgets what the Site said about its pages, as another Site or key is connected.
    fn forget_presence(&self) {
        *calls::lock(&self.page_open_until) = None;
        self.presence_failure_logged.store(false, Ordering::SeqCst);
    }

    /// GETs `path` from the connected Site with its write key and access token. `None` when no
    /// Site with a URL is connected.
    fn get(&self, path: &str, what: &str, timeout: Duration) -> io::Result<Option<Value>> {
        let creds = calls::lock(&self.creds).clone();
        let Some(creds) = creds else {
            return Ok(None);
        };
        let Some(base_url) = creds.url.as_deref() else {
            return Ok(None);
        };
        let url = format!("{base_url}/{path}");
        let mut config = format!(
            "url = \"{url}\"\nheader = \"X-Golf-Write-Key: {}\"\n",
            creds.write_key
        );
        if let Some(token) = &creds.bearer_token {
            config.push_str(&format!(
                "header = \"OAI-Sites-Authorization: Bearer {token}\"\n"
            ));
        }
        let seconds = format!("{:.3}", timeout.as_secs_f64());
        let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
        let mut child = Command::new(curl)
            .args([
                "--disable",
                "--globoff",
                "--config",
                "-",
                "--silent",
                "--show-error",
                "--max-filesize",
                &MAX_SELECTION_RESPONSE_BYTES.to_string(),
                "--max-redirs",
                "0",
                "--connect-timeout",
                &seconds,
                "--max-time",
                &seconds,
                "--write-out",
                "\n%{http_code}\n%{content_type}",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let sent = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("curl stdin unavailable"))?
            .write_all(config.as_bytes());
        let mut bytes = Vec::new();
        let read = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("curl stdout unavailable"))?
            .take((MAX_SELECTION_RESPONSE_BYTES + 1) as u64)
            .read_to_end(&mut bytes);
        if bytes.len() > MAX_SELECTION_RESPONSE_BYTES {
            let _ = child.kill();
        }
        let status = child.wait()?;
        sent?;
        read?;
        if bytes.len() > MAX_SELECTION_RESPONSE_BYTES {
            return Err(invalid(format!(
                "Site {what} response exceeds 1 MiB + 4 KiB"
            )));
        }
        if !status.success() {
            return Err(io::Error::other(format!(
                "Site {what} curl exited with {status}"
            )));
        }
        let text = String::from_utf8(bytes).map_err(|e| invalid(e.to_string()))?;
        let mut lines = text.rsplitn(3, '\n');
        let content_type = lines.next().unwrap_or_default().trim();
        let code = lines
            .next()
            .unwrap_or_default()
            .trim()
            .parse::<u16>()
            .map_err(|_| invalid(format!("Site {what} response has no HTTP status")))?;
        let body = lines.next().unwrap_or_default();
        if code == 409 {
            let error = if serde_json::from_str::<Value>(body)
                .is_ok_and(|value| value["error"] == super::SelectionError::Invalid.to_string())
            {
                super::SelectionError::Invalid
            } else {
                super::SelectionError::Format
            };
            return Err(io::Error::new(io::ErrorKind::InvalidData, error));
        }
        if code != 200 || !content_type.contains("json") {
            return Err(io::Error::other(format!(
                "Site {what} returned HTTP {code}"
            )));
        }
        Ok(Some(serde_json::from_str(body)?))
    }

    /// Connects a Site at `url`, which may be a loopback HTTP address, with write key `test-key`
    /// and no access token, without starting the push.
    #[cfg(test)]
    pub(crate) fn connect_for_test(&self, url: String) {
        let mut creds = Credentials::updated(
            None,
            ConnectInput {
                url: Some("https://site.example".into()),
                write_key: Some("test-key".into()),
                ..Default::default()
            },
            None,
        )
        .expect("test credentials");
        creds.url = Some(url);
        *calls::lock(&self.creds) = Some(Arc::new(creds));
        self.forget_presence();
    }

    pub(crate) fn snapshot(&self) -> Option<Value> {
        let status = calls::lock(&self.status);
        status.write_key_sha256.as_ref()?;
        Some(json!({
            "url": status.url,
            "write_key_sha256": status.write_key_sha256,
            "pushed_progress_id": status.pushed_progress_id,
            "pushed_events": status.pushed_events,
            "blobs_uploaded": status.blobs_uploaded,
            "last_ok_at": status.last_ok_at,
            "last_error_kind": status.last_error_kind,
            "last_error": status.last_error,
        }))
    }
}

/// How much longer a page counts as open, where the Worker's `api/presence` reply says one polled
/// within `window`. Its two times are both from the Worker's clock.
fn page_open_for(response: &Value, window: Duration) -> Option<Duration> {
    let seen = response["page_seen_at"].as_u64()?;
    let at = response["at"].as_u64()?;
    window
        .checked_sub(Duration::from_millis(at.saturating_sub(seen)))
        .filter(|left| !left.is_zero())
}

/// Runs a single curl request with URL and secret headers supplied only on stdin via `--config -`.
fn curl_send(
    method: &str,
    url: &str,
    creds: &Credentials,
    content_type: &str,
    body_path: &Path,
) -> Result<(u16, String, String), PushError> {
    let mut config = format!(
        "request = \"{method}\"\nurl = \"{url}\"\nheader = \"Content-Type: {content_type}\"\n\
         header = \"X-Golf-Write-Key: {}\"\n",
        creds.write_key
    );
    if let Some(token) = &creds.bearer_token {
        config.push_str(&format!(
            "header = \"OAI-Sites-Authorization: Bearer {token}\"\n"
        ));
    }

    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    let mut child = Command::new(curl)
        .args([
            "--disable",
            "--globoff",
            "--config",
            "-",
            "--silent",
            "--show-error",
            "--max-filesize",
            "65536",
            "--max-redirs",
            "0",
            "--connect-timeout",
            "10",
            "--max-time",
            "30",
            "--data-binary",
        ])
        .arg(format!("@{}", body_path.display()))
        .args(["--write-out", "\n%{http_code}\n%{content_type}"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| PushError::new("network", format!("failed to launch curl: {e}"), true))?;

    let sent = child
        .stdin
        .take()
        .map(|mut stdin| stdin.write_all(config.as_bytes()))
        .transpose();
    let output = child
        .wait_with_output()
        .map_err(|e| PushError::new("network", format!("waiting for curl: {e}"), true))?;
    sent.map_err(|e| PushError::new("network", format!("writing curl config: {e}"), true))?;
    if !output.status.success() {
        return Err(PushError::new(
            "network",
            format!("curl exited with {}", output.status),
            true,
        ));
    }

    let text = String::from_utf8_lossy(&output.stdout);
    let mut lines = text.rsplitn(3, '\n');
    let resp_ct = lines.next().unwrap_or("").trim().to_owned();
    let code_str = lines.next().unwrap_or("").trim();
    let body = lines.next().unwrap_or("").trim().to_owned();
    let code: u16 = code_str
        .parse()
        .map_err(|_| PushError::new("worker_error", "unexpected HTTP status from curl", true))?;
    Ok((code, resp_ct, body))
}

fn classify_http(code: u16, content_type: &str, body: &str) -> Result<(), PushError> {
    if (200..300).contains(&code) {
        if !content_type.is_empty() && !content_type.contains("json") {
            return Err(PushError::new(
                "redirect_signin",
                format!("expected JSON from Site Worker (HTTP {code})"),
                false,
            ));
        }
        return Ok(());
    }
    match code {
        301 | 302 | 303 | 307 | 308 => Err(PushError::new(
            "redirect_signin",
            format!(
                "Site redirected (HTTP {code}); sign-in bypass token may be missing or rejected"
            ),
            false,
        )),
        403 if body.contains("invalid write key") => Err(PushError::new(
            "write_key_rejected",
            "The Site rejected the write key. Check the recorded Site and its deployed verifier. Restore the matching key or explicitly rotate it.",
            false,
        )),
        401 | 403 => Err(PushError::new(
            "auth",
            format!("Site rejected the credentials (HTTP {code})"),
            false,
        )),
        400 | 409 | 413 => Err(PushError::new(
            if code == 413 {
                "payload_too_large"
            } else {
                "rejected_record"
            },
            format!("Site rejected the upload (HTTP {code})"),
            false,
        )),
        503 if body.contains("GOLF_WRITE_KEY_SHA256") => Err(PushError::new(
            "not_configured",
            "The serving deployment has no GOLF_WRITE_KEY_SHA256 verifier. If a new version is publishing, wait for it to become active. Otherwise check the secret on this Site.".to_owned(),
            true,
        )),
        _ => Err(PushError::new(
            "worker_error",
            format!("Site returned HTTP {code}"),
            code >= 500 || code == 429,
        )),
    }
}

fn json_file(value: &Value) -> Result<tempfile::NamedTempFile, PushError> {
    let mut file = tempfile::NamedTempFile::new().map_err(PushError::local)?;
    {
        let mut writer = io::BufWriter::new(file.as_file_mut());
        serde_json::to_writer(&mut writer, value).map_err(PushError::local)?;
        writer.flush().map_err(PushError::local)?;
    }
    Ok(file)
}

fn post_event(base_url: &str, creds: &Credentials, mut payload: Value) -> Result<(), PushError> {
    let mut temp = json_file(&payload)?;
    if temp.as_file().metadata().map_err(PushError::local)?.len() > MAX_EVENT_JSON_BYTES as u64 {
        let data = json_file(&payload["data"])?;
        let digest = upload_blob(base_url, creds, data.path())?;
        payload["data"] = json!({"event_data_sha256": digest});
        temp = json_file(&payload)?;
    }
    let (code, ct, body) = curl_send(
        "POST",
        &format!("{base_url}/api/events"),
        creds,
        "application/json",
        temp.path(),
    )?;
    classify_http(code, &ct, &body)
}

fn upload_blob(base_url: &str, creds: &Credentials, path: &Path) -> Result<String, PushError> {
    upload_open_blob(
        base_url,
        creds,
        fs::File::open(path).map_err(PushError::local)?,
    )
}

const MAX_OPEN_SITE_BLOBS: usize = 32;

fn open_site_page_blob(
    path: &Path,
    catalog_root: Option<&Path>,
    model_name: Option<&str>,
) -> Result<fs::File, PushError> {
    match fs::File::open(path) {
        Ok(file) => Ok(file),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if let (Some(root), Some(name)) = (catalog_root, model_name) {
                // Make the model's page files again (a prune may have removed this one); report
                // that failure rather than the second `NotFound`.
                crate::model_artifacts::page_files(root, Some(Path::new(name)))
                    .map_err(PushError::local)?;
            }
            fs::File::open(path).map_err(PushError::local)
        }
        Err(error) => Err(PushError::local(error)),
    }
}

fn upload_open_blob(
    base_url: &str,
    creds: &Credentials,
    mut source: fs::File,
) -> Result<String, PushError> {
    let mut whole = Sha256::new();
    let mut size = 0;
    let mut digests = Vec::new();
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        (&mut source)
            .take(MAX_BLOB_CHUNK_BYTES as u64)
            .read_to_end(&mut bytes)
            .map_err(PushError::local)?;
        if bytes.is_empty() && !digests.is_empty() {
            break;
        }
        size += bytes.len();
        whole.update(&bytes);
        let digest = sha256_hex(&bytes);
        let mut temp = tempfile::NamedTempFile::new().map_err(PushError::local)?;
        temp.write_all(&bytes).map_err(PushError::local)?;
        let (code, ct, body) = curl_send(
            "PUT",
            &format!("{base_url}/api/blobs/{digest}"),
            creds,
            "application/octet-stream",
            temp.path(),
        )?;
        classify_http(code, &ct, &body)?;
        digests.push(digest);
        if bytes.len() < MAX_BLOB_CHUNK_BYTES {
            break;
        }
    }
    let digest = format!("{:x}", whole.finalize());
    if digests.len() > 1 {
        let manifest = json_file(&json!({"chunks":digests,"total_size":size}))?;
        let (code, ct, body) = curl_send(
            "PUT",
            &format!("{base_url}/api/blobs/{digest}?manifest=1"),
            creds,
            "application/json",
            manifest.path(),
        )?;
        classify_http(code, &ct, &body)?;
    }
    Ok(digest)
}
pub(crate) fn post_file(post: &Value) -> io::Result<Option<(String, u64)>> {
    let Some(file) = post["value"].get("file") else {
        return Ok(None);
    };
    let digest = file["sha256"]
        .as_str()
        .filter(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        .ok_or_else(|| invalid("post file needs a lowercase SHA-256 digest"))?;
    let bytes = file["bytes"]
        .as_u64()
        .ok_or_else(|| invalid("post file needs a byte count"))?;
    Ok(Some((digest.to_owned(), bytes)))
}

#[derive(Default)]
struct Assets {
    files: BTreeMap<String, u64>,
}

impl Assets {
    fn post(&mut self, post: &Value) -> io::Result<()> {
        if let Some((digest, bytes)) = post_file(post)?
            && self
                .files
                .insert(digest, bytes)
                .is_some_and(|old| old != bytes)
        {
            return Err(invalid(
                "post files with the same digest have different sizes",
            ));
        }
        Ok(())
    }

    /// Adds the transfer of a `part_shown` record, where it has one.
    fn part(&mut self, data: &Value) -> io::Result<()> {
        let Some(blob) = data.get("blob") else {
            return Ok(());
        };
        self.post(&json!({"value": {"file": {"sha256": blob, "bytes": data["bytes"]}}}))
    }

    /// Adds every file named by a `part_diff` record (`files`: `[[sha, bytes], ...]`).
    fn part_diff(&mut self, data: &Value) -> io::Result<()> {
        let Some(files) = data.get("files").and_then(Value::as_array) else {
            return Ok(());
        };
        for item in files {
            let Some(pair) = item.as_array().filter(|pair| pair.len() == 2) else {
                return Err(invalid("part diff file entry must be [sha256, bytes]"));
            };
            let digest = pair[0]
                .as_str()
                .filter(|s| crate::page::valid_sha(s))
                .ok_or_else(|| invalid("part diff file needs a lowercase SHA-256 digest"))?;
            let bytes = pair[1]
                .as_u64()
                .ok_or_else(|| invalid("part diff file needs a byte count"))?;
            if self
                .files
                .insert(digest.to_owned(), bytes)
                .is_some_and(|old| old != bytes)
            {
                return Err(invalid(
                    "part diff files with the same digest have different sizes",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Deserialize)]
pub(super) struct ProgressEvent {
    pub id: u64,
    pub at: u64,
    #[serde(rename = "type")]
    pub kind: String,
    pub data: Value,
}

pub(super) fn site_record(event: &ProgressEvent) -> Option<Value> {
    if matches!(event.kind.as_str(), "viewer_status" | "part_change") {
        return None;
    }
    let mut data = event.data.clone();
    data["progress_id"] = json!(event.id);
    Some(
        json!({"schema":super::progress::PAGE_FORMAT,"type":event.kind,"at":event.at/1000,"data":data}),
    )
}

#[cfg(test)]
mod record_tests {
    use super::*;

    #[test]
    fn site_record_matches_push_step() {
        for kind in [
            "activity_started",
            "activity_finished",
            "activity_updated",
            "activity_phase",
            "activity_targets",
            "content_posted",
            "part_diff",
            "part_diff_done",
            "validation_result",
            "warning",
            "failure",
        ] {
            let record = site_record(&ProgressEvent {
                id: 7,
                at: 42000,
                kind: kind.into(),
                data: json!({"activity":0}),
            })
            .expect("sent kind");
            assert_eq!(record["type"], kind);
            assert_eq!(record["at"], 42);
            assert_eq!(record["data"], json!({"activity":0,"progress_id":7}));
        }
        for skipped in ["viewer_status", "part_change"] {
            assert_eq!(
                site_record(&ProgressEvent {
                    id: 8,
                    at: 42000,
                    kind: skipped.into(),
                    data: json!({})
                }),
                None
            );
        }
    }
}

#[derive(Default)]
struct WorkerState {
    pose_sequence: u64,
    last_pose: Option<Instant>,
    session_id: String,
    seeded: bool,
    pushed_progress_id: u64,
    project_files: BTreeMap<String, String>,
    catalog_id: Option<String>,
    checkpoint_number: u64,
    uploaded_files: BTreeSet<String>,
    pushed_events: u64,
    blobs_uploaded: u64,
    last_ok_at: Option<u64>,
}

impl WorkerState {
    fn posted(&mut self) {
        self.pushed_events += 1;
        self.last_ok_at = Some(now());
    }

    fn upload_assets(
        &mut self,
        live: &Live,
        creds: &Credentials,
        base_url: &str,
        assets: Assets,
    ) -> Result<(), PushError> {
        for (expected, bytes) in assets.files {
            if self.uploaded_files.contains(&expected) {
                continue;
            }
            if bytes > MAX_FILE_BYTES {
                eprintln!("Golf live Site: file {expected} exceeds the Site's 1 GiB limit");
                continue;
            }
            let path = match http::stored_file(&live.project, &expected) {
                Ok(path) => path,
                Err(error) => {
                    eprintln!("Golf live Site: file {expected} unavailable: {error}");
                    continue;
                }
            };
            let mut source = fs::File::open(&path).map_err(PushError::local)?;
            if source.metadata().map_err(PushError::local)?.len() != bytes {
                eprintln!("Golf live Site: file {expected} size mismatch");
                continue;
            }
            let mut hash = Sha256::new();
            let actual_bytes = io::copy(&mut source, &mut hash).map_err(PushError::local)?;
            if actual_bytes != bytes || format!("{:x}", hash.finalize()) != expected {
                eprintln!("Golf live Site: file {expected} does not match its reference");
                continue;
            }
            let actual = upload_blob(base_url, creds, &path)?;
            if actual != expected {
                eprintln!("Golf live Site: file {expected} changed during upload");
                continue;
            }
            self.uploaded_files.insert(expected);
            self.blobs_uploaded += 1;
        }
        Ok(())
    }

    fn push_step(
        &mut self,
        live: &Live,
        creds: &Credentials,
        base_url: &str,
    ) -> Result<bool, PushError> {
        if self.session_id != creds.session_id {
            *self = Self {
                session_id: creds.session_id.clone(),
                ..Default::default()
            };
        }
        let catalog =
            crate::model_artifacts::Catalog::read(&live.project.root).map_err(PushError::local)?;
        let catalog_id = catalog
            .as_ref()
            .map(crate::model_artifacts::Catalog::digest)
            .transpose()
            .map_err(PushError::local)?;
        let changed_catalog = self.catalog_id != catalog_id;
        let mut assets = Assets::default();
        let (current_id, snapshot, records, posts) = {
            // Freeze the connection, project version and progress boundary together. All locks
            // are released before the first upload.
            let state = live.state();
            let connection = calls::lock(&live.site_push.creds);
            if !connection
                .as_deref()
                .is_some_and(|active| std::ptr::eq(active, creds))
            {
                return Ok(false);
            }
            let log = calls::lock(&live.log);
            let current_id = log.id();
            if self.seeded && self.pushed_progress_id == current_id && !changed_catalog {
                if state.pose_sequence > self.pose_sequence
                    && let Some(pose) = state.pose.clone()
                    && self
                        .last_pose
                        .is_none_or(|last| last.elapsed() >= Duration::from_millis(250))
                {
                    let sequence = state.pose_sequence;
                    drop(log);
                    drop(connection);
                    drop(state);
                    post_event(
                        base_url,
                        creds,
                        json!({"id":creds.session_id,"type":"exploration_pose","data":pose}),
                    )?;
                    self.pose_sequence = sequence;
                    self.last_pose = Some(Instant::now());
                    return Ok(true);
                }
                return Ok(false);
            }
            let project = live.project.read().map_err(PushError::local)?;
            if project
                .chatgpt_site
                .as_ref()
                .map(|site| site.project_id.as_str())
                != creds.project_id.as_deref()
                || (creds.retained
                    && project.chatgpt_site.as_ref().and_then(|s| s.url.as_ref())
                        != creds.url.as_ref())
            {
                return Err(PushError::new(
                    "site_changed",
                    "The recorded Site changed. Run golf live site-connect to configure the new destination before publishing.",
                    false,
                ));
            }
            let mut records = Vec::new();
            let mut checkpoint = true;
            if self.seeded
                && !changed_catalog
                && let Some(lines) = log.later(self.pushed_progress_id)
            {
                checkpoint = false;
                // Parts and queries of a build that has finished are for pages that watched it
                // run: the saved model shows the result. A small record keeps each one's progress
                // id, so the Site's pages see no gap.
                let finished = state
                    .activities
                    .iter()
                    .filter(|item| item.finished.is_some())
                    .map(|item| item.id as u64)
                    .collect();
                for (_, line) in lines {
                    let mut event: ProgressEvent =
                        serde_json::from_str(&line).map_err(PushError::local)?;
                    if super::streamed_by(&event.kind, &event.data, &finished) {
                        event.data = super::left_out(&event.data);
                        event.kind = super::LEFT_OUT.to_owned();
                    }
                    match event.kind.as_str() {
                        "state_changed" => {
                            checkpoint = true;
                            break;
                        }
                        "content_posted" => {
                            if let Err(error) = assets.post(&event.data) {
                                eprintln!("Golf live Site: post file unavailable: {error}");
                            }
                        }
                        "part_shown" => {
                            if let Err(error) = assets.part(&event.data) {
                                eprintln!("Golf live Site: shown part unavailable: {error}");
                            }
                        }
                        "part_diff" => {
                            if let Err(error) = assets.part_diff(&event.data) {
                                eprintln!("Golf live Site: part diff file unavailable: {error}");
                            }
                        }
                        _ => {}
                    }
                    records.push(event);
                }
            }
            // A page opened during a build shows the parts it made so far, as a local page does,
            // and the changes of each target's latest run.
            let snapshot = checkpoint.then(|| {
                json!({"activities":state.activities,"exploration":state.exploration,"progress_id":current_id,
                    "parts_shown":state.parts_shown(),
                    "model_states":state.model_states.values().collect::<Vec<_>>(),
                    "part_diffs":*calls::lock(&live.part_diffs),
                    "part_diffs_done":*calls::lock(&live.part_diffs_done)})
            });
            (current_id, snapshot, records, state.posts.clone())
        };
        if let Some(snapshot) = &snapshot {
            for post in &posts {
                if let Err(error) = assets.post(post) {
                    eprintln!("Golf live Site: post file unavailable: {error}");
                }
            }
            for part in snapshot["parts_shown"].as_array().into_iter().flatten() {
                if let Err(error) = assets.part(part) {
                    eprintln!("Golf live Site: shown part unavailable: {error}");
                }
            }
            for diff in snapshot["part_diffs"].as_array().into_iter().flatten() {
                if let Err(error) = assets.part_diff(diff) {
                    eprintln!("Golf live Site: part diff file unavailable: {error}");
                }
            }
        }
        let mut pending_blobs: BTreeMap<String, (std::path::PathBuf, Option<String>)> =
            BTreeMap::new();
        let mut pending_urls = BTreeMap::new();
        let mut model_urls = Vec::new();
        let mut files = BTreeMap::new();
        let mut catalog_root = None;
        let catalog = if let Some(catalog) = catalog.filter(|_| snapshot.is_some()) {
            catalog_root = Some(catalog.root().to_path_buf());
            for (url, asset) in catalog.assets() {
                if let Some(digest) = self.project_files.get(url) {
                    files.insert(url.to_owned(), digest.clone());
                    continue;
                }
                let map_open_error = |error: io::Error| {
                    if error.kind() == io::ErrorKind::FileTooLarge {
                        PushError::new(
                            "payload_too_large",
                            format!("Project geometry exceeds the Site blob limit: {url}"),
                            false,
                        )
                    } else {
                        PushError::local(error)
                    }
                };
                if let Some(page_files) = asset.page_files(MAX_FILE_BYTES) {
                    let page_files = page_files.map_err(map_open_error)?;
                    let model_name = asset.model_name().map(str::to_owned);
                    for blob in page_files
                        .parts
                        .iter()
                        .chain(std::iter::once(&page_files.index))
                    {
                        if !self.uploaded_files.contains(&blob.sha256)
                            && !pending_blobs.contains_key(&blob.sha256)
                        {
                            let path = crate::model_artifacts::page_file_path(
                                catalog.root(),
                                &blob.sha256,
                            );
                            pending_blobs.insert(blob.sha256.clone(), (path, model_name.clone()));
                        }
                    }
                    model_urls.push((url.to_owned(), page_files.index.sha256));
                    continue;
                }
                if pending_urls.contains_key(url) {
                    continue;
                }
                let asset = asset.open(MAX_FILE_BYTES).map_err(map_open_error)?;
                pending_urls.insert(url.to_owned(), asset);
            }
            Some(json!(catalog))
        } else {
            None
        };
        // All report and model locks have been released before any network request.
        self.upload_assets(live, creds, base_url, assets)?;
        if let Some(mut data) = snapshot {
            if let Some(catalog) = catalog {
                let pending_blobs: Vec<_> = pending_blobs
                    .into_iter()
                    .filter(|(sha, _)| !self.uploaded_files.contains(sha))
                    .collect();
                for batch in pending_blobs.chunks(MAX_OPEN_SITE_BLOBS) {
                    let mut opened = Vec::with_capacity(batch.len());
                    for (expected, (path, model_name)) in batch {
                        let file = open_site_page_blob(
                            path,
                            catalog_root.as_deref(),
                            model_name.as_deref(),
                        )?;
                        opened.push((expected.as_str(), file));
                    }
                    for (expected, file) in opened {
                        let digest = upload_open_blob(base_url, creds, file)?;
                        crate::model_artifacts::check_public_digest(Some(expected), &digest)
                            .map_err(PushError::local)?;
                        self.uploaded_files.insert(expected.to_owned());
                        self.blobs_uploaded += 1;
                    }
                }
                for (url, digest) in model_urls {
                    self.project_files.insert(url.clone(), digest.clone());
                    files.insert(url, digest);
                }
                for (url, asset) in pending_urls {
                    let digest = upload_open_blob(base_url, creds, asset.file)?;
                    crate::model_artifacts::check_public_digest(asset.sha256.as_deref(), &digest)
                        .map_err(PushError::local)?;
                    self.project_files.insert(url.clone(), digest.clone());
                    self.blobs_uploaded += 1;
                    files.insert(url, digest);
                }
                data["project_files"] = json!(files);
                data["catalog"] = catalog;
                data["catalog_id"] = json!(catalog_id);
            }
            post_event(
                base_url,
                creds,
                json!({"id":format!("{}:seed:{current_id}:{}",creds.session_id,self.checkpoint_number),
                "schema":super::progress::PAGE_FORMAT,"type":"state_changed","at":now(),"data":data}),
            )?;
            self.posted();
            for (index, post) in posts.iter().enumerate() {
                post_event(
                    base_url,
                    creds,
                    json!({"id":format!("{}:seed-post:{current_id}:{}:{index}",creds.session_id,self.checkpoint_number),
                    "schema":super::progress::PAGE_FORMAT,"type":"content_posted","at":now(),"data":post}),
                )?;
                self.posted();
            }
            self.checkpoint_number += 1;
            self.catalog_id = catalog_id;
            self.seeded = true;
            self.pushed_progress_id = current_id;
        } else {
            for record in records {
                if let Some(mut event) = site_record(&record) {
                    event["id"] = json!(format!("{}:p:{}", creds.session_id, record.id));
                    if let Err(error) = post_event(base_url, creds, event) {
                        if matches!(error.kind, "payload_too_large" | "rejected_record") {
                            // Restore the complete latest state on the next attempt.
                            self.seeded = false;
                            return Ok(true);
                        }
                        return Err(error);
                    }
                    self.posted();
                }
                self.pushed_progress_id = record.id;
            }
        }
        Ok(true)
    }
}

const INITIAL_RETRY: Duration = Duration::from_secs(2);
const MAX_RETRY: Duration = Duration::from_secs(15);

fn push_loop(live: &Arc<Live>) {
    let mut worker = WorkerState::default();
    let mut backoff = INITIAL_RETRY;
    while !live.stopped.load(Ordering::SeqCst) {
        let creds = calls::lock(&live.site_push.creds).clone();

        if let Some(creds) = creds
            && let Some(url) = creds.url.as_deref()
        {
            let result = worker.push_step(live, &creds, url);
            let active = calls::lock(&live.site_push.creds);
            if !active.as_ref().is_some_and(|c| Arc::ptr_eq(c, &creds)) {
                continue;
            }
            let mut status = calls::lock(&live.site_push.status);
            status.pushed_progress_id = worker.pushed_progress_id;
            status.pushed_events = worker.pushed_events;
            status.blobs_uploaded = worker.blobs_uploaded;
            status.last_ok_at = worker.last_ok_at;
            match result {
                Ok(worked) => {
                    status.last_error_kind = None;
                    status.last_error = None;
                    backoff = INITIAL_RETRY;
                    if worked {
                        continue;
                    }
                }
                Err(error) => {
                    status.last_error_kind = Some(error.kind.to_owned());
                    status.last_error = Some(error.message);
                    let wait = if error.retryable { backoff } else { MAX_RETRY };
                    backoff = (backoff * 2).min(MAX_RETRY);
                    drop(status);
                    drop(active);
                    let progress = calls::lock(&live.log).id();
                    let state = live.state();
                    // Unrelated notifications must not defeat backoff. A replacement token can
                    // retry immediately, as can a new record after a permanent rejection.
                    let _ = live.changed.wait_timeout_while(state, wait, |_| {
                        !live.stopped.load(Ordering::SeqCst)
                            && calls::lock(&live.site_push.creds)
                                .as_ref()
                                .is_some_and(|c| Arc::ptr_eq(c, &creds))
                            && (error.retryable || calls::lock(&live.log).id() == progress)
                    });
                    continue;
                }
            }
        }
        let state = live.state();
        let _ = live.changed.wait_timeout(state, PUSH_WAIT);
    }
}

#[cfg(test)]
mod tests {
    use std::io::BufRead;
    use std::io::BufReader;
    use std::net::TcpListener;

    use super::*;

    #[test]
    fn site_selection_get_uses_both_credentials_and_reads_the_value() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind Site");
        let address = listener.local_addr().expect("Site address");
        let worker = std::thread::spawn(move || {
            for (code, body) in [
                (
                    200,
                    r#"{"golf_selection":{"format":6,"generation":"current","version":null,"at":123,"groups":[],"tree":{"selected":null,"hidden":[]},"revisions":null,"sections":[{"name":"user","plane":[0,0,1,2],"by":"user","on":false}],"omitted":0,"unsupported":0},"at":123}"#,
                ),
                (200, r#"{"golf_selection":{"format":4},"at":124}"#),
                (
                    200,
                    r#"{"golf_selection":{"format":6,"generation":"current","version":null,"at":123,"groups":[],"tree":{"selected":null,"hidden":[]},"revisions":null,"sections":[{"name":"user","plane":[0,0,2,2],"by":"user","on":false}],"omitted":0,"unsupported":0},"at":125}"#,
                ),
                (
                    409,
                    r#"{"error":"golf selection requires format 6; reload the page to replace an older selection"}"#,
                ),
                (
                    409,
                    r#"{"error":"selection requires a valid format 6 record or null"}"#,
                ),
            ] {
                let (mut stream, _) = listener.accept().expect("accept Site read");
                let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
                let mut request = String::new();
                reader.read_line(&mut request).expect("request line");
                assert_eq!(request.trim(), "GET /api/selection HTTP/1.1");
                let mut headers = BTreeMap::new();
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).expect("header line");
                    if line == "\r\n" {
                        break;
                    }
                    let (key, value) = line.trim().split_once(':').expect("header");
                    headers.insert(key.to_ascii_lowercase(), value.trim().to_owned());
                }
                assert_eq!(headers["x-golf-write-key"], "test-key");
                assert_eq!(headers["oai-sites-authorization"], "Bearer test-token");
                write!(stream, "HTTP/1.1 {code} response\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).expect("reply");
            }
        });
        let site = SitePush::default();
        let mut creds = Credentials::updated(
            None,
            ConnectInput {
                url: Some("https://site.example".into()),
                bearer_token: Some("test-token".into()),
                write_key: Some("test-key".into()),
                ..Default::default()
            },
            None,
        )
        .expect("test credentials");
        creds.url = Some(format!("http://{address}"));
        creds.bearer_token = Some("test-token".into());
        *calls::lock(&site.creds) = Some(Arc::new(creds));
        assert_eq!(
            site.get_selection().expect("read Site selection"),
            Some((
                json!({"format":6,"generation":"current","version":null,"at":123,"groups":[],"tree":{"selected":null,"hidden":[]},"revisions":null,"sections":[{"name":"user","plane":[0,0,1,2],"by":"user","on":false}],"omitted":0,"unsupported":0}),
                123
            ))
        );
        assert_eq!(
            site.get_selection()
                .expect_err("old Site format refused")
                .to_string(),
            "golf selection requires format 6; reload the page to replace an older selection"
        );
        assert_eq!(
            site.get_selection()
                .expect_err("invalid Site section refused")
                .to_string(),
            "selection requires a valid format 6 record or null"
        );
        assert_eq!(
            site.get_selection()
                .expect_err("old stored Site format refused")
                .to_string(),
            "golf selection requires format 6; reload the page to replace an older selection"
        );
        assert_eq!(
            site.get_selection()
                .expect_err("invalid stored Site section refused")
                .to_string(),
            "selection requires a valid format 6 record or null"
        );
        worker.join().expect("Site reply");
    }

    #[test]
    fn sha256_and_key_generation_produce_expected_formats() {
        let key = generate_write_key().expect("OS random bytes");
        assert_eq!(key.len(), 43);
        let digest = sha256_hex(key.as_bytes());
        assert_eq!(digest.len(), 64);
        assert!(digest.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(
            sha256_hex(b"hello"),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
    }

    #[test]
    fn classify_http_distinguishes_signin_auth_413_and_503() {
        assert_eq!(
            classify_http(403, "application/json", r#"{"error":"invalid write key"}"#)
                .unwrap_err()
                .kind,
            "write_key_rejected"
        );
        assert_eq!(
            classify_http(302, "text/html", "").unwrap_err().kind,
            "redirect_signin"
        );
        assert_eq!(
            classify_http(401, "application/json", r#"{"error":"missing"}"#)
                .unwrap_err()
                .kind,
            "auth"
        );
        assert_eq!(
            classify_http(413, "application/json", r#"{"error":"too large"}"#)
                .unwrap_err()
                .kind,
            "payload_too_large"
        );
        assert_eq!(
            classify_http(
                503,
                "application/json",
                r#"{"error":"GOLF_WRITE_KEY_SHA256 is not configured"}"#
            )
            .unwrap_err()
            .kind,
            "not_configured"
        );
        assert!(classify_http(200, "application/json", r#"{"ok":true}"#).is_ok());
    }

    fn recorded(id: &str, url: Option<&str>) -> crate::project::ChatgptSite {
        crate::project::ChatgptSite {
            project_id: id.to_owned(),
            name: id.to_owned(),
            url: url.map(str::to_owned),
            other: Default::default(),
        }
    }

    #[test]
    fn credentials_follow_the_origin_and_refresh_on_the_same_site() {
        let record = recorded("project", Some("https://recorded.example"));
        let prepared = Credentials::updated(None, ConnectInput::default(), None).expect("prepare");
        let bind = |url: &str, token: Option<&str>| ConnectInput {
            url: Some(url.into()),
            bearer_token: token.map(str::to_owned),
            write_key: None,
            rotate_write_key: false,
        };
        let first = Credentials::updated(
            Some(&prepared),
            bind("https://A.example:443/", Some("first")),
            Some(&record),
        )
        .expect("bind");
        assert_eq!(prepared.write_key, first.write_key);
        let refresh = Credentials::updated(
            Some(&first),
            ConnectInput {
                bearer_token: Some("second".into()),
                ..Default::default()
            },
            Some(&record),
        )
        .expect("refresh");
        assert_eq!(refresh.url.as_deref(), Some("https://a.example"));
        assert_eq!(first.session_id, refresh.session_id);
        assert_eq!(first.write_key, refresh.write_key);
        assert_eq!(refresh.bearer_token.as_deref(), Some("second"));
        let next = Credentials::updated(
            Some(&refresh),
            bind("https://b.example", None),
            Some(&record),
        )
        .expect("switch");
        assert_ne!(next.session_id, first.session_id);
        assert_ne!(next.write_key, first.write_key);
        assert!(next.bearer_token.is_none());
        let rotated = Credentials::updated(
            Some(&first),
            ConnectInput {
                write_key: Some("rotated".into()),
                ..Default::default()
            },
            Some(&record),
        )
        .expect("rotate key");
        assert_ne!(rotated.session_id, first.session_id);
    }

    #[test]
    fn replacing_a_record_with_an_unpublished_site_prepares_its_own_key() {
        let a = recorded("site-a", Some("https://a.example"));
        let old = Credentials::updated(
            None,
            ConnectInput {
                bearer_token: Some("old-token".into()),
                ..Default::default()
            },
            Some(&a),
        )
        .expect("connect to A");
        let dir = tempfile::tempdir().expect("project folder");
        let project = crate::project::Project::new(dir.path());
        fs::write(
            project.root.join(crate::project::SITE_MANIFEST),
            r#"{"project_id":"site-b","name":"B"}"#,
        )
        .expect("write legacy project record without a URL");
        let mut b = project
            .read()
            .expect("read legacy project")
            .chatgpt_site
            .expect("recorded B");
        let prepared =
            Credentials::updated(Some(&old), ConnectInput::default(), Some(&b)).expect("prepare B");
        assert!(prepared.url.is_none());
        assert!(prepared.bearer_token.is_none());
        assert_ne!(prepared.session_id, old.session_id);
        assert_ne!(prepared.write_key_sha256, old.write_key_sha256);
        b.url = Some("https://b.example".into());
        let bound = Credentials::updated(
            Some(&prepared),
            ConnectInput {
                bearer_token: Some("new-token".into()),
                ..Default::default()
            },
            Some(&b),
        )
        .expect("bind B");
        assert_eq!(bound.write_key_sha256, prepared.write_key_sha256);
        assert_eq!(bound.url, b.url);
        assert_eq!(bound.bearer_token.as_deref(), Some("new-token"));
    }

    #[test]
    fn only_loopback_origins_can_opt_in_to_http() {
        for url in [
            "http://localhost:9000/",
            "http://127.0.0.1:8080",
            "http://[::1]",
        ] {
            assert!(site_origin(url, true).is_ok());
            assert!(site_origin(url, false).is_err());
        }
        for url in [
            "http://localhost:80@other.example",
            "https://ok.example/private",
            "https://ok.example?redirect=1",
            "https://user@ok.example",
            "http://example.com:8000",
        ] {
            assert!(site_origin(url, true).is_err());
        }
    }

    struct Request {
        route: String,
        headers: BTreeMap<String, String>,
        body: Vec<u8>,
    }

    struct MockSite {
        address: std::net::SocketAddr,
        requests: Arc<Mutex<Vec<Request>>>,
        worker: Option<std::thread::JoinHandle<()>>,
    }

    impl MockSite {
        fn new(mut respond: impl FnMut(&Request) -> u16 + Send + 'static) -> Self {
            let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind mock Worker");
            let address = listener.local_addr().expect("worker address");
            let requests = Arc::new(Mutex::new(Vec::new()));
            let captured = requests.clone();
            let worker = std::thread::spawn(move || {
                for incoming in listener.incoming() {
                    let mut stream = incoming.expect("accept Worker request");
                    let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
                    let mut route = String::new();
                    if reader.read_line(&mut route).expect("request") == 0 {
                        break;
                    }
                    let mut headers = BTreeMap::new();
                    loop {
                        let mut line = String::new();
                        reader.read_line(&mut line).expect("header");
                        let Some((name, value)) = line.trim().split_once(':') else {
                            break;
                        };
                        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
                    }
                    let length = headers["content-length"].parse().expect("content length");
                    let mut body = vec![0; length];
                    reader.read_exact(&mut body).expect("request body");
                    let request = Request {
                        route: route.trim().to_owned(),
                        headers,
                        body,
                    };
                    let code = respond(&request);
                    captured.lock().expect("lock requests").push(request);
                    write!(stream, "HTTP/1.1 {code} Response\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}").expect("reply");
                }
            });
            Self {
                address,
                requests,
                worker: Some(worker),
            }
        }

        fn url(&self) -> String {
            format!("http://{}", self.address)
        }

        fn events(&self) -> Vec<Value> {
            let requests = self.requests.lock().expect("requests");
            requests
                .iter()
                .filter(|r| r.route.starts_with("POST /api/events "))
                .map(|r| {
                    assert!(r.body.len() <= MAX_EVENT_JSON_BYTES);
                    let mut event: Value = serde_json::from_slice(&r.body).expect("event JSON");
                    if let Some(digest) = event["data"]["event_data_sha256"].as_str() {
                        let route = format!("PUT /api/blobs/{digest} HTTP/1.1");
                        let body = &requests
                            .iter()
                            .find(|r| r.route == route)
                            .expect("external data")
                            .body;
                        assert_eq!(sha256_hex(body), digest);
                        event["data"] = serde_json::from_slice(body).expect("original data");
                    }
                    event
                })
                .collect()
        }
    }

    impl Drop for MockSite {
        fn drop(&mut self) {
            drop(std::net::TcpStream::connect(self.address).expect("wake mock Worker"));
            self.worker
                .take()
                .expect("worker")
                .join()
                .expect("join mock Worker");
        }
    }

    /// Starts an export labelled `label` on the page: one `activity_started` record.
    fn publish_command(live: &Arc<Live>, label: &str) {
        live.before("export", &json!({"label": label}), None)
            .expect("record the command")
            .expect("the command is recorded");
    }

    fn bind_mock(live: &Live, creds: Credentials) -> Arc<Credentials> {
        let creds = Arc::new(creds);
        *calls::lock(&live.site_push.creds) = Some(creds.clone());
        creds
    }

    #[test]
    fn an_iteration_holding_old_credentials_cannot_capture_the_new_sites_progress() {
        let folder = tempfile::tempdir().expect("project");
        let live = Live::new(crate::project::Project::new(folder.path()));
        live.state().enabled = true;
        let site_a = recorded("A", Some("https://a.example"));
        crate::site::record(&live.project, site_a.clone(), false).expect("record A");
        let first = bind_mock(
            &live,
            Credentials::updated(None, ConnectInput::default(), Some(&site_a)).expect("site A"),
        );
        let old_worker = MockSite::new(|_| 200);
        let mut state = WorkerState::default();
        assert!(
            state
                .push_step(&live, &first, &old_worker.url())
                .expect("A checkpoint")
        );
        let site_b = recorded("B", None);
        crate::site::record(&live.project, site_b.clone(), true)
            .expect("replace A with unpublished B");
        publish_command(&live, "belongs to B");
        let error = state
            .push_step(&live, &first, &old_worker.url())
            .expect_err("record changed before reconnect");
        assert_eq!(error.kind, "site_changed");
        assert!(error.message.contains("golf live site-connect"));
        assert_eq!(old_worker.requests.lock().expect("requests").len(), 1);
        bind_mock(
            &live,
            Credentials::updated(Some(&first), ConnectInput::default(), Some(&site_b))
                .expect("prepare B"),
        );
        assert!(
            !state
                .push_step(&live, &first, &old_worker.url())
                .expect("stale iteration")
        );
        assert_eq!(old_worker.events().len(), 1);
    }

    #[test]
    fn a_rejected_incremental_is_recovered_with_the_current_checkpoint() {
        let folder = tempfile::tempdir().expect("project");
        let live = Live::new(crate::project::Project::new(folder.path()));
        live.state().enabled = true;
        publish_command(&live, "open");
        let site = MockSite::new(|r| {
            let body: Value = serde_json::from_slice(&r.body).expect("event");
            if body["data"]["activity"]["arguments"]["label"] == "reject" {
                409
            } else {
                200
            }
        });
        let creds = Credentials::updated(
            None,
            ConnectInput {
                url: Some("https://site.example".into()),
                ..Default::default()
            },
            None,
        )
        .expect("credentials");
        let creds = bind_mock(&live, creds);
        let mut worker = WorkerState::default();
        let mut push = || worker.push_step(&live, &creds, &site.url()).expect("push");
        assert!(push());
        publish_command(&live, "reject");
        assert!(push());
        publish_command(&live, "after the rejected record");
        assert!(push());
        let events = site.events();
        assert_eq!(events.len(), 3);
        assert_eq!(events[1]["type"], "activity_started");
        assert_eq!(
            events[1]["data"]["activity"]["arguments"]["label"],
            "reject"
        );
        assert_eq!(events[2]["type"], "state_changed");
        assert_eq!(
            events[2]["data"]["activities"],
            live.snapshot()["activities"]
        );
        assert_eq!(
            events[2]["data"]["progress_id"],
            live.snapshot()["progress_id"]
        );
        assert!(!push());
    }

    #[test]
    fn saved_builds_publish_without_a_progress_event() {
        let folder = tempfile::tempdir().expect("project");
        let root = folder.path();
        fs::write(
            root.join("pyproject.toml"),
            "[tool.golf]\ndefault='stand'\n[tool.golf.models]\nstand='build/stand'",
        )
        .expect("configuration");
        let model = root.join("build/stand");
        fs::create_dir_all(model.join("payloads")).expect("model folder");
        let live = Live::new(crate::project::Project::new(root));
        let site = MockSite::new(|_| 200);
        let creds = bind_mock(
            &live,
            Credentials::updated(None, ConnectInput::default(), None).expect("credentials"),
        );
        let mut worker = WorkerState::default();
        assert!(
            worker
                .push_step(&live, &creds, &site.url())
                .expect("empty checkpoint")
        );
        use crate::model_artifacts::fixture;

        let first = fixture::box_group("first");
        let second = fixture::box_group("second");
        let first_fingerprint = fixture::save(&model, &first, b"private");
        let manifest = model.join("manifest.json");
        let first_manifest = fs::read(&manifest).expect("first manifest");
        let second_fingerprint = fixture::save(&model, &second, b"private");
        let second_manifest = fs::read(&manifest).expect("second manifest");
        for (group, fingerprint, manifest_bytes) in [
            (&first, &first_fingerprint, &first_manifest),
            (&second, &second_fingerprint, &second_manifest),
            (&first, &first_fingerprint, &first_manifest),
        ] {
            fs::write(&manifest, manifest_bytes).expect("publish fixture manifest");
            let split = fixture::expected_split(group);
            let digest = sha256_hex(&split.index);
            assert!(
                worker
                    .push_step(&live, &creds, &site.url())
                    .expect("publish changed geometry")
            );
            assert!(
                !worker
                    .push_step(&live, &creds, &site.url())
                    .expect("unchanged build")
            );
            let events = site.events();
            let latest = &events.last().expect("checkpoint")["data"];
            let url = latest["catalog"]["models"]["stand"]["geometry"]
                .as_str()
                .expect("geometry URL");
            assert_eq!(url, format!("/golf/models/{fingerprint}.golf-index"));
            assert_eq!(latest["project_files"][url], digest);
        }
        let events = site.events();
        assert_eq!(events.len(), 4);
        assert_ne!(events[1]["id"], events[3]["id"]);
        // First build uploads 1 part + 1 index; second reuses the shared part and uploads 1 index.
        assert_eq!(worker.blobs_uploaded, 3);
    }

    #[test]
    fn first_push_of_more_parts_than_open_bound_succeeds_and_recovers_removed_blob() {
        use crate::model_artifacts::fixture;

        let folder = tempfile::tempdir().expect("project");
        let root = folder.path();
        fs::write(
            root.join("pyproject.toml"),
            "[tool.golf]\ndefault='many'\n[tool.golf.models]\nmany='build/many'\nreal='build/real'\n",
        )
        .expect("configuration");
        let many_dir = root.join("build/many");
        let real_dir = root.join("build/real");
        let real_group = fixture::box_group("real");
        let _real_fp = fixture::save(&real_dir, &real_group, b"real-model");
        let real_split = fixture::expected_split(&real_group);
        let real_part_sha = real_split.parts[0].0.clone();
        let real_index_sha = sha256_hex(&real_split.index);
        let target_sha = std::cmp::max(real_part_sha, real_index_sha);
        let target_path = crate::model_artifacts::page_file_path(root, &target_sha);

        // Build more synthetic parts than MAX_OPEN_SITE_BLOBS, with at least MAX_OPEN_SITE_BLOBS
        // sorting before `target_sha` so `target_sha` is opened in a later batch.
        let many_fp = fixture::save(&many_dir, &fixture::box_group("many"), b"many-model");
        let many_idx = b"many-index-bytes".to_vec();
        let mut parts = Vec::new();
        let mut before_target = usize::from(sha256_hex(&many_idx) < target_sha);
        let mut seed = 0_u32;
        while parts.len() < MAX_OPEN_SITE_BLOBS + 8 || before_target < MAX_OPEN_SITE_BLOBS {
            let bytes = format!("synthetic-site-part-{seed:06}").into_bytes();
            let digest = sha256_hex(&bytes);
            seed += 1;
            if before_target < MAX_OPEN_SITE_BLOBS && digest >= target_sha {
                continue;
            }
            if digest < target_sha {
                before_target += 1;
            }
            parts.push(bytes);
        }
        let part_refs: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
        let many_entry = fixture::write_synthetic_page_files(root, &many_fp, &many_idx, &part_refs);

        // Remove `target_path` during the first blob upload to simulate a concurrent prune before
        // batch 2 opens it; the push must regenerate it via `page_files` and succeed.
        let mut removed_once = false;
        let target_to_remove = target_path.clone();
        let site = MockSite::new(move |request| {
            if !removed_once && request.route.starts_with("PUT /api/blobs/") {
                removed_once = true;
                let _ = fs::remove_file(&target_to_remove);
            }
            200
        });
        let live = Live::new(crate::project::Project::new(root));
        let creds = bind_mock(
            &live,
            Credentials::updated(None, ConnectInput::default(), None).expect("credentials"),
        );
        let mut worker = WorkerState::default();
        assert!(
            worker
                .push_step(&live, &creds, &site.url())
                .expect("push across multiple open batches")
        );
        // many: parts.len() + 1 index; real: 1 part + 1 index.
        let expected_blobs = parts.len() + 3;
        assert!(expected_blobs > MAX_OPEN_SITE_BLOBS);
        assert_eq!(worker.blobs_uploaded, expected_blobs as u64);
        assert!(
            target_path.is_file(),
            "removed blob recreated via page_files"
        );
        let events = site.events();
        let latest = &events.last().expect("checkpoint")["data"];
        let many_url = format!("/golf/models/{many_fp}.golf-index");
        assert_eq!(latest["project_files"][&many_url], many_entry.index.sha256);
    }

    #[test]
    fn site_seed_includes_posts() {
        let folder = tempfile::tempdir().expect("project");
        crate::live::headless::post(
            folder.path(),
            json!({"name":"findings","value":{"ok":true}}),
        )
        .expect("post without live process");
        let live = Live::new(crate::project::Project::new(folder.path()));
        live.load_log().expect("restore posts at next live start");
        live.state().enabled = true;
        let site = MockSite::new(|_| 200);
        let creds = Credentials::updated(
            None,
            ConnectInput {
                url: Some("https://site.example".into()),
                ..Default::default()
            },
            None,
        )
        .expect("credentials");
        let creds = bind_mock(&live, creds);
        let mut worker = WorkerState::default();
        assert!(worker.push_step(&live, &creds, &site.url()).expect("seed"));
        let events = site.events();
        assert_eq!(events[0]["type"], "state_changed");
        assert_eq!(events[1]["type"], "content_posted");
        assert_eq!(
            events[1]["data"],
            json!({"name":"findings","value":{"ok":true}})
        );
    }

    #[test]
    fn a_checkpoint_during_a_build_gives_the_parts_shown_so_far_and_uploads_them() {
        let folder = tempfile::tempdir().expect("project");
        let live = Live::new(crate::project::Project::new(folder.path()));
        live.load_log().expect("the log loads");
        live.state().enabled = true;
        let entry = live
            .before("build", &json!({}), None)
            .expect("begin")
            .expect("the build is recorded");
        let transfer = b"leg transfer";
        let blob = sha256_hex(transfer);
        let parts = live.project.out().join(crate::live::PARTS);
        fs::create_dir_all(&parts).expect("parts folder");
        fs::write(parts.join(&blob), transfer).expect("store the transfer");
        let mut location = [0.0; 16];
        for diagonal in [0, 5, 10, 15] {
            location[diagonal] = 1.0;
        }
        live.part_shown(crate::live::PartShown {
            entry,
            target: "stand".into(),
            part: "stand.leg".into(),
            index: 0,
            bytes: transfer.len() as u64,
            location,
            replaces: None,
            input: None,
            blob: Some(blob.clone()),
            skipped: None,
        })
        .expect("the part is recorded");
        let site = MockSite::new(|_| 200);
        let creds = bind_mock(
            &live,
            Credentials::updated(
                None,
                ConnectInput {
                    url: Some("https://site.example".into()),
                    ..Default::default()
                },
                None,
            )
            .expect("credentials"),
        );
        let mut worker = WorkerState::default();
        assert!(worker.push_step(&live, &creds, &site.url()).expect("seed"));
        {
            let requests = site.requests.lock().expect("requests");
            let upload = format!("PUT /api/blobs/{blob} HTTP/1.1");
            assert!(
                requests
                    .iter()
                    .any(|r| r.route == upload && r.body == transfer),
                "the part's transfer is uploaded with the checkpoint"
            );
        }
        let events = site.events();
        assert_eq!(events[0]["type"], "state_changed");
        let shown = &events[0]["data"]["parts_shown"];
        assert_eq!(shown.as_array().map(Vec::len), Some(1));
        assert_eq!(shown[0]["part"], "stand.leg");
        assert_eq!(shown[0]["blob"], blob.as_str());
    }

    #[test]
    fn file_bytes_precede_incremental_posts_and_headless_seed_posts() {
        let folder = tempfile::tempdir().expect("project");
        let bytes = vec![b'x'; MAX_BLOB_CHUNK_BYTES + 17];
        let digest = sha256_hex(&bytes);
        let files = folder.path().join(".golf/live/files");
        fs::create_dir_all(&files).expect("file storage");
        fs::write(files.join(&digest), &bytes).expect("store file");
        let post = json!({"name":"simulation","value":{"file":{
            "sha256":digest,"bytes":bytes.len(),"format":"golf-system-recording"
        }}});
        crate::live::headless::post(folder.path(), post.clone()).expect("headless post");
        let live = Live::new(crate::project::Project::new(folder.path()));
        live.load_log().expect("restore headless post");
        live.state().enabled = true;
        let site = MockSite::new(|_| 200);
        let creds = bind_mock(
            &live,
            Credentials::updated(
                None,
                ConnectInput {
                    url: Some("https://site.example".into()),
                    ..Default::default()
                },
                None,
            )
            .expect("credentials"),
        );
        let mut worker = WorkerState::default();
        assert!(worker.push_step(&live, &creds, &site.url()).expect("seed"));
        {
            let requests = site.requests.lock().expect("requests");
            assert_eq!(requests.len(), 5);
            assert!(requests[0].route.starts_with("PUT /api/blobs/"));
            assert!(requests[1].route.starts_with("PUT /api/blobs/"));
            assert_eq!(
                requests[2].route,
                format!("PUT /api/blobs/{digest}?manifest=1 HTTP/1.1")
            );
            assert!(requests[3].route.starts_with("POST /api/events "));
            assert!(requests[4].route.starts_with("POST /api/events "));
        }
        assert_eq!(site.events()[1]["data"], post);
        assert_eq!(worker.blobs_uploaded, 1);

        let second = b"second recording";
        let second_digest = sha256_hex(second);
        fs::write(files.join(&second_digest), second).expect("second file");
        let next = json!({"name":"simulation","version":2,"value":{"file":{
            "sha256":second_digest,"bytes":second.len()
        }}});
        live.post(next.clone()).expect("live post");
        assert!(
            worker
                .push_step(&live, &creds, &site.url())
                .expect("incremental")
        );
        let requests = site.requests.lock().expect("requests");
        assert_eq!(requests.len(), 7);
        assert_eq!(
            requests[5].route,
            format!("PUT /api/blobs/{second_digest} HTTP/1.1")
        );
        assert_eq!(requests[5].body, second);
        assert!(requests[6].route.starts_with("POST /api/events "));
        drop(requests);
        assert_eq!(
            site.events().last().expect("post")["data"]["value"],
            next["value"]
        );
    }

    #[test]
    fn missing_post_file_does_not_block_its_post() {
        let folder = tempfile::tempdir().expect("project");
        let digest = sha256_hex(b"missing");
        crate::live::headless::post(
            folder.path(),
            json!({"name":"simulation","value":{"file":{"sha256":digest,"bytes":7}}}),
        )
        .expect("headless post");
        let live = Live::new(crate::project::Project::new(folder.path()));
        live.load_log().expect("restore post");
        let site = MockSite::new(|_| 200);
        let creds = bind_mock(
            &live,
            Credentials::updated(
                None,
                ConnectInput {
                    url: Some("https://site.example".into()),
                    ..Default::default()
                },
                None,
            )
            .expect("credentials"),
        );
        let mut worker = WorkerState::default();
        assert!(
            worker
                .push_step(&live, &creds, &site.url())
                .expect("seed without bytes")
        );
        assert_eq!(site.events()[1]["type"], "content_posted");
        assert_eq!(worker.blobs_uploaded, 0);
    }

    #[test]
    fn invalid_and_oversize_post_files_do_not_block_later_progress() {
        let folder = tempfile::tempdir().expect("project");
        let digest = sha256_hex(b"large");
        let files = folder.path().join(".golf/live/files");
        fs::create_dir_all(&files).expect("file directory");
        fs::File::create(files.join(&digest))
            .expect("sparse file")
            .set_len(MAX_FILE_BYTES + 1)
            .expect("oversize file");
        for (name, value) in [
            ("malformed", json!({"file":"not a reference"})),
            (
                "oversize",
                json!({"file":{"sha256":digest,"bytes":MAX_FILE_BYTES+1}}),
            ),
        ] {
            crate::live::headless::post(folder.path(), json!({"name":name,"value":value}))
                .expect("post");
        }
        crate::live::headless::post(folder.path(), json!({"name":"findings","value":42}))
            .expect("later post");
        let live = Live::new(crate::project::Project::new(folder.path()));
        live.load_log().expect("restore posts");
        let site = MockSite::new(|_| 200);
        let creds = bind_mock(
            &live,
            Credentials::updated(
                None,
                ConnectInput {
                    url: Some("https://site.example".into()),
                    ..Default::default()
                },
                None,
            )
            .expect("credentials"),
        );
        let mut worker = WorkerState::default();
        assert!(
            worker
                .push_step(&live, &creds, &site.url())
                .expect("push all posts")
        );
        assert_eq!(
            site.events()
                .iter()
                .map(|event| event["type"].as_str().expect("event type"))
                .collect::<Vec<_>>(),
            [
                "state_changed",
                "content_posted",
                "content_posted",
                "content_posted"
            ]
        );
        assert!(
            site.events()
                .iter()
                .any(|event| event["data"]["value"] == 42)
        );
        assert_eq!(worker.blobs_uploaded, 0);
    }

    #[test]
    fn large_checkpoints_publish_losslessly_across_an_upload_boundary() {
        let folder = tempfile::tempdir().expect("project");
        let live = Live::new(crate::project::Project::new(folder.path()));
        live.state().enabled = true;
        let command = |label: &str| publish_command(&live, label);
        command("first");
        for _ in 0..20 {
            command(&"a".repeat(3500));
        }
        let seed = live.snapshot();
        // A command can start while the Site is receiving the previous checkpoint.
        let current = live.clone();
        let mut once = true;
        let site = MockSite::new(move |_| {
            if once {
                once = false;
                publish_command(&current, "during the checkpoint");
            }
            200
        });
        let creds = Credentials::updated(
            None,
            ConnectInput {
                url: Some("https://first.example".into()),
                bearer_token: Some("token".into()),
                ..Default::default()
            },
            None,
        )
        .expect("credentials");
        let creds = bind_mock(&live, creds);
        let mut worker = WorkerState::default();
        let push =
            |worker: &mut WorkerState| worker.push_step(&live, &creds, &site.url()).expect("push");
        assert!(push(&mut worker));
        {
            let requests = site.requests.lock().expect("requests");
            assert_eq!(
                requests[0].headers["oai-sites-authorization"],
                "Bearer token"
            );
            assert_eq!(requests[0].headers["x-golf-write-key"], creds.write_key);
        }
        let initial = site.events();
        assert_eq!(initial.len(), 1);
        assert_eq!(initial[0]["data"]["activities"], seed["activities"]);
        assert_eq!(initial[0]["data"]["progress_id"], seed["progress_id"]);
        assert!(push(&mut worker));
        let events = site.events();
        assert_eq!(
            events
                .iter()
                .map(|e| e["type"].as_str().expect("event kind"))
                .collect::<Vec<_>>(),
            ["state_changed", "activity_started"]
        );
        assert_eq!(
            events[1]["data"]["activity"]["arguments"]["label"],
            "during the checkpoint"
        );
        assert_eq!(
            events[1]["data"]["progress_id"],
            live.snapshot()["progress_id"]
        );
        command("after the checkpoint");
        assert!(push(&mut worker));
        assert_eq!(
            site.events().last().expect("latest")["data"]["activity"]["arguments"]["label"],
            "after the checkpoint"
        );
        let same = Credentials::updated(
            Some(&creds),
            ConnectInput {
                bearer_token: Some("new".into()),
                ..Default::default()
            },
            None,
        )
        .expect("refresh");
        let same = bind_mock(&live, same);
        assert!(
            !worker
                .push_step(&live, &same, &site.url())
                .expect("same Site up to date")
        );
        let next = MockSite::new(|_| 200);
        let other = Credentials::updated(
            Some(&same),
            ConnectInput {
                url: Some("https://other.example".into()),
                ..Default::default()
            },
            None,
        )
        .expect("new site");
        let other = bind_mock(&live, other);
        assert!(
            worker
                .push_step(&live, &other, &next.url())
                .expect("seed new site")
        );
        let events = next.events();
        assert_eq!(
            events.last().expect("new seed")["data"]["activities"],
            live.snapshot()["activities"]
        );
        for request in next.requests.lock().expect("requests").iter() {
            assert!(!request.headers.contains_key("oai-sites-authorization"));
            assert_eq!(request.headers["x-golf-write-key"], other.write_key);
        }
    }

    #[test]
    fn site_push_uploads_part_diff_files_from_page_files_on_checkpoint_and_incremental() {
        let folder = tempfile::tempdir().expect("project");
        let root = folder.path();
        let before_bytes = b"before-part-bytes";
        let idx1_bytes = b"change-index-1";
        let added1_bytes = b"added-piece-1";
        let idx2_bytes = b"change-index-2";
        let added2_bytes = b"added-piece-2";

        let before_sha = sha256_hex(before_bytes);
        let idx1_sha = sha256_hex(idx1_bytes);
        let added1_sha = sha256_hex(added1_bytes);
        let idx2_sha = sha256_hex(idx2_bytes);
        let added2_sha = sha256_hex(added2_bytes);
        for (sha, bytes) in [
            (&before_sha, before_bytes.as_slice()),
            (&idx1_sha, idx1_bytes.as_slice()),
            (&added1_sha, added1_bytes.as_slice()),
            (&idx2_sha, idx2_bytes.as_slice()),
            (&added2_sha, added2_bytes.as_slice()),
        ] {
            crate::model_artifacts::write_page_file(root, sha, bytes).expect("write page file");
        }

        let live = Live::new(crate::project::Project::new(root));
        live.load_log().expect("load log");
        live.state().enabled = true;
        let fp1 = "1".repeat(64);
        let run1 = live
            .before("build", &json!({}), None)
            .expect("begin 1")
            .expect("run1 id");
        live.part_diff(
            run1,
            "stand",
            json!({
                "fingerprint": fp1,
                "change": "changed",
                "old": before_sha,
                "new": "2".repeat(64),
                "uses": [[0, 0]],
                "blob": idx1_sha,
                "files": [
                    [idx1_sha, idx1_bytes.len()],
                    [before_sha, before_bytes.len()],
                    [added1_sha, added1_bytes.len()],
                ],
                "method": "exact",
                "added_mm3": 10.0,
                "removed_mm3": 0.0,
                "ignored": 0,
                "name": "stand.top",
            }),
        )
        .expect("diff 1");
        live.part_diff_done(run1, "stand", &fp1, false)
            .expect("done 1");
        let mut outcome1 = crate::server::Outcome {
            value: json!({"artifact": "stand", "fingerprint": fp1}),
            error: false,
            images: vec![],
        };
        live.after(
            Some(run1),
            &mut outcome1,
            &std::sync::atomic::AtomicBool::new(false),
        );

        let site = MockSite::new(|_| 200);
        let creds = bind_mock(
            &live,
            Credentials::updated(
                None,
                ConnectInput {
                    url: Some("https://site.example".into()),
                    ..Default::default()
                },
                None,
            )
            .expect("credentials"),
        );
        let mut worker = WorkerState::default();
        assert!(worker.push_step(&live, &creds, &site.url()).expect("seed"));
        {
            let requests = site.requests.lock().expect("requests");
            let first_event = requests
                .iter()
                .position(|r| r.route.starts_with("POST /api/events "))
                .expect("seed event");
            let uploaded_routes: Vec<&str> = requests[..first_event]
                .iter()
                .map(|r| r.route.as_str())
                .collect();
            for sha in [&before_sha, &idx1_sha, &added1_sha] {
                let expected = format!("PUT /api/blobs/{sha} HTTP/1.1");
                assert!(
                    uploaded_routes.contains(&expected.as_str()),
                    "missing {expected} in {uploaded_routes:?}"
                );
            }
        }
        assert_eq!(worker.blobs_uploaded, 3);
        let seed_event = &site.events()[0];
        assert_eq!(seed_event["type"], "state_changed");
        assert!(seed_event["data"].get("part_changes").is_none());
        assert_eq!(
            seed_event["data"]["part_diffs"].as_array().map(Vec::len),
            Some(1)
        );
        assert_eq!(
            seed_event["data"]["part_diffs_done"]
                .as_array()
                .map(Vec::len),
            Some(1)
        );

        // Second build pushes incrementally: `before_sha` is already uploaded, so only `idx2` and
        // `added2` are uploaded before the incremental `part_diff` event.
        let reqs_before = site.requests.lock().expect("requests").len();
        let fp2 = "3".repeat(64);
        let run2 = live
            .before("build", &json!({}), None)
            .expect("begin 2")
            .expect("run2 id");
        live.part_diff(
            run2,
            "stand",
            json!({
                "fingerprint": fp2,
                "change": "changed",
                "old": before_sha,
                "new": "4".repeat(64),
                "uses": [[0, 0]],
                "blob": idx2_sha,
                "files": [
                    [idx2_sha, idx2_bytes.len()],
                    [before_sha, before_bytes.len()],
                    [added2_sha, added2_bytes.len()],
                ],
                "method": "exact",
                "added_mm3": 20.0,
                "removed_mm3": 0.0,
                "ignored": 0,
                "name": "stand.top",
            }),
        )
        .expect("diff 2");
        live.part_diff_done(run2, "stand", &fp2, false)
            .expect("done 2");
        let mut outcome2 = crate::server::Outcome {
            value: json!({"artifact": "stand", "fingerprint": fp2}),
            error: false,
            images: vec![],
        };
        live.after(
            Some(run2),
            &mut outcome2,
            &std::sync::atomic::AtomicBool::new(false),
        );

        assert!(
            worker
                .push_step(&live, &creds, &site.url())
                .expect("incremental")
        );
        assert_eq!(worker.blobs_uploaded, 5);
        {
            let requests = site.requests.lock().expect("requests");
            let new_reqs = &requests[reqs_before..];
            let first_event = new_reqs
                .iter()
                .position(|r| r.route.starts_with("POST /api/events "))
                .expect("incremental event");
            let uploaded_routes: Vec<&str> = new_reqs[..first_event]
                .iter()
                .map(|r| r.route.as_str())
                .collect();
            assert_eq!(uploaded_routes.len(), 2);
            assert!(
                uploaded_routes.contains(&format!("PUT /api/blobs/{idx2_sha} HTTP/1.1").as_str())
            );
            assert!(
                uploaded_routes.contains(&format!("PUT /api/blobs/{added2_sha} HTTP/1.1").as_str())
            );
        }
        let events = site.events();
        assert!(
            events
                .iter()
                .any(|e| e["type"] == "part_diff" && e["data"]["blob"] == idx2_sha)
        );
        assert!(
            events
                .iter()
                .any(|e| e["type"] == "part_diff_done" && e["data"]["fingerprint"] == fp2)
        );
    }

    #[test]
    fn site_push_checkpoint_drops_legacy_part_changes() {
        let folder = tempfile::tempdir().expect("project");
        let log_dir = folder.path().join(".golf/live");
        fs::create_dir_all(&log_dir).expect("live dir");
        fs::write(
            log_dir.join("live.jsonl"),
            format!(
                "{}\n{}\n",
                json!({
                    "kind": "snapshot",
                    "schema": 2,
                    "id": 1,
                    "state": {
                        "progress_id": 1,
                        "activities": [],
                        "posts": [],
                        "part_changes": [{"activity": 0, "target": "stand", "part": "stand.top", "change": "changed"}],
                    }
                }),
                json!({
                    "kind": "event",
                    "schema": 2,
                    "id": 2,
                    "at": 2000,
                    "type": "part_change",
                    "data": {"activity": 0, "target": "stand", "part": "stand.top", "change": "changed"}
                }),
            ),
        )
        .expect("write legacy log");

        let live = Live::new(crate::project::Project::new(folder.path()));
        live.load_log().expect("load legacy log");
        let site = MockSite::new(|_| 200);
        let creds = bind_mock(
            &live,
            Credentials::updated(
                None,
                ConnectInput {
                    url: Some("https://site.example".into()),
                    ..Default::default()
                },
                None,
            )
            .expect("credentials"),
        );
        let mut worker = WorkerState::default();
        assert!(worker.push_step(&live, &creds, &site.url()).expect("seed"));
        let events = site.events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["type"], "state_changed");
        assert!(events[0]["data"].get("part_changes").is_none());
        assert_eq!(events[0]["data"]["part_diffs"], json!([]));
        assert_eq!(events[0]["data"]["part_diffs_done"], json!([]));
    }
}
