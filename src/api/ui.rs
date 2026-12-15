use std::fs;
use std::io::ErrorKind;
#[cfg(feature = "embedded-ui")]
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use axum::body::Body;
use axum::extract::State;
use axum::http::header::{
    ACCEPT_ENCODING, ALLOW, CACHE_CONTROL, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, ETAG,
    IF_NONE_MATCH, VARY,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};

use crate::config::AgentConfig;
use crate::{app_error, AppResult};

use super::ApiState;

const X_CONTENT_TYPE_OPTIONS: HeaderName = HeaderName::from_static("x-content-type-options");
const NOSNIFF: HeaderValue = HeaderValue::from_static("nosniff");
const MAX_STATIC_ASSET_BYTES: u64 = 32 * 1024 * 1024;
const ALLOW_GET_HEAD: HeaderValue = HeaderValue::from_static("GET, HEAD");
const CACHE_IMMUTABLE: HeaderValue =
    HeaderValue::from_static("public, max-age=31536000, immutable");
const CACHE_NO_CACHE: HeaderValue = HeaderValue::from_static("no-cache");
const CACHE_STATIC: HeaderValue = HeaderValue::from_static("public, max-age=3600");
const VARY_ACCEPT_ENCODING: HeaderValue = HeaderValue::from_static("Accept-Encoding");

#[cfg(feature = "embedded-ui")]
mod embedded {
    include!(concat!(env!("OUT_DIR"), "/embedded_ui_assets.rs"));

    pub(super) fn get(relative_path: &str) -> Option<&'static EmbeddedUiAsset> {
        EMBEDDED_UI_ASSETS
            .binary_search_by_key(&relative_path, |asset| asset.path)
            .ok()
            .map(|index| &EMBEDDED_UI_ASSETS[index])
    }
}

#[derive(Clone, Debug)]
pub(super) enum FrontendAssets {
    Directory(Arc<PathBuf>),
    #[cfg(feature = "embedded-ui")]
    Embedded,
    #[cfg_attr(feature = "embedded-ui", allow(dead_code))]
    None,
}

impl FrontendAssets {
    pub(super) fn from_config(config: &AgentConfig) -> AppResult<Self> {
        if let Some(dir) = &config.web_static_dir {
            return Self::from_directory(dir);
        }
        Ok(Self::default_without_directory())
    }

    pub(super) fn from_directory(dir: &Path) -> AppResult<Self> {
        let canonical = fs::canonicalize(dir)
            .map_err(|err| app_error(format!("invalid web.static_dir {}: {err}", dir.display())))?;
        if !canonical.is_dir() {
            return Err(app_error(format!(
                "web.static_dir {} is not a directory",
                canonical.display()
            )));
        }
        let index_path = canonical.join("index.html");
        let canonical_index = fs::canonicalize(&index_path).map_err(|_| {
            app_error(format!(
                "web.static_dir {} must contain index.html",
                canonical.display()
            ))
        })?;
        if !canonical_index.starts_with(&canonical) || !canonical_index.is_file() {
            return Err(app_error(format!(
                "web.static_dir {} must contain a readable index.html inside the directory",
                canonical.display()
            )));
        }
        Ok(Self::Directory(Arc::new(canonical)))
    }

    pub(super) fn default_without_directory() -> Self {
        #[cfg(feature = "embedded-ui")]
        {
            Self::Embedded
        }
        #[cfg(not(feature = "embedded-ui"))]
        {
            Self::None
        }
    }

    pub(super) fn is_enabled(&self) -> bool {
        !matches!(self, Self::None)
    }
}

pub(super) fn configured_ui_mode(config: &AgentConfig) -> &'static str {
    if config.web_static_dir.is_some() {
        "directory"
    } else if cfg!(feature = "embedded-ui") {
        "embedded"
    } else {
        "disabled"
    }
}

pub(super) fn describe_ui_mode(config: &AgentConfig) -> String {
    if let Some(dir) = &config.web_static_dir {
        format!("web UI: directory {}", dir.display())
    } else if cfg!(feature = "embedded-ui") {
        "web UI: embedded".to_string()
    } else {
        "web UI: disabled".to_string()
    }
}

enum AssetBytes {
    #[cfg(feature = "embedded-ui")]
    Static(&'static [u8]),
    Owned(Vec<u8>),
}

impl AssetBytes {
    fn len(&self) -> usize {
        match self {
            #[cfg(feature = "embedded-ui")]
            Self::Static(bytes) => bytes.len(),
            Self::Owned(bytes) => bytes.len(),
        }
    }

    fn into_body(self) -> Body {
        match self {
            #[cfg(feature = "embedded-ui")]
            Self::Static(bytes) => Body::from(bytes),
            Self::Owned(bytes) => Body::from(bytes),
        }
    }
}

enum ResolvedAssetOutcome {
    Asset {
        served_path: String,
        bytes: AssetBytes,
        content_encoding: Option<&'static str>,
        etag: String,
        vary_encoding: bool,
    },
    Head {
        served_path: String,
        content_length: usize,
        content_encoding: Option<&'static str>,
        etag: String,
        vary_encoding: bool,
    },
    NotModified {
        served_path: String,
        etag: String,
        vary_encoding: bool,
    },
}

pub(super) async fn serve_frontend(
    State(state): State<Arc<ApiState>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    if method != Method::GET && method != Method::HEAD {
        return (
            StatusCode::METHOD_NOT_ALLOWED,
            [(ALLOW, ALLOW_GET_HEAD)],
            "Method Not Allowed",
        )
            .into_response();
    }

    let relative_path = match normalize_request_path(uri.path()) {
        Ok(path) => path,
        Err(status) => return status.into_response(),
    };

    let is_head = method == Method::HEAD;
    let outcome = match &state.frontend {
        FrontendAssets::Directory(root) => {
            match load_directory_asset(
                root.clone(),
                relative_path,
                is_head,
                accepts_encoding(&headers, "br"),
                accepts_encoding(&headers, "gzip"),
                headers
                    .get_all(IF_NONE_MATCH)
                    .iter()
                    .filter_map(|v| v.to_str().ok())
                    .map(str::to_owned)
                    .collect(),
            )
            .await
            {
                Ok(outcome) => outcome,
                Err(status) => return status.into_response(),
            }
        }
        #[cfg(feature = "embedded-ui")]
        FrontendAssets::Embedded => load_embedded_asset(&relative_path, is_head, &headers),
        FrontendAssets::None => None,
    };

    let Some(outcome) = outcome else {
        return StatusCode::NOT_FOUND.into_response();
    };

    build_outcome_response(outcome)
}

#[cfg(feature = "embedded-ui")]
fn load_embedded_asset(
    relative_path: &str,
    is_head: bool,
    headers: &HeaderMap,
) -> Option<ResolvedAssetOutcome> {
    let asset = if let Some(asset) = embedded::get(relative_path) {
        asset
    } else if is_asset_like_path(relative_path) {
        return None;
    } else {
        embedded::get("index.html")?
    };

    let use_gzip = asset.gzipped && accepts_encoding(headers, "gzip");
    let content_encoding = if use_gzip { Some("gzip") } else { None };
    let etag = if use_gzip {
        format!("\"{}-gz\"", asset.hash)
    } else {
        format!("\"{}\"", asset.hash)
    };
    let vary_encoding = asset.gzipped;

    if if_none_match_matches(headers, &etag) {
        return Some(ResolvedAssetOutcome::NotModified {
            served_path: asset.path.to_string(),
            etag,
            vary_encoding,
        });
    }

    if is_head {
        let content_length = if use_gzip || !asset.gzipped {
            asset.bytes.len()
        } else {
            asset.raw_len
        };
        return Some(ResolvedAssetOutcome::Head {
            served_path: asset.path.to_string(),
            content_length,
            content_encoding,
            etag,
            vary_encoding,
        });
    }

    let bytes = if use_gzip || !asset.gzipped {
        AssetBytes::Static(asset.bytes)
    } else {
        let mut decoder = flate2::read::GzDecoder::new(asset.bytes);
        let mut decoded = Vec::with_capacity(asset.raw_len);
        if decoder.read_to_end(&mut decoded).is_err() {
            return None;
        }
        AssetBytes::Owned(decoded)
    };

    Some(ResolvedAssetOutcome::Asset {
        served_path: asset.path.to_string(),
        bytes,
        content_encoding,
        etag,
        vary_encoding,
    })
}

async fn load_directory_asset(
    root: Arc<PathBuf>,
    relative_path: String,
    is_head: bool,
    accepts_br: bool,
    accepts_gzip: bool,
    if_none_match: Vec<String>,
) -> Result<Option<ResolvedAssetOutcome>, StatusCode> {
    tokio::task::spawn_blocking(move || {
        read_directory_asset_sync(
            &root,
            &relative_path,
            is_head,
            accepts_br,
            accepts_gzip,
            &if_none_match,
        )
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

fn read_directory_asset_sync(
    root: &Path,
    relative_path: &str,
    is_head: bool,
    accepts_br: bool,
    accepts_gzip: bool,
    if_none_match: &[String],
) -> Result<Option<ResolvedAssetOutcome>, StatusCode> {
    let resolved = if let Some(found) = resolve_regular_file_inside_root(root, relative_path)? {
        (relative_path.to_string(), found)
    } else if is_asset_like_path(relative_path) {
        return Ok(None);
    } else if let Some(index) = resolve_regular_file_inside_root(root, "index.html")? {
        ("index.html".to_string(), index)
    } else {
        return Ok(None);
    };

    let (served_path, (raw_path, raw_meta)) = resolved;
    let br_sidecar = resolve_sidecar_inside_root(root, &raw_path, "br")?;
    let gz_sidecar = resolve_sidecar_inside_root(root, &raw_path, "gz")?;
    let has_sidecar = br_sidecar.is_some() || gz_sidecar.is_some();

    let (chosen_path, chosen_meta, content_encoding, suffix) = if accepts_br {
        if let Some((path, meta)) = br_sidecar {
            (path, meta, Some("br"), "-br")
        } else if accepts_gzip {
            if let Some((path, meta)) = gz_sidecar {
                (path, meta, Some("gzip"), "-gz")
            } else {
                (raw_path, raw_meta.clone(), None, "")
            }
        } else {
            (raw_path, raw_meta.clone(), None, "")
        }
    } else if accepts_gzip {
        if let Some((path, meta)) = gz_sidecar {
            (path, meta, Some("gzip"), "-gz")
        } else {
            (raw_path, raw_meta.clone(), None, "")
        }
    } else {
        (raw_path, raw_meta.clone(), None, "")
    };

    let modified_nanos = raw_meta
        .modified()
        .ok()
        .and_then(|ts| ts.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let etag = format!("\"{:x}-{:x}{suffix}\"", raw_meta.len(), modified_nanos);
    let vary_encoding = has_sidecar || content_encoding.is_some();

    if if_none_match_list_matches(if_none_match, &etag) {
        return Ok(Some(ResolvedAssetOutcome::NotModified {
            served_path,
            etag,
            vary_encoding,
        }));
    }

    if is_head {
        return Ok(Some(ResolvedAssetOutcome::Head {
            served_path,
            content_length: chosen_meta.len() as usize,
            content_encoding,
            etag,
            vary_encoding,
        }));
    }

    if chosen_meta.len() > MAX_STATIC_ASSET_BYTES {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }

    let bytes = fs::read(&chosen_path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Some(ResolvedAssetOutcome::Asset {
        served_path,
        bytes: AssetBytes::Owned(bytes),
        content_encoding,
        etag,
        vary_encoding,
    }))
}

fn resolve_sidecar_inside_root(
    root: &Path,
    raw_path: &Path,
    ext: &str,
) -> Result<Option<(PathBuf, fs::Metadata)>, StatusCode> {
    let mut candidate_os = raw_path.as_os_str().to_os_string();
    candidate_os.push(".");
    candidate_os.push(ext);
    let candidate = PathBuf::from(candidate_os);

    let canonical = match fs::canonicalize(&candidate) {
        Ok(path) => path,
        Err(err) if err.kind() == ErrorKind::PermissionDenied => return Err(StatusCode::FORBIDDEN),
        Err(_) => return Ok(None),
    };

    if !canonical.starts_with(root) {
        return Err(StatusCode::FORBIDDEN);
    }
    if !canonical.is_file() {
        return Ok(None);
    }
    let meta = fs::metadata(&canonical).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Some((canonical, meta)))
}

fn resolve_regular_file_inside_root(
    root: &Path,
    relative_path: &str,
) -> Result<Option<(PathBuf, fs::Metadata)>, StatusCode> {
    let mut candidate = root.to_path_buf();
    for segment in relative_path.split('/') {
        candidate.push(segment);
    }

    let canonical = match fs::canonicalize(&candidate) {
        Ok(path) => path,
        Err(err) if err.kind() == ErrorKind::PermissionDenied => return Err(StatusCode::FORBIDDEN),
        Err(_) => return Ok(None),
    };

    if !canonical.starts_with(root) {
        return Err(StatusCode::FORBIDDEN);
    }
    if !canonical.is_file() {
        return Ok(None);
    }

    let meta = fs::metadata(&canonical).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Some((canonical, meta)))
}

fn build_outcome_response(outcome: ResolvedAssetOutcome) -> Response {
    match outcome {
        ResolvedAssetOutcome::NotModified {
            served_path,
            etag,
            vary_encoding,
        } => {
            let mut response = Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .header(CACHE_CONTROL, cache_control_for_path(&served_path))
                .header(X_CONTENT_TYPE_OPTIONS, NOSNIFF);
            if let Ok(value) = HeaderValue::from_str(&etag) {
                response = response.header(ETAG, value);
            }
            if vary_encoding {
                response = response.header(VARY, VARY_ACCEPT_ENCODING);
            }
            response
                .body(Body::empty())
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        ResolvedAssetOutcome::Head {
            served_path,
            content_length,
            content_encoding,
            etag,
            vary_encoding,
        } => build_ok_response(
            &served_path,
            content_length,
            Body::empty(),
            content_encoding,
            &etag,
            vary_encoding,
        ),
        ResolvedAssetOutcome::Asset {
            served_path,
            bytes,
            content_encoding,
            etag,
            vary_encoding,
        } => build_ok_response(
            &served_path,
            bytes.len(),
            bytes.into_body(),
            content_encoding,
            &etag,
            vary_encoding,
        ),
    }
}

fn build_ok_response(
    served_path: &str,
    content_length: usize,
    body: Body,
    content_encoding: Option<&'static str>,
    etag: &str,
    vary_encoding: bool,
) -> Response {
    let content_type = HeaderValue::from_static(content_type_for_path(served_path));
    let cache_control = cache_control_for_path(served_path);

    let mut response = Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, content_type)
        .header(CACHE_CONTROL, cache_control)
        .header(X_CONTENT_TYPE_OPTIONS, NOSNIFF)
        .header("x-frame-options", "DENY")
        .header("referrer-policy", "no-referrer");

    if let Some(encoding) = content_encoding {
        response = response.header(CONTENT_ENCODING, HeaderValue::from_static(encoding));
    }
    if vary_encoding {
        response = response.header(VARY, VARY_ACCEPT_ENCODING);
    }
    if let Ok(etag_header) = HeaderValue::from_str(etag) {
        response = response.header(ETAG, etag_header);
    }
    if let Ok(length) = HeaderValue::from_str(&content_length.to_string()) {
        response = response.header(CONTENT_LENGTH, length);
    }

    response
        .body(body)
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

pub(super) fn accepts_encoding(headers: &HeaderMap, target: &str) -> bool {
    let mut explicit_q: Option<f32> = None;
    let mut wildcard_q: Option<f32> = None;

    for header in headers.get_all(ACCEPT_ENCODING) {
        let Ok(raw) = header.to_str() else {
            continue;
        };
        for item in raw.split(',') {
            let trimmed = item.trim();
            if trimmed.is_empty() {
                continue;
            }
            let mut parts = trimmed.split(';');
            let coding = parts.next().unwrap_or("").trim();
            if coding.is_empty() {
                continue;
            }

            let mut q_value: f32 = 1.0;
            let mut valid_q = true;
            for param in parts {
                let param = param.trim();
                if let Some((key, val)) = param.split_once('=') {
                    if key.trim().eq_ignore_ascii_case("q") {
                        match val.trim().parse::<f32>() {
                            Ok(parsed) if (0.0..=1.0).contains(&parsed) => {
                                q_value = parsed;
                            }
                            _ => {
                                valid_q = false;
                            }
                        }
                    }
                }
            }
            if !valid_q {
                continue;
            }

            if coding.eq_ignore_ascii_case(target) {
                explicit_q = Some(q_value);
            } else if coding == "*" {
                wildcard_q = Some(q_value);
            }
        }
    }

    if let Some(q) = explicit_q {
        q > 0.0
    } else if let Some(q) = wildcard_q {
        q > 0.0
    } else {
        false
    }
}

#[cfg_attr(not(feature = "embedded-ui"), allow(dead_code))]
pub(super) fn if_none_match_matches(headers: &HeaderMap, etag: &str) -> bool {
    let values: Vec<&str> = headers
        .get_all(IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect();
    if_none_match_list_matches(&values, etag)
}

fn if_none_match_list_matches<S: AsRef<str>>(values: &[S], etag: &str) -> bool {
    let target = strip_weak_prefix(etag.trim());
    for raw in values {
        for candidate in raw.as_ref().split(',') {
            let trimmed = candidate.trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed == "*" || strip_weak_prefix(trimmed) == target {
                return true;
            }
        }
    }
    false
}

fn strip_weak_prefix(tag: &str) -> &str {
    tag.strip_prefix("W/")
        .or_else(|| tag.strip_prefix("w/"))
        .unwrap_or(tag)
}

fn normalize_request_path(raw_path: &str) -> Result<String, StatusCode> {
    let trimmed = raw_path.trim_start_matches('/');
    if trimmed.is_empty() {
        return Ok("index.html".to_string());
    }

    let mut segments = Vec::new();
    for raw_segment in trimmed.split('/') {
        if raw_segment.is_empty() {
            continue;
        }
        let decoded = percent_decode(raw_segment).ok_or(StatusCode::BAD_REQUEST)?;
        if decoded.is_empty()
            || decoded == "."
            || decoded == ".."
            || decoded.contains('/')
            || decoded.contains('\\')
            || decoded.contains('\0')
        {
            return Err(StatusCode::BAD_REQUEST);
        }
        let mut components = Path::new(&decoded).components();
        match (components.next(), components.next()) {
            (Some(Component::Normal(_)), None) => segments.push(decoded),
            _ => return Err(StatusCode::BAD_REQUEST),
        }
    }

    if segments.is_empty() {
        Ok("index.html".to_string())
    } else {
        Ok(segments.join("/"))
    }
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return None;
            }
            let high = hex_digit(bytes[index + 1])?;
            let low = hex_digit(bytes[index + 2])?;
            output.push((high << 4) | low);
            index += 3;
        } else {
            output.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(output).ok()
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn is_asset_like_path(relative_path: &str) -> bool {
    if relative_path == "assets" || relative_path.starts_with("assets/") {
        return true;
    }
    let Some(ext) = Path::new(relative_path)
        .extension()
        .and_then(|value| value.to_str())
    else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "js" | "mjs"
            | "css"
            | "map"
            | "svg"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "ico"
            | "woff"
            | "woff2"
            | "ttf"
            | "otf"
            | "json"
            | "txt"
            | "xml"
            | "wasm"
            | "gz"
            | "br"
    )
}

fn cache_control_for_path(relative_path: &str) -> HeaderValue {
    if relative_path == "index.html" {
        CACHE_NO_CACHE
    } else if relative_path.starts_with("assets/") {
        CACHE_IMMUTABLE
    } else {
        CACHE_STATIC
    }
}

fn content_type_for_path(relative_path: &str) -> &'static str {
    let Some(ext) = Path::new(relative_path)
        .extension()
        .and_then(|value| value.to_str())
    else {
        return "application/octet-stream";
    };
    match ext.to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "txt" => "text/plain; charset=utf-8",
        "xml" => "application/xml; charset=utf-8",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_valid_paths_and_rejects_traversal() {
        assert_eq!(normalize_request_path("/").unwrap(), "index.html");
        assert_eq!(normalize_request_path("").unwrap(), "index.html");
        assert_eq!(
            normalize_request_path("/assets/index-abc.js").unwrap(),
            "assets/index-abc.js"
        );
        assert_eq!(
            normalize_request_path("/settings/controls/").unwrap(),
            "settings/controls"
        );
        assert_eq!(
            normalize_request_path("/../Cargo.toml").unwrap_err(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            normalize_request_path("/%2e%2e/Cargo.toml").unwrap_err(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            normalize_request_path("/assets/foo%5cbar.js").unwrap_err(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            normalize_request_path("/assets/foo%2fbar.js").unwrap_err(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            normalize_request_path("/assets/foo%00.js").unwrap_err(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            normalize_request_path("/assets/%ZZ").unwrap_err(),
            StatusCode::BAD_REQUEST
        );
    }

    #[test]
    fn distinguishes_static_assets_from_spa_routes() {
        assert!(is_asset_like_path("assets/app-123.js"));
        assert!(is_asset_like_path("assets"));
        assert!(is_asset_like_path("favicon.ico"));
        assert!(is_asset_like_path("openapc-logo.svg"));
        assert!(is_asset_like_path("assets/app-123.js.gz"));
        assert!(is_asset_like_path("assets/app-123.js.br"));
        assert!(!is_asset_like_path("index.html"));
        assert!(!is_asset_like_path("controls"));
        assert!(!is_asset_like_path("settings/controls"));
    }

    #[test]
    fn maps_expected_content_types_and_cache_headers() {
        assert_eq!(
            content_type_for_path("index.html"),
            "text/html; charset=utf-8"
        );
        assert_eq!(
            content_type_for_path("assets/app.js"),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(
            content_type_for_path("assets/app.css"),
            "text/css; charset=utf-8"
        );
        assert_eq!(content_type_for_path("openapc-logo.svg"), "image/svg+xml");
        assert_eq!(cache_control_for_path("index.html"), CACHE_NO_CACHE);
        assert_eq!(cache_control_for_path("assets/app.js"), CACHE_IMMUTABLE);
        assert_eq!(cache_control_for_path("openapc-logo.svg"), CACHE_STATIC);
    }

    #[test]
    fn negotiates_accept_encoding_with_quality_and_wildcards() {
        let mut headers = HeaderMap::new();
        assert!(!accepts_encoding(&headers, "gzip"));

        headers.insert(
            ACCEPT_ENCODING,
            HeaderValue::from_static("gzip, deflate, br"),
        );
        assert!(accepts_encoding(&headers, "gzip"));
        assert!(accepts_encoding(&headers, "br"));

        headers.insert(
            ACCEPT_ENCODING,
            HeaderValue::from_static("br;q=0.8, gzip;q=0"),
        );
        assert!(!accepts_encoding(&headers, "gzip"));
        assert!(accepts_encoding(&headers, "br"));

        headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("*;q=0.5"));
        assert!(accepts_encoding(&headers, "gzip"));

        headers.insert(
            ACCEPT_ENCODING,
            HeaderValue::from_static("*;q=0.5, gzip;q=0"),
        );
        assert!(!accepts_encoding(&headers, "gzip"));
        assert!(accepts_encoding(&headers, "br"));
    }

    #[test]
    fn matches_if_none_match_weak_lists_and_wildcard() {
        let mut headers = HeaderMap::new();
        assert!(!if_none_match_matches(&headers, "\"abc\""));

        headers.insert(
            IF_NONE_MATCH,
            HeaderValue::from_static("\"xyz\", W/\"abc\""),
        );
        assert!(if_none_match_matches(&headers, "\"abc\""));
        assert!(!if_none_match_matches(&headers, "\"def\""));

        headers.insert(IF_NONE_MATCH, HeaderValue::from_static("*"));
        assert!(if_none_match_matches(&headers, "\"def\""));
    }
}
