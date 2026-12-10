//! Across: cross-chain deposits into the SpokePool, filled by relayers on the destination chain.
//!
//! What app.across.to (and the Across Swap API it uses) asks a wallet for, and how each is checked:
//!
//! | Request | Decoder | Rules |
//! |---|---|---|
//! | SpokePool `deposit` / `depositV3` / `depositNow` / `depositV3Now` | [`deposit`] | depositor and recipient are you (or the MulticallHandler draining to you); destination chain served; output token equivalent to the input; output within the fee cap; quote recent; fill deadline ≤ 6 h; exclusivity ends before the deadline; ETH only as `value` for WETH |
//! | `SpokePoolVerifier.deposit` (native deposits) | [`deposit`] | as above; the verifier deposits into this chain's SpokePool |
//! | SpokePoolPeriphery `depositNative`, `swapAndBridge` | [`periphery`] | as above; exchange allowlisted; no submission fee; SpokePool receives at least `minExpectedInputTokenAmount` (simulation) |
//! | SpokePool `speedUpDeposit` / `speedUpV3Deposit` | [`deposit`] | depositor is you; recipient stays you; no message |
//! | EIP-712 `UpdateDepositDetails` (speed-up signature) | here | domain `ACROSS-V2` on this chain; origin chain is this chain; recipient stays you; no message |
//! | EIP-712 Permit2 `PermitWitnessTransferFrom` with a `DepositData` / `SwapAndDepositData` witness (gasless deposit) | [`periphery`] | spender is a periphery; permitted token and amount match the deposit plus fee; the deposit as above; submission fee within the fee cap |
//! | EIP-712 `SignedDepositData` / `SignedSwapAndDepositData` and EIP-2612 `Permit` to the periphery | [`periphery`] | as above |
//! | ERC-20 `approve` | shared | spender is the SpokePool, a periphery or Permit2 |
//!
//! Refused on purpose: ERC-3009 `ReceiveWithAuthorization` deposits (the deposit is only a hash
//! in what the user signs), deposits with destination calls other than draining to the user,
//! Across V5 gateway orders, counterfactual deposit addresses, CCTP/OFT sponsored routes.
//!
//! Configuration:
//! - `ACROSS_MAX_FEE_BPS`: the most a deposit may cost, as the share of the input that doesn't
//!   arrive (relay fee, LP fee, destination gas, gasless submission fee). Default 500 (5%).
//! - `ACROSS_EXCHANGES`: extra exchanges swap-and-bridge may call.

pub mod addresses;
pub mod deposit;
pub mod periphery;

use {
    crate::{
        chains::PERMIT2,
        filters::{
            self,
            tokens::{self, Wrap},
            typed_data::{self, Permit2Message, field, field_u256},
        },
        policy::{AppPolicy, Inspection, Rejection, Verdict, codes},
        request::{Action, Call, Request, TypedDataRequest},
        simulate::{Asset, SimulationResult},
    },
    addresses::{Deployment, PERIPHERIES},
    alloy::{
        primitives::{Address, B256, I256, U256},
        sol_types::SolCall,
    },
    deposit::{Context, Deposit, ISpokePool, ISpokePoolVerifier, bad, reject},
    periphery::{ISpokePoolPeriphery, Swap},
    std::{collections::BTreeSet, str::FromStr, sync::Arc},
};

/// Longest a gasless deposit signature (Permit2 deadline, EIP-2612 deadline, signed deposit
/// deadline) may stay usable. Across quotes expire after about 15 minutes.
pub const MAX_SIGNATURE_WINDOW: u64 = 2 * 3600;

pub struct Across {
    pub max_fee_bps: u32,
    pub extra_exchanges: BTreeSet<Address>,
}

fn env_addresses(k: &str) -> anyhow::Result<BTreeSet<Address>> {
    std::env::var(k)
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| Address::from_str(s).map_err(|e| anyhow::anyhow!("{k}: {s}: {e}")))
        .collect()
}

pub fn policy() -> anyhow::Result<Arc<dyn AppPolicy>> {
    let max_fee_bps = std::env::var("ACROSS_MAX_FEE_BPS").ok().map(|v| v.parse()).transpose()?.unwrap_or(500);
    anyhow::ensure!(max_fee_bps <= 5000, "ACROSS_MAX_FEE_BPS above 50% is refused");
    Ok(Arc::new(Across { max_fee_bps, extra_exchanges: env_addresses("ACROSS_EXCHANGES")? }))
}

/// What `inspect` hands `evaluate` for a swap-and-bridge: the SpokePool must receive at least
/// `min` of `token`.
const SWAP_MINIMUMS: &str = "swap_minimums";

struct Plan<'a> {
    d: &'a Deployment,
    cx: Context,
    exchanges: Vec<Address>,
    insp: Inspection,
    /// `(token, min)` the SpokePool must receive (swap-and-bridge).
    minimums: Vec<(Address, U256)>,
}

impl Plan<'_> {
    fn spend(&mut self, asset: Asset, cap: U256) {
        self.insp.expect.allow_outflow(asset, cap);
    }

    /// Records a checked deposit and what it may take from the user.
    fn deposit(&mut self, dep: &Deposit, value: U256, extra_input: U256) -> Verdict {
        let checked = dep.check(&self.cx, extra_input)?;
        if value.is_zero() {
            self.spend(Asset::Erc20 { token: checked.input_token }, dep.input_amount);
        } else {
            // The SpokePool wraps ETH only when the input token is its wrapped native token and
            // the value is exactly the input.
            if checked.input_token != self.d.wrapped_native || value != dep.input_amount {
                return Err(reject(codes::VALUE, "native value must equal the input amount of the wrapped native token"));
            }
            self.spend(Asset::Native, value);
        }
        self.insp.note(checked.summary);
        self.insp.cross_chain.push(checked.leg);
        Ok(())
    }
}

impl Across {
    fn exchanges(&self, d: &Deployment) -> Vec<Address> {
        let mut v = d.exchanges();
        v.extend(self.extra_exchanges.iter().copied());
        v
    }

    fn inspect_call(&self, plan: &mut Plan<'_>, call: &Call) -> Verdict {
        let d = plan.d;
        let sel = call.selector();
        if call.to == d.spoke_pool {
            if let Some(dep) = deposit::from_spoke_pool(&call.data)? {
                return plan.deposit(&dep, call.value, U256::ZERO);
            }
            filters::no_value(call)?;
            return self.speed_up_call(plan, call);
        }
        if Some(call.to) == d.verifier {
            filters::selector(call, &[ISpokePoolVerifier::depositCall::SELECTOR])?;
            if call.value.is_zero() {
                return Err(reject(codes::VALUE, "the verifier is for native deposits"));
            }
            let dep = deposit::from_verifier(&call.data, plan.cx.account, d.spoke_pool)?;
            plan.insp.expect.transit.insert(call.to);
            return plan.deposit(&dep, call.value, U256::ZERO);
        }
        if PERIPHERIES.contains(&call.to) {
            plan.insp.expect.transit.insert(call.to);
            if sel == Some(ISpokePoolPeriphery::depositNativeCall::SELECTOR) {
                if call.value.is_zero() {
                    return Err(reject(codes::VALUE, "depositNative without value"));
                }
                let dep = periphery::decode_deposit_native(&call.data, d.spoke_pool)?;
                return plan.deposit(&dep, call.value, U256::ZERO);
            }
            if sel == Some(ISpokePoolPeriphery::swapAndBridgeCall::SELECTOR) {
                let swap = periphery::decode_swap_and_bridge(&call.data)?;
                return self.swap_and_bridge(plan, call, swap);
            }
            return Err(reject(
                codes::SELECTOR,
                "only depositNative and swapAndBridge are sent to the periphery from a wallet; the other entry points are for relayers",
            ));
        }
        if let Some(w) = tokens::decode_wrap(call, d.wrapped_native) {
            match w {
                Wrap::Deposit(v) => plan.spend(Asset::Native, v),
                Wrap::Withdraw(v) => plan.spend(Asset::Erc20 { token: d.wrapped_native }, v),
            }
            return Ok(());
        }
        let spenders: BTreeSet<Address> = [d.spoke_pool, PERMIT2].into_iter().chain(PERIPHERIES).collect();
        match tokens::check_approval(call, &spenders)? {
            Some(a) => {
                if call.to == PERMIT2 {
                    return Err(reject(codes::APPROVAL, "Across never asks for a Permit2 allowance"));
                }
                plan.insp.note(format!("approve {} for {:?}", a.spender(), a));
                Ok(())
            }
            None => Err(reject(codes::CONTRACT, format!("{} isn't an Across contract, and the call isn't an approval", call.to))),
        }
    }

    fn speed_up_call(&self, plan: &mut Plan<'_>, call: &Call) -> Verdict {
        let sel = call.selector();
        let (depositor, output, recipient, message) = if sel == Some(ISpokePool::speedUpDepositCall::SELECTOR) {
            let c: ISpokePool::speedUpDepositCall = deposit::decode(&call.data)?;
            (c.depositor, c.updatedOutputAmount, c.updatedRecipient, c.updatedMessage)
        } else if sel == Some(ISpokePool::speedUpV3DepositCall::SELECTOR) {
            let c: ISpokePool::speedUpV3DepositCall = deposit::decode(&call.data)?;
            (c.depositor.into_word(), c.updatedOutputAmount, c.updatedRecipient.into_word(), c.updatedMessage)
        } else {
            return Err(reject(codes::SELECTOR, "the SpokePool call isn't a deposit or a speed-up"));
        };
        if depositor != plan.cx.account.into_word() {
            return Err(reject(codes::RECIPIENT, "a speed-up of someone else's deposit"));
        }
        deposit::check_speed_up(plan.cx.account, output, recipient, &message)?;
        plan.insp.note(format!("speed up a deposit to {output} out"));
        Ok(())
    }

    fn swap_and_bridge(&self, plan: &mut Plan<'_>, call: &Call, swap: Swap) -> Verdict {
        let d = plan.d;
        swap.check(d.spoke_pool, &plan.exchanges)?;
        if !swap.nonce.is_zero() {
            return Err(bad("swapAndBridge with a nonce: only signed deposits carry one"));
        }
        if !swap.fee.is_zero() {
            return Err(reject(codes::UNEXPECTED_FLOW, "a submission fee on a transaction you send yourself"));
        }
        if call.value.is_zero() {
            plan.spend(Asset::Erc20 { token: swap.swap_token }, swap.swap_amount);
        } else {
            if call.value != swap.swap_amount || swap.swap_token != d.wrapped_native {
                return Err(reject(codes::VALUE, "native value must equal the swap amount of the wrapped native token"));
            }
            plan.spend(Asset::Native, call.value);
        }
        // The deposit is made with what the swap returns: at least the minimum.
        let dep = swap.deposit.deposit(swap.min_expected);
        let checked = dep.check(&plan.cx, U256::ZERO)?;
        plan.insp.expect.transit.insert(Deployment::swap_proxy(call.to));
        plan.insp.expect.transit.insert(swap.exchange);
        plan.minimums.push((checked.input_token, swap.min_expected));
        plan.insp.note(format!("swap {} {} on {} then: {}", swap.swap_amount, swap.swap_token, swap.exchange, checked.summary));
        plan.insp.cross_chain.push(checked.leg);
        Ok(())
    }

    fn inspect_typed_data(&self, d: &Deployment, req: &Request, td: &TypedDataRequest) -> Result<Inspection, Rejection> {
        let mut insp = Inspection::default();
        let cx = self.context(req);
        let exchanges = self.exchanges(d);
        periphery::check_types(&td.raw)?;
        match td.primary_type() {
            "UpdateDepositDetails" => {
                check_v2_domain(td, req.chain_id)?;
                let m = td.message();
                if field_u256(m, "originChainId")? != U256::from(req.chain_id) {
                    return Err(reject(codes::TYPED_DATA, "a speed-up for a deposit on another chain"));
                }
                let recipient = b256(m, "updatedRecipient")?;
                let message = alloy::primitives::Bytes::from_str(str_field(m, "updatedMessage")?).map_err(|_| bad("updatedMessage isn't hex"))?;
                deposit::check_speed_up(req.account, field_u256(m, "updatedOutputAmount")?, recipient, &message)?;
                insp.note("speed-up signature");
            }
            "ReceiveWithAuthorization" | "TransferWithAuthorization" => {
                return Err(reject(
                    "across_unverifiable_authorization",
                    "an ERC-3009 authorization binds the deposit only by its hash: where the funds go can't be read from what you sign",
                ));
            }
            "Permit" => {
                let p = typed_data::erc20_permit(td)?.ok_or_else(|| bad("not a permit"))?;
                typed_data::check_domain(td, req.chain_id, &[p.token])?;
                // Any token: the periphery only pulls it for a deposit the owner signed
                // separately (`SignedDepositData` / `SignedSwapAndDepositData`), checked on its own.
                typed_data::check_erc20_permit(&p, req.account, req.now, &PERIPHERIES, MAX_SIGNATURE_WINDOW)?;
                insp.note(format!("permit {} of {} to the periphery", p.value, p.token));
            }
            "SignedDepositData" | "SignedSwapAndDepositData" => {
                typed_data::check_domain(td, req.chain_id, &PERIPHERIES)?;
                if td.typed.domain.name.as_deref() != Some("ACROSS-PERIPHERY") {
                    return Err(reject(codes::TYPED_DATA, "periphery typed data with another domain name"));
                }
                let m = td.message();
                filters::deadline(req.now, field_u256(m, "deadline")?, MAX_SIGNATURE_WINDOW, "signature deadline")?;
                if td.primary_type() == "SignedDepositData" {
                    let sd = periphery::deposit_data_from_json(field(m, "depositData").ok_or_else(|| bad("without depositData"))?)?;
                    self.signed_deposit(&mut insp, &cx, d, &sd)?;
                } else {
                    let s = periphery::swap_data_from_json(field(m, "swapAndDepositData").ok_or_else(|| bad("without swapAndDepositData"))?)?;
                    self.signed_swap(&mut insp, &cx, d, &exchanges, &s)?;
                }
            }
            _ => match typed_data::permit2(td)? {
                Some(Permit2Message::Transfer { permitted, spender, nonce, deadline, witness: Some(w), witness_type }) => {
                    typed_data::check_domain(td, req.chain_id, &[PERMIT2])?;
                    if !PERIPHERIES.contains(&spender) {
                        return Err(reject(codes::APPROVAL, format!("a Permit2 transfer to {spender}, which isn't the Across periphery")));
                    }
                    filters::deadline(req.now, deadline, MAX_SIGNATURE_WINDOW, "Permit2 deadline")?;
                    let [(token, amount)] = permitted[..] else {
                        return Err(bad("a gasless deposit permits exactly one token"));
                    };
                    let (pulled_token, pulled, witness_nonce) = match witness_type.as_deref() {
                        Some("DepositData") => {
                            let sd = periphery::deposit_data_from_json(&w)?;
                            self.signed_deposit(&mut insp, &cx, d, &sd)?;
                            (sd.base.inputToken, sd.input_amount.saturating_add(sd.fee), sd.nonce)
                        }
                        Some("SwapAndDepositData") => {
                            let s = periphery::swap_data_from_json(&w)?;
                            self.signed_swap(&mut insp, &cx, d, &exchanges, &s)?;
                            (s.swap_token, s.swap_amount.saturating_add(s.fee), s.nonce)
                        }
                        other => return Err(reject(codes::TYPED_DATA, format!("a Permit2 witness of type {other:?} isn't Across's"))),
                    };
                    if token != pulled_token || amount != pulled || nonce != witness_nonce {
                        return Err(reject(codes::TYPED_DATA, "the permitted token, amount or nonce doesn't match the deposit"));
                    }
                }
                _ => {
                    return Err(reject(codes::TYPED_DATA, format!("Across never asks to sign {}", td.primary_type())));
                }
            },
        }
        Ok(insp)
    }

    fn signed_deposit(&self, insp: &mut Inspection, cx: &Context, d: &Deployment, sd: &periphery::SignedDeposit) -> Verdict {
        if sd.spoke_pool != d.spoke_pool {
            return Err(reject(codes::CONTRACT, format!("a deposit into {}, not Across's SpokePool", sd.spoke_pool)));
        }
        let checked = sd.base.deposit(sd.input_amount).check(cx, sd.fee)?;
        insp.note(format!("gasless {} (submission fee {} to {})", checked.summary, sd.fee, sd.fee_recipient));
        insp.cross_chain.push(checked.leg);
        Ok(())
    }

    fn signed_swap(&self, insp: &mut Inspection, cx: &Context, d: &Deployment, exchanges: &[Address], s: &Swap) -> Verdict {
        s.check(d.spoke_pool, exchanges)?;
        // The submission fee is paid in the swap token, which the policy can't price against the
        // output; cap it as a share of the swap amount.
        if s.fee.saturating_mul(U256::from(10_000)) > s.swap_amount.saturating_mul(U256::from(cx.max_fee_bps)) {
            return Err(reject("across_fee_too_high", format!("a submission fee of {} on a swap of {}", s.fee, s.swap_amount)));
        }
        let checked = s.deposit.deposit(s.min_expected).check(cx, U256::ZERO)?;
        insp.note(format!("gasless swap of {} {} on {} then: {}", s.swap_amount, s.swap_token, s.exchange, checked.summary));
        insp.cross_chain.push(checked.leg);
        Ok(())
    }

    fn context(&self, req: &Request) -> Context {
        Context { account: req.account, chain_id: req.chain_id, now: req.now, max_fee_bps: self.max_fee_bps }
    }
}

/// The SpokePool's own domain: `EIP712Domain(string name,string version,uint256 chainId)` with
/// `ACROSS-V2`, `1.0.0` and the origin chain. It has no verifying contract: a speed-up is valid
/// on any SpokePool of that chain, and there is one.
fn check_v2_domain(td: &TypedDataRequest, chain_id: u64) -> Verdict {
    let dom = &td.typed.domain;
    if dom.name.as_deref() != Some("ACROSS-V2") || dom.version.as_deref() != Some("1.0.0") {
        return Err(reject(codes::TYPED_DATA, "a speed-up with a domain other than ACROSS-V2 1.0.0"));
    }
    if dom.verifying_contract.is_some() || dom.salt.is_some() {
        return Err(reject(codes::TYPED_DATA, "the SpokePool's domain has no verifying contract or salt"));
    }
    if td.domain_chain_id() != Some(chain_id) {
        return Err(reject(codes::TYPED_DATA, "a speed-up for another chain"));
    }
    Ok(())
}

fn str_field<'a>(v: &'a serde_json::Value, path: &str) -> Result<&'a str, Rejection> {
    field(v, path).and_then(serde_json::Value::as_str).ok_or_else(|| bad(format!("typed data without {path}")))
}

fn b256(v: &serde_json::Value, path: &str) -> Result<B256, Rejection> {
    B256::from_str(str_field(v, path)?).map_err(|_| bad(format!("{path} isn't 32 bytes")))
}

/// Contracts that ran code in the simulation.
fn ran_code(sim: &SimulationResult) -> BTreeSet<Address> {
    sim.calls.iter().map(|c| c.to).collect()
}

impl AppPolicy for Across {
    fn id(&self) -> &'static str {
        "across"
    }

    fn chains(&self) -> Vec<u64> {
        addresses::CHAINS.to_vec()
    }

    fn inspect(&self, req: &Request) -> Result<Inspection, Rejection> {
        let d = addresses::deployment(req.chain_id).ok_or_else(|| reject(codes::CHAIN, "no Across deployment"))?;
        match &req.action {
            Action::Transactions { calls } => {
                let mut insp = Inspection { simulate: true, ..Default::default() };
                insp.expect.counterparties.extend([d.spoke_pool, d.wrapped_native]);
                insp.expect.spenders.extend([d.spoke_pool, PERMIT2].into_iter().chain(PERIPHERIES));
                let mut plan = Plan { d: &d, cx: self.context(req), exchanges: self.exchanges(&d), insp, minimums: Vec::new() };
                for call in calls {
                    self.inspect_call(&mut plan, call)?;
                }
                if !plan.minimums.is_empty() {
                    let m: Vec<_> = plan.minimums.iter().map(|(t, a)| [t.to_string(), a.to_string()]).collect();
                    plan.insp.app_data = serde_json::json!({ SWAP_MINIMUMS: m });
                }
                Ok(plan.insp)
            }
            Action::TypedData(td) => self.inspect_typed_data(&d, req, td),
            _ => Err(reject(codes::UNSUPPORTED, "not a transaction or typed data")),
        }
    }

    fn evaluate(&self, req: &Request, insp: &Inspection, sim: &SimulationResult) -> Verdict {
        let d = addresses::deployment(req.chain_id).ok_or_else(|| reject(codes::CHAIN, "no Across deployment"))?;
        let Some(mins) = insp.app_data.get(SWAP_MINIMUMS).and_then(|m| m.as_array()) else {
            return filters::flows::check(req.account, &insp.expect, sim);
        };
        // Swap-and-bridge: the exchange routes through pools the calldata doesn't name. Contracts
        // that ran in the simulation may gain value (routers and the swap proxy still must not
        // keep any); in exchange, the SpokePool must receive at least the swap's minimum, which
        // the periphery also enforces on-chain.
        let mut expect = insp.expect.clone();
        expect.counterparties.extend(ran_code(sim).into_iter().filter(|a| !expect.transit.contains(a) && *a != req.account));
        filters::flows::check(req.account, &expect, sim)?;
        for m in mins {
            let (Some(t), Some(a)) = (m.get(0).and_then(|v| v.as_str()), m.get(1).and_then(|v| v.as_str())) else {
                return Err(bad("swap minimums"));
            };
            let token = Address::from_str(t).map_err(|_| bad("swap minimum token"))?;
            let min = I256::from_str(a).map_err(|_| bad("swap minimum amount"))?;
            if sim.delta(d.spoke_pool, Asset::Erc20 { token }) < min {
                return Err(reject(codes::UNEXPECTED_FLOW, format!("the SpokePool would receive less than {min} of {token}")));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
