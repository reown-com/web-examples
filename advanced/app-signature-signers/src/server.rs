//! The HTTP API the app's frontend calls from the WalletConnect SDK's `appSignature` callback.
//!
//! `POST /v1/app-signature` with `{ "requestJson": "<the exact JSON-RPC text>", "cnx": "<opt>" }`
//! - `200 { "appSignature": "<JWT>", "approved": { kind, summary, simulation? } }`
//! - `403 { "error": "refused", "code": "...", "reason": "..." }`: the frontend must not send the
//!   request (the SDK fails it with `app_signature_failed`)
//! - `400` malformed body, `413` too large, `429` rate limited
//!
//! `GET /.well-known/wc-domain-verify.json`: the public document to publish on the app's domain.
//! `GET /healthz`.
//!
//! Protections: CORS restricted to `ALLOWED_ORIGINS`; the `Origin` host picks `iss` and must be
//! one of `APP_DOMAINS`; a body limit; a per-IP rate limit; a request id on every response and
//! log line; a timeout.

use {
    crate::{
        engine::{Approved, Engine},
        jwt::{self, Claims, PublicJwk},
        policy::codes,
        signer::{self, KeySigner},
    },
    axum::{
        Json, Router,
        extract::{ConnectInfo, DefaultBodyLimit, State},
        http::{HeaderMap, HeaderName, HeaderValue, Method, Request, StatusCode, header},
        middleware::{self, Next},
        response::{IntoResponse, Response},
        routing::{get, post},
    },
    governor::{DefaultKeyedRateLimiter, Quota, RateLimiter},
    serde::{Deserialize, Serialize},
    std::{
        net::{IpAddr, SocketAddr},
        num::NonZeroU32,
        sync::{
            Arc,
            atomic::{AtomicU64, Ordering},
        },
        time::{Duration, SystemTime, UNIX_EPOCH},
    },
    tower::ServiceBuilder,
    tower_http::{
        cors::{AllowOrigin, CorsLayer},
        request_id::{MakeRequestId, PropagateRequestIdLayer, RequestId, SetRequestIdLayer},
        timeout::TimeoutLayer,
        trace::TraceLayer,
    },
};

/// Largest accepted body. Typed data for an order is a few KiB; a batch of calls a few more.
pub const MAX_BODY_BYTES: usize = 128 * 1024;

const REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");

pub struct AppState {
    pub engine: Engine,
    pub signer: Arc<dyn KeySigner>,
    pub domains: Vec<String>,
    pub allow_missing_origin: bool,
    pub allowed_organizations: Vec<String>,
    pub trust_x_forwarded_for: bool,
    pub limiter: DefaultKeyedRateLimiter<IpAddr>,
    /// Clock override for tests; the system clock otherwise.
    pub now: Option<u64>,
}

impl AppState {
    pub fn limiter(per_minute: u32) -> DefaultKeyedRateLimiter<IpAddr> {
        RateLimiter::keyed(Quota::per_minute(
            NonZeroU32::new(per_minute.max(1)).expect("non-zero"),
        ))
    }

    fn now(&self) -> u64 {
        self.now.unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("after 1970")
                .as_secs()
        })
    }
}

pub fn router(state: Arc<AppState>, allowed_origins: &[String]) -> Router {
    let origins: Vec<HeaderValue> = allowed_origins
        .iter()
        .filter_map(|o| o.parse().ok())
        .collect();
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::list(origins))
        .allow_methods([Method::POST])
        .allow_headers([header::CONTENT_TYPE])
        .expose_headers([REQUEST_ID])
        .max_age(Duration::from_secs(600));
    let api = Router::new()
        .route("/v1/app-signature", post(sign))
        .layer(cors)
        .layer(middleware::from_fn_with_state(state.clone(), rate_limit));
    Router::new()
        .merge(api)
        .route("/.well-known/wc-domain-verify.json", get(domain_document))
        .route("/healthz", get(|| async { "ok" }))
        .layer(
            ServiceBuilder::new()
                .layer(SetRequestIdLayer::new(REQUEST_ID, Ids::default()))
                .layer(TraceLayer::new_for_http().make_span_with(|req: &Request<_>| {
                    let id = req.headers().get(REQUEST_ID).and_then(|v| v.to_str().ok()).unwrap_or("-");
                    tracing::info_span!("request", id, method = %req.method(), path = req.uri().path())
                }))
                .layer(PropagateRequestIdLayer::new(REQUEST_ID))
                .layer(TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, Duration::from_secs(30)))
                .layer(DefaultBodyLimit::max(MAX_BODY_BYTES)),
        )
        .with_state(state)
}

/// Request ids: a process-random prefix and a counter.
#[derive(Clone, Default)]
struct Ids(Arc<AtomicU64>);

impl MakeRequestId for Ids {
    fn make_request_id<B>(&mut self, _: &Request<B>) -> Option<RequestId> {
        static PREFIX: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        let prefix = PREFIX.get_or_init(|| {
            let mut b = [0u8; 4];
            getrandom(&mut b);
            alloy::hex::encode(b)
        });
        let n = self.0.fetch_add(1, Ordering::Relaxed);
        HeaderValue::from_str(&format!("{prefix}-{n}"))
            .ok()
            .map(RequestId::new)
    }
}

fn getrandom(buf: &mut [u8]) {
    use p384::elliptic_curve::rand_core::{OsRng, RngCore};
    OsRng.fill_bytes(buf);
}

async fn rate_limit(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request<axum::body::Body>,
    next: Next,
) -> Response {
    let ip = if state.trust_x_forwarded_for {
        req.headers()
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit(',').next())
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(peer.ip())
    } else {
        peer.ip()
    };
    if state.limiter.check_key(&ip).is_err() {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(ErrorBody::new("rate_limited", "too many requests")),
        )
            .into_response();
    }
    next.run(req).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SignRequest {
    pub request_json: String,
    #[serde(default)]
    pub cnx: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignResponse {
    pub app_signature: String,
    pub approved: Approved,
}

#[derive(Serialize)]
pub struct ErrorBody {
    pub error: &'static str,
    pub code: String,
    pub reason: String,
}

impl ErrorBody {
    fn new(code: &str, reason: impl Into<String>) -> Self {
        Self {
            error: "refused",
            code: code.into(),
            reason: reason.into(),
        }
    }
}

fn refuse(status: StatusCode, code: &str, reason: impl Into<String>) -> Response {
    (status, Json(ErrorBody::new(code, reason))).into_response()
}

async fn sign(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let Ok(body) = serde_json::from_slice::<SignRequest>(&body) else {
        return refuse(
            StatusCode::BAD_REQUEST,
            codes::MALFORMED,
            "expected { requestJson, cnx? }",
        );
    };
    if body
        .cnx
        .as_deref()
        .is_some_and(|c| c.is_empty() || c.len() > 256)
    {
        return refuse(
            StatusCode::BAD_REQUEST,
            codes::MALFORMED,
            "cnx must be a non-empty string",
        );
    }
    let iss = match issuer(&state, &headers) {
        Ok(iss) => iss,
        Err(reason) => return refuse(StatusCode::FORBIDDEN, "origin_not_allowed", reason),
    };
    let now = state.now();
    let approved = match state.engine.decide(&body.request_json, &iss, now).await {
        Ok(a) => a,
        Err(r) => {
            tracing::info!(code = r.code, reason = %r.reason, "refused");
            let status = if r.code == codes::MALFORMED {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::FORBIDDEN
            };
            return refuse(status, r.code, r.reason);
        }
    };
    let claims = Claims::new(&iss, &body.request_json, body.cnx, now);
    match signer::sign_jwt(state.signer.as_ref(), &claims).await {
        Ok(app_signature) => {
            tracing::info!(kind = approved.kind, summary = ?approved.summary, sub = %claims.sub, "signed");
            (
                StatusCode::OK,
                Json(SignResponse {
                    app_signature,
                    approved,
                }),
            )
                .into_response()
        }
        Err(e) => {
            tracing::error!(error = %e, "signing failed");
            refuse(
                StatusCode::SERVICE_UNAVAILABLE,
                "signer_unavailable",
                "the signing key is unavailable",
            )
        }
    }
}

/// `iss`: the `Origin` host, which must be one of the domains the key is published for. The
/// Relay also requires the browser's `Origin` host to equal `iss`.
fn issuer(state: &AppState, headers: &HeaderMap) -> Result<String, String> {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return if state.allow_missing_origin {
            Ok(state.domains[0].clone())
        } else {
            Err("requests without an Origin aren't signed".into())
        };
    };
    let origin = origin
        .to_str()
        .map_err(|_| "unreadable Origin".to_string())?;
    let host = url::Url::parse(origin)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .ok_or_else(|| format!("Origin {origin} isn't a URL"))?;
    if state.domains.contains(&host) {
        Ok(host)
    } else {
        Err(format!(
            "{host} isn't one of the domains this key is published for"
        ))
    }
}

async fn domain_document(State(state): State<Arc<AppState>>) -> Response {
    let keys: Vec<PublicJwk> = vec![state.signer.public_jwk().clone()];
    let doc = jwt::domain_document(&state.allowed_organizations, &keys);
    ([(header::CACHE_CONTROL, "public, max-age=300")], Json(doc)).into_response()
}
