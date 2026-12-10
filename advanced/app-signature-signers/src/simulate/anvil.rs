//! Simulation on a local anvil fork, one per chain, spawned on first use from `RPC_URL_<chain>`.
//!
//! Per request, under the chain's lock:
//! 1. refresh the fork to the latest block if it's older than `max_age` (unless pinned);
//! 2. `evm_snapshot`;
//! 3. impersonate the user and send each call with a zero gas price (so native deltas are only
//!    what the calls move, not gas), each mined in its own block;
//! 4. trace each with geth's `callTracer` (`withLog: true`), stop at the first revert;
//! 5. `evm_revert` to the snapshot.
//!
//! One fork serves one request at a time. For more throughput run several signer replicas, or
//! use the Tenderly backend.

use {
    super::{Frame, SimulationResult, Simulator, extract::extract},
    crate::{chains, request::Call},
    alloy::{
        node_bindings::{Anvil, AnvilInstance},
        primitives::{Address, B256},
        providers::{Provider, ProviderBuilder, RootProvider},
    },
    async_trait::async_trait,
    serde_json::{Value, json},
    std::{
        collections::HashMap,
        sync::Arc,
        time::{Duration, Instant},
    },
    tokio::sync::Mutex,
};

pub struct AnvilSimulator {
    /// Upstream RPC per chain.
    upstream: HashMap<u64, String>,
    /// Refresh the fork when it's older than this.
    max_age: Duration,
    /// Fork at this block instead of the latest, and never refresh (fork tests).
    pinned_block: Option<u64>,
    forks: Mutex<HashMap<u64, Arc<Mutex<Fork>>>>,
}

struct Fork {
    // Keeps the anvil process alive.
    _anvil: AnvilInstance,
    provider: RootProvider,
    upstream: String,
    forked_at: Instant,
    /// Timestamp of the forked block, when pinned: simulated blocks follow it, so deadlines are
    /// evaluated at the fork's time and not today's.
    pinned_timestamp: Option<u64>,
}

impl AnvilSimulator {
    pub fn new(upstream: HashMap<u64, String>) -> Self {
        Self {
            upstream,
            max_age: Duration::from_secs(12),
            pinned_block: None,
            forks: Mutex::default(),
        }
    }

    /// Reads `RPC_URL_<chain>` for each of `chains`; chains without one can't be simulated.
    pub fn from_env(chains: &[u64]) -> Self {
        let upstream = chains
            .iter()
            .filter_map(|c| std::env::var(chains::rpc_env(*c)).ok().map(|url| (*c, url)))
            .collect();
        Self::new(upstream)
    }

    /// Forks at a fixed block (for replaying historical transactions in tests).
    pub fn pinned(chain_id: u64, upstream: String, block: u64) -> Self {
        Self {
            pinned_block: Some(block),
            ..Self::new(HashMap::from([(chain_id, upstream)]))
        }
    }

    async fn fork(&self, chain_id: u64) -> anyhow::Result<Arc<Mutex<Fork>>> {
        let mut forks = self.forks.lock().await;
        if let Some(f) = forks.get(&chain_id) {
            return Ok(f.clone());
        }
        let upstream = self
            .upstream
            .get(&chain_id)
            .ok_or_else(|| anyhow::anyhow!("no {} for simulation", chains::rpc_env(chain_id)))?
            .clone();
        let mut anvil = Anvil::new()
            .fork(upstream.clone())
            .chain_id(chain_id)
            .args(["--block-base-fee-per-gas", "0", "--no-storage-caching"]);
        if let Some(block) = self.pinned_block {
            anvil = anvil.fork_block_number(block);
        }
        let anvil = anvil.try_spawn()?;
        let provider = ProviderBuilder::new()
            .disable_recommended_fillers()
            .connect_http(anvil.endpoint_url())
            .root()
            .clone();
        let pinned_timestamp = match self.pinned_block {
            Some(block) => {
                let b: Value = provider
                    .raw_request(
                        "eth_getBlockByNumber".into(),
                        (format!("0x{block:x}"), false),
                    )
                    .await?;
                Some(u64::from_str_radix(
                    b["timestamp"]
                        .as_str()
                        .unwrap_or("0x0")
                        .trim_start_matches("0x"),
                    16,
                )?)
            }
            None => None,
        };
        let fork = Arc::new(Mutex::new(Fork {
            _anvil: anvil,
            provider,
            upstream,
            forked_at: Instant::now(),
            pinned_timestamp,
        }));
        forks.insert(chain_id, fork.clone());
        Ok(fork)
    }
}

#[async_trait]
impl Simulator for AnvilSimulator {
    async fn simulate(
        &self,
        chain_id: u64,
        from: Address,
        calls: &[Call],
    ) -> anyhow::Result<SimulationResult> {
        let fork = self.fork(chain_id).await?;
        let mut fork = fork.lock().await;
        if self.pinned_block.is_none() && fork.forked_at.elapsed() > self.max_age {
            let reset = json!([{ "forking": { "jsonRpcUrl": fork.upstream } }]);
            fork.provider
                .raw_request::<_, Value>("anvil_reset".into(), reset)
                .await?;
            fork.forked_at = Instant::now();
        }
        let p = &fork.provider;
        let snapshot: Value = p.raw_request("evm_snapshot".into(), ()).await?;
        let result = run(
            p,
            fork.pinned_timestamp,
            from,
            calls,
            chains::wrapped_native(chain_id),
        )
        .await;
        // Always restore, even after an error, so the next request starts clean.
        let _: Value = p
            .raw_request("anvil_stopImpersonatingAccount".into(), (from,))
            .await?;
        let _: Value = p.raw_request("evm_revert".into(), (snapshot,)).await?;
        result
    }
}

async fn run(
    p: &RootProvider,
    pinned_timestamp: Option<u64>,
    from: Address,
    calls: &[Call],
    wrapped_native: Option<Address>,
) -> anyhow::Result<SimulationResult> {
    let _: Value = p
        .raw_request("anvil_impersonateAccount".into(), (from,))
        .await?;
    let mut frames = Vec::new();
    let mut failure = None;
    for (i, call) in calls.iter().enumerate() {
        let _: Value = p
            .raw_request("anvil_setNextBlockBaseFeePerGas".into(), ("0x0",))
            .await?;
        if let Some(ts) = pinned_timestamp {
            let _: Value = p
                .raw_request(
                    "evm_setNextBlockTimestamp".into(),
                    (ts + 12 * (i as u64 + 1),),
                )
                .await?;
        }
        let tx = json!({
            "from": from,
            "to": call.to,
            "data": call.data,
            "value": format!("0x{:x}", call.value),
            "gasPrice": "0x0",
        });
        let hash: B256 = match p.raw_request("eth_sendTransaction".into(), (tx,)).await {
            Ok(h) => h,
            // anvil estimates gas when none is given; a revert shows up here.
            Err(e) => {
                failure = Some(format!("call {i} reverted: {e}"));
                break;
            }
        };
        let receipt: Value = p
            .raw_request("eth_getTransactionReceipt".into(), (hash,))
            .await?;
        let trace: Frame = p
            .raw_request(
                "debug_traceTransaction".into(),
                (
                    hash,
                    json!({ "tracer": "callTracer", "tracerConfig": { "withLog": true } }),
                ),
            )
            .await?;
        let reverted = receipt["status"].as_str() == Some("0x0") || trace.error.is_some();
        if reverted {
            failure = Some(format!(
                "call {i} reverted: {}",
                trace
                    .revert_reason
                    .clone()
                    .or(trace.error.clone())
                    .unwrap_or_default()
            ));
            break;
        }
        frames.push(trace);
    }
    let mut result = extract(&frames, wrapped_native);
    result.success = failure.is_none();
    result.revert_reason = failure;
    Ok(result)
}
