//! Rocket Pool: liquid staking with rETH.
//!
//! What stake.rocketpool.net asks a wallet for, and how each is checked:
//!
//! | Request | Rules |
//! |---|---|
//! | RocketDepositPool `deposit()` (stake ETH, mint rETH at the protocol rate) | the current deposit pool only; ETH capped by `value`; you must receive rETH |
//! | rETH `burn(amount)` (unstake at the protocol rate, while the network holds collateral) | no value; rETH capped by `amount`; you must receive ETH |
//! | RocketSwapRouter `swapTo(uniswapPortion, balancerPortion, minOut, idealOut)` (stake through the deposit pool and/or the rETH/WETH pools) | ETH capped by `value`; a non-zero `minOut`, and you receive at least `minOut` rETH |
//! | RocketSwapRouter `swapFrom(…, tokensIn)` (unstake through the pools and/or a burn) | no value; rETH capped by `tokensIn`; a non-zero `minOut`, and you receive at least `minOut` ETH |
//! | rETH `approve` / `increaseAllowance` | spender is the swap router only |
//!
//! Everything else is refused: typed data (the staking frontend asks for none), `personal_sign`,
//! RPL and every node-operator contract (node operators use the Smartnode CLI, not this
//! frontend; see `guarantees/rocketpool.md`).
//!
//! Every transaction is simulated. Configuration: none.

pub mod addresses;

use {
    crate::{
        filters::{self, flows, tokens},
        policy::{AppPolicy, Inspection, Rejection, Verdict, codes},
        request::{Action, Call, Request},
        simulate::{Asset, SimulationResult},
    },
    alloy::{
        primitives::{I256, U256},
        sol,
        sol_types::SolCall,
    },
    std::{collections::BTreeSet, sync::Arc},
};

sol! {
    /// https://github.com/rocket-pool/rocketpool/blob/master/contracts/contract/deposit/RocketDepositPool.sol
    interface IRocketDepositPool {
        function deposit() external payable;
    }

    /// https://github.com/rocket-pool/rocketpool/blob/master/contracts/contract/token/RocketTokenRETH.sol
    interface IRocketTokenRETH {
        function burn(uint256 _rethAmount) external;
    }

    /// https://github.com/rocket-pool/rocketpool-router/blob/master/contracts/RocketSwapRouter.sol
    interface IRocketSwapRouter {
        function swapTo(uint256 _uniswapPortion, uint256 _balancerPortion, uint256 _minTokensOut, uint256 _idealTokensOut) external payable;
        function swapFrom(uint256 _uniswapPortion, uint256 _balancerPortion, uint256 _minTokensOut, uint256 _idealTokensOut, uint256 _tokensIn) external;
    }
}

/// Code for a swap without slippage protection.
pub const NO_MIN_OUT: &str = "rocketpool_no_min_out";
/// Code for a stake or unstake that doesn't pay the user.
pub const NOT_RECEIVED: &str = "rocketpool_not_received";

pub struct RocketPool;

pub fn policy() -> anyhow::Result<Arc<dyn AppPolicy>> {
    Ok(Arc::new(RocketPool))
}

fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

/// What the user must receive at least, summed over the bundle: `(rETH, ETH)`.
#[derive(Default)]
struct Minimums {
    reth: U256,
    eth: U256,
    /// Whether the deposit pool may assign ETH to node operators' validator contracts.
    deposits: bool,
}

/// Swaps must carry slippage protection, and a split the router can divide by.
fn check_swap(uniswap: U256, balancer: U256, min_out: U256) -> Verdict {
    if min_out.is_zero() {
        return Err(reject(
            NO_MIN_OUT,
            "a swap with no minimum output can be sandwiched for everything",
        ));
    }
    if uniswap.saturating_add(balancer).is_zero() {
        return Err(reject(
            codes::MALFORMED,
            "a swap with no Uniswap or Balancer portion",
        ));
    }
    Ok(())
}

impl RocketPool {
    fn inspect_call(&self, insp: &mut Inspection, min: &mut Minimums, call: &Call) -> Verdict {
        use addresses::*;
        let sel = call.selector();
        match call.to {
            DEPOSIT_POOL => {
                filters::selector(call, &[IRocketDepositPool::depositCall::SELECTOR])?;
                if call.data.len() != 4 {
                    return Err(reject(codes::MALFORMED, "deposit() takes no arguments"));
                }
                if call.value.is_zero() {
                    return Err(reject(codes::VALUE, "a deposit of 0 ETH"));
                }
                insp.expect.allow_outflow(Asset::Native, call.value);
                // Any rETH at all: the protocol rate and deposit fee are applied on-chain.
                min.reth = min.reth.saturating_add(U256::from(1));
                min.deposits = true;
                insp.note(format!("stake {} wei in the deposit pool", call.value));
                Ok(())
            }
            RETH if sel == Some(IRocketTokenRETH::burnCall::SELECTOR) => {
                filters::no_value(call)?;
                let c = IRocketTokenRETH::burnCall::abi_decode(&call.data)
                    .map_err(|e| reject(codes::MALFORMED, format!("burn: {e}")))?;
                if c._rethAmount.is_zero() {
                    return Err(reject(codes::VALUE, "a burn of 0 rETH"));
                }
                insp.expect
                    .allow_outflow(Asset::Erc20 { token: RETH }, c._rethAmount);
                min.eth = min.eth.saturating_add(U256::from(1));
                insp.note(format!("burn {} rETH for ETH", c._rethAmount));
                Ok(())
            }
            SWAP_ROUTER => {
                filters::selector(
                    call,
                    &[
                        IRocketSwapRouter::swapToCall::SELECTOR,
                        IRocketSwapRouter::swapFromCall::SELECTOR,
                    ],
                )?;
                if sel == Some(IRocketSwapRouter::swapToCall::SELECTOR) {
                    let c = IRocketSwapRouter::swapToCall::abi_decode(&call.data)
                        .map_err(|e| reject(codes::MALFORMED, format!("swapTo: {e}")))?;
                    check_swap(c._uniswapPortion, c._balancerPortion, c._minTokensOut)?;
                    if call.value.is_zero() {
                        return Err(reject(codes::VALUE, "a swap of 0 ETH"));
                    }
                    insp.expect.allow_outflow(Asset::Native, call.value);
                    min.reth = min.reth.saturating_add(c._minTokensOut);
                    min.deposits = true;
                    insp.note(format!(
                        "swap {} wei for at least {} rETH",
                        call.value, c._minTokensOut
                    ));
                } else {
                    filters::no_value(call)?;
                    let c = IRocketSwapRouter::swapFromCall::abi_decode(&call.data)
                        .map_err(|e| reject(codes::MALFORMED, format!("swapFrom: {e}")))?;
                    check_swap(c._uniswapPortion, c._balancerPortion, c._minTokensOut)?;
                    insp.expect
                        .allow_outflow(Asset::Erc20 { token: RETH }, c._tokensIn);
                    min.eth = min.eth.saturating_add(c._minTokensOut);
                    insp.note(format!(
                        "swap {} rETH for at least {} wei",
                        c._tokensIn, c._minTokensOut
                    ));
                }
                Ok(())
            }
            // The only approval the frontend asks for: rETH to the swap router, for `swapFrom`.
            RETH => match tokens::check_approval(call, &BTreeSet::from([SWAP_ROUTER]))? {
                Some(a) => {
                    insp.note(format!("approve rETH for {}", a.spender()));
                    Ok(())
                }
                None => Err(reject(
                    codes::SELECTOR,
                    "rETH calls other than burn and an approval to the swap router are refused",
                )),
            },
            other => Err(reject(
                codes::CONTRACT,
                format!("{other} isn't a Rocket Pool staking contract"),
            )),
        }
    }
}

impl AppPolicy for RocketPool {
    fn id(&self) -> &'static str {
        "rocketpool"
    }

    fn chains(&self) -> Vec<u64> {
        addresses::CHAINS.to_vec()
    }

    fn inspect(&self, req: &Request) -> Result<Inspection, Rejection> {
        filters::chain(req.chain_id, addresses::CHAINS)?;
        let Action::Transactions { calls } = &req.action else {
            return Err(reject(
                codes::TYPED_DATA,
                "Rocket Pool's staking frontend never asks for a signature, only transactions",
            ));
        };
        let mut insp = Inspection {
            simulate: true,
            ..Default::default()
        };
        insp.expect
            .counterparties
            .extend(addresses::counterparties());
        insp.expect.transit.extend(addresses::TRANSIT);
        // The router pulls rETH with `transferFrom`; some tokens emit `Approval` on that.
        insp.expect.spenders.insert(addresses::SWAP_ROUTER);
        let mut min = Minimums::default();
        for call in calls {
            self.inspect_call(&mut insp, &mut min, call)?;
        }
        insp.app_data = serde_json::json!({
            "min_reth": min.reth.to_string(),
            "min_eth": min.eth.to_string(),
            "deposits": min.deposits,
        });
        Ok(insp)
    }

    fn evaluate(&self, req: &Request, insp: &Inspection, sim: &SimulationResult) -> Verdict {
        let mut expect = insp.expect.clone();
        let read = |k: &str| {
            insp.app_data
                .get(k)
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse::<U256>().ok())
                .unwrap_or_default()
        };
        let (min_reth, min_eth) = (read("min_reth"), read("min_eth"));
        if insp.app_data.get("deposits").and_then(|v| v.as_bool()) == Some(true) {
            // A deposit may be assigned at once to validators waiting in the queue: the deposit
            // pool (or the vault on its behalf) sends ETH to their minipool / megapool contracts.
            // Those are chosen by the protocol's queue, not by the request, so ETH the deposit
            // pool or vault sends on is expected.
            for c in &sim.calls {
                if !c.value.is_zero()
                    && (c.from == addresses::DEPOSIT_POOL || c.from == addresses::VAULT)
                {
                    expect.counterparties.insert(c.to);
                }
            }
        }
        let got = |asset| {
            let d: I256 = sim.delta(req.account, asset);
            if d.is_positive() {
                d.unsigned_abs()
            } else {
                U256::ZERO
            }
        };
        if !sim.success {
            return flows::check(req.account, &expect, sim);
        }
        let reth = got(Asset::Erc20 {
            token: addresses::RETH,
        });
        if reth < min_reth {
            return Err(reject(
                NOT_RECEIVED,
                format!("you'd receive {reth} rETH, less than {min_reth}"),
            ));
        }
        let eth = got(Asset::Native);
        if eth < min_eth {
            return Err(reject(
                NOT_RECEIVED,
                format!("you'd receive {eth} wei, less than {min_eth}"),
            ));
        }
        flows::check(req.account, &expect, sim)
    }
}

#[cfg(test)]
mod tests;
