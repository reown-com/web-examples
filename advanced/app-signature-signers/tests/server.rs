//! The HTTP service end to end, offline: a local key, a canned simulation, and the Uniswap
//! policy. Checks the JWT is exactly what the Relay and wallets verify.

use {
    alloy::primitives::{Address, I256, U256, address},
    app_signature_signers::{
        apps::uniswap,
        engine::Engine,
        filters::blocklist::Blocklist,
        jwt::{Claims, Header, sub_of},
        request::Call,
        server::{self, AppState},
        signer::{KeySigner, LocalSigner, verify},
        simulate::{Asset, SimulationResult, Simulator},
    },
    async_trait::async_trait,
    axum::{
        body::Body,
        extract::connect_info::MockConnectInfo,
        http::{Request, StatusCode},
    },
    base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD},
    http_body_util::BodyExt,
    serde_json::{Value, json},
    std::{collections::BTreeMap, net::SocketAddr, sync::Arc},
    tower::ServiceExt,
};

const NOW: u64 = 1_800_000_000;
const USER: Address = address!("1111111111111111111111111111111111111111");
const USDC: Address = address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48");

/// A WETH withdraw: the user gives up WETH and receives ETH from the WETH contract.
struct Canned;

#[async_trait]
impl Simulator for Canned {
    async fn simulate(
        &self,
        _: u64,
        from: Address,
        calls: &[Call],
    ) -> anyhow::Result<SimulationResult> {
        let weth = calls[0].to;
        let mut deltas: BTreeMap<Address, BTreeMap<Asset, I256>> = BTreeMap::new();
        deltas
            .entry(from)
            .or_default()
            .insert(Asset::Erc20 { token: weth }, I256::try_from(-5).unwrap());
        deltas
            .entry(from)
            .or_default()
            .insert(Asset::Native, I256::try_from(5).unwrap());
        deltas
            .entry(weth)
            .or_default()
            .insert(Asset::Native, I256::try_from(-5).unwrap());
        Ok(SimulationResult {
            success: true,
            deltas,
            ..Default::default()
        })
    }
}

fn app(rate: u32) -> (axum::Router, Arc<LocalSigner>) {
    let signer = Arc::new(LocalSigner::from_secret_bytes(&[3u8; 48]).unwrap());
    let state = Arc::new(AppState {
        engine: Engine {
            policy: uniswap::policy().unwrap(),
            simulator: Some(Arc::new(Canned)),
            blocklist: Blocklist::default(),
            sign_connections: true,
        },
        signer: signer.clone(),
        domains: vec!["app.uniswap.org".into()],
        allow_missing_origin: false,
        allowed_organizations: vec![],
        trust_x_forwarded_for: false,
        limiter: AppState::limiter(rate),
        now: Some(NOW),
    });
    let router = server::router(state, &["https://app.uniswap.org".into()])
        .layer(MockConnectInfo(SocketAddr::from(([127, 0, 0, 1], 1234))));
    (router, signer)
}

fn unwrap_request() -> String {
    // WETH.withdraw(5)
    let data = format!("0x2e1a7d4d{:064x}", 5);
    json!({"id":1,"jsonrpc":"2.0","method":"wc_sessionRequest","params":{"chainId":"eip155:1","request":{"method":"eth_sendTransaction","params":[{"from":USER,"to":"0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2","data":data}]}}}).to_string()
}

async fn post(
    app: &axum::Router,
    origin: Option<&str>,
    body: Value,
) -> (StatusCode, Value, Option<String>) {
    let mut req = Request::post("/v1/app-signature").header("content-type", "application/json");
    if let Some(o) = origin {
        req = req.header("origin", o);
    }
    let res = app
        .clone()
        .oneshot(req.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let id = res
        .headers()
        .get("x-request-id")
        .map(|v| v.to_str().unwrap().to_owned());
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        id,
    )
}

#[tokio::test]
async fn signs_an_allowed_request_with_the_exact_format() {
    let (app, signer) = app(100);
    let request_json = unwrap_request();
    let (status, body, id) = post(
        &app,
        Some("https://app.uniswap.org"),
        json!({"requestJson": request_json, "cnx": "abc"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(id.is_some(), "every response carries a request id");
    let jwt = body["appSignature"]
        .as_str()
        .unwrap_or_else(|| panic!("{body}"));
    let parts: Vec<&str> = jwt.split('.').collect();
    let header: Header =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[0]).unwrap()).unwrap();
    let claims: Claims =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
    assert_eq!(header.alg, "ES384");
    assert_eq!(header.kid, signer.public_jwk().kid);
    assert_eq!(claims.iss, "app.uniswap.org");
    assert_eq!(claims.sub, sub_of(&request_json));
    assert_eq!(claims.cnx.as_deref(), Some("abc"));
    assert_eq!(claims.exp, NOW + 120);
    let sig: [u8; 96] = URL_SAFE_NO_PAD
        .decode(parts[2])
        .unwrap()
        .try_into()
        .unwrap();
    verify(
        signer.public_jwk(),
        format!("{}.{}", parts[0], parts[1]).as_bytes(),
        &sig,
    )
    .unwrap();
}

#[tokio::test]
async fn refuses_with_a_reason() {
    let (app, _) = app(100);
    // An unlimited approval to a stranger.
    let data = format!(
        "0x095ea7b3{:0>64}{}",
        "5555555555555555555555555555555555555555",
        "f".repeat(64)
    );
    let request_json = json!({"id":1,"jsonrpc":"2.0","method":"wc_sessionRequest","params":{"chainId":"eip155:1","request":{"method":"eth_sendTransaction","params":[{"from":USER,"to":USDC,"data":data}]}}}).to_string();
    let (status, body, _) = post(
        &app,
        Some("https://app.uniswap.org"),
        json!({"requestJson": request_json}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["code"], "approval_not_allowed");
}

#[tokio::test]
async fn refuses_other_origins_and_missing_origins() {
    let (app, _) = app(100);
    let body = json!({"requestJson": unwrap_request()});
    let (status, _, _) = post(&app, Some("https://evil.example"), body.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = post(&app, None, body).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn malformed_bodies_are_400_and_large_ones_413() {
    let (app, _) = app(100);
    let (status, _, _) = post(&app, Some("https://app.uniswap.org"), json!({"nope": 1})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _, _) = post(
        &app,
        Some("https://app.uniswap.org"),
        json!({"requestJson": "x".repeat(server::MAX_BODY_BYTES)}),
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn rate_limits_per_ip() {
    let (app, _) = app(2);
    let body = json!({"requestJson": unwrap_request()});
    for _ in 0..2 {
        assert_eq!(
            post(&app, Some("https://app.uniswap.org"), body.clone())
                .await
                .0,
            StatusCode::OK
        );
    }
    assert_eq!(
        post(&app, Some("https://app.uniswap.org"), body).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn cors_allows_only_the_app_origin() {
    let (app, _) = app(100);
    let preflight = |origin: &str| {
        Request::builder()
            .method("OPTIONS")
            .uri("/v1/app-signature")
            .header("origin", origin)
            .header("access-control-request-method", "POST")
            .header("access-control-request-headers", "content-type")
            .body(Body::empty())
            .unwrap()
    };
    let ok = app
        .clone()
        .oneshot(preflight("https://app.uniswap.org"))
        .await
        .unwrap();
    assert_eq!(
        ok.headers().get("access-control-allow-origin").unwrap(),
        "https://app.uniswap.org"
    );
    let bad = app
        .clone()
        .oneshot(preflight("https://evil.example"))
        .await
        .unwrap();
    assert!(bad.headers().get("access-control-allow-origin").is_none());
}

#[tokio::test]
async fn serves_the_domain_document() {
    let (app, signer) = app(100);
    let res = app
        .oneshot(
            Request::get("/.well-known/wc-domain-verify.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let doc: Value =
        serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(doc["keys"][0]["kid"], signer.public_jwk().kid);
    assert_eq!(doc["keys"][0]["crv"], "P-384");
    assert!(doc["keys"][0].get("d").is_none(), "never the private key");
    let _ = U256::ZERO;
}
