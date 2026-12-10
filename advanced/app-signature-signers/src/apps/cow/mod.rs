//! CoW Swap (swap.cow.fi): CoW Protocol orders.
//!
//! What the CoW Swap frontend asks a wallet for, and how each is checked:
//!
//! | Request | Decoder | Rules |
//! |---|---|---|
//! | Swap or limit order: EIP-712 `Order` for GPv2Settlement | [`orders`] | domain is GPv2Settlement on this chain; exact `Order` type; receiver is you (or zero, meaning you); ERC-20 balances only; no fee; non-zero amounts; `validTo` at most a year away (the limit-order maximum) |
//! | Off-chain cancellation: EIP-712 `OrderCancellations` / `OrderCancellation` | [`orders`] | every order uid is yours |
//! | Gasless approval: EIP-2612 / DAI `Permit` | shared [`crate::filters::typed_data`] | owner is you; spender is the vault relayer; deadline at most 5 years away (the frontend's) |
//! | First-time token approval: ERC-20 `approve` | shared [`crate::filters::tokens`] | spender is the vault relayer |
//! | Sell native ETH: CoWSwapEthFlow `createOrder` | [`orders`] | value is exactly `sellAmount`; receiver is you; no fee; `validTo` at most 12 hours away |
//! | Cancel an ETH order: CoWSwapEthFlow `invalidateOrder` | [`orders`] | current or legacy eth-flow contract; no value |
//! | On-chain cancellation: GPv2Settlement `invalidateOrder(uid)` | [`orders`] | the uid's owner is you |
//! | Pre-signed order (smart accounts): GPv2Settlement `setPreSignature(uid, signed)` | [`orders`] | the uid's owner is you; signing is off unless `COW_ALLOW_PRE_SIGN=true` (the order behind the uid can't be read); revoking is always allowed |
//! | Wrap or unwrap the native token | shared | the chain's wrapped native token only |
//!
//! Everything else is refused: `personal_sign` (CoW's `eth_sign` fallback signs a bare order
//! digest), TWAP and other ComposableCoW orders, Balancer-vault balances, and orders paying anyone
//! but you (custom recipients, cross-chain swaps through CoW Shed). Configuration:
//! - `COW_ALLOW_PRE_SIGN`: `true` to sign `setPreSignature(uid, true)`. See guarantees/cow.md.

pub mod addresses;
pub mod orders;

use {
    crate::{
        filters::{
            self,
            tokens::{self, Wrap},
            typed_data,
        },
        policy::{AppPolicy, Inspection, Rejection, codes},
        request::{Action, Call, Request, TypedDataRequest},
        simulate::Asset,
    },
    addresses::{Deployment, SETTLEMENT, VAULT_RELAYER},
    alloy::primitives::Address,
    std::{collections::BTreeSet, sync::Arc},
};

/// The frontend's longest order validity: limit orders, "1 Year (max)" (`MAX_ORDER_DEADLINE` in
/// cowswap `common/constants/common.ts`), with a day of slack.
pub const MAX_ORDER_VALIDITY: u64 = 366 * 24 * 3600;
/// Eth-flow orders are swaps: the frontend's deadline setting allows at most 12 hours (smart
/// accounts; 3 hours for EOAs), with slack.
pub const MAX_ETH_FLOW_VALIDITY: u64 = 13 * 3600;
/// The frontend's permit deadline is 5 years (`DEFAULT_PERMIT_DURATION` in cowswap
/// `libs/permit-utils`), with slack.
pub const MAX_PERMIT_DEADLINE: u64 = 5 * 366 * 24 * 3600;

pub struct Cow {
    pub allow_pre_sign: bool,
}

pub fn policy() -> anyhow::Result<Arc<dyn AppPolicy>> {
    let allow_pre_sign = match std::env::var("COW_ALLOW_PRE_SIGN").unwrap_or_default().as_str() {
        "" | "false" | "0" => false,
        "true" | "1" => true,
        other => anyhow::bail!("COW_ALLOW_PRE_SIGN: expected true or false, got {other}"),
    };
    Ok(Arc::new(Cow { allow_pre_sign }))
}

pub(crate) fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

impl Cow {
    fn inspect_call(
        &self,
        d: &Deployment,
        req: &Request,
        call: &Call,
        insp: &mut Inspection,
    ) -> Result<(), Rejection> {
        if call.to == SETTLEMENT {
            return orders::inspect_settlement(req, call, self.allow_pre_sign, insp);
        }
        if d.eth_flow_cancel.contains(&call.to) {
            return orders::inspect_eth_flow(d, req, call, insp);
        }
        if let Some(w) = tokens::decode_wrap(call, d.wrapped_native) {
            let (asset, v, what) = match w {
                Wrap::Deposit(v) => (Asset::Native, v, "wrap"),
                Wrap::Withdraw(v) => (Asset::Erc20 { token: d.wrapped_native }, v, "unwrap"),
            };
            insp.expect.allow_outflow(asset, v);
            insp.note(format!("{what} {v} wei"));
            return Ok(());
        }
        match tokens::check_approval(call, &BTreeSet::from([VAULT_RELAYER]))? {
            Some(a) => {
                insp.note(format!("approve {} on {}", a.spender(), call.to));
                Ok(())
            }
            None => Err(reject(
                codes::CONTRACT,
                format!("{} isn't a CoW contract, and the call isn't an approval", call.to),
            )),
        }
    }

    fn inspect_typed_data(&self, req: &Request, td: &TypedDataRequest) -> Result<Inspection, Rejection> {
        let mut insp = Inspection::default();
        if td.verifying_contract() == Some(SETTLEMENT) {
            orders::check_domain(td, req.chain_id)?;
            match td.primary_type() {
                "Order" => orders::check_order(req, td, &mut insp)?,
                "OrderCancellations" | "OrderCancellation" => orders::check_cancellation(req, td, &mut insp)?,
                other => {
                    return Err(reject(codes::TYPED_DATA, format!("CoW Swap never asks to sign {other}")));
                }
            }
            return Ok(insp);
        }
        // Gasless approvals: the frontend signs a token permit for the vault relayer and attaches
        // it to the order as a pre-hook.
        if let Some(p) = typed_data::erc20_permit(td)? {
            match td.domain_chain_id() {
                Some(c) if c == req.chain_id => {}
                _ => return Err(reject(codes::TYPED_DATA, "the permit isn't for this chain")),
            }
            typed_data::check_erc20_permit(&p, req.account, req.now, &[VAULT_RELAYER], MAX_PERMIT_DEADLINE)?;
            insp.note(format!("permit {} on {} for the vault relayer", p.value, p.token));
            return Ok(insp);
        }
        Err(reject(
            codes::TYPED_DATA,
            format!("CoW Swap never asks to sign {} for {:?}", td.primary_type(), td.verifying_contract()),
        ))
    }
}

impl AppPolicy for Cow {
    fn id(&self) -> &'static str {
        "cow"
    }

    fn chains(&self) -> Vec<u64> {
        addresses::CHAINS.to_vec()
    }

    fn inspect(&self, req: &Request) -> Result<Inspection, Rejection> {
        let d = addresses::deployment(req.chain_id).ok_or_else(|| reject(codes::CHAIN, "no CoW deployment"))?;
        match &req.action {
            Action::Transactions { calls } => {
                let mut insp = Inspection {
                    simulate: true,
                    ..Default::default()
                };
                insp.expect.counterparties.insert(d.wrapped_native);
                insp.expect.spenders.insert(VAULT_RELAYER);
                for call in calls {
                    self.inspect_call(&d, req, call, &mut insp)?;
                }
                Ok(insp)
            }
            Action::TypedData(td) => self.inspect_typed_data(req, td),
            _ => Err(reject(codes::UNSUPPORTED, "not a transaction or typed data")),
        }
    }
}

/// The owner encoded in an order uid: `digest (32) ‖ owner (20) ‖ validTo (4)`.
pub fn uid_parts(uid: &[u8]) -> Result<(Address, u32), Rejection> {
    if uid.len() != 56 {
        return Err(reject(codes::MALFORMED, format!("an order uid of {} bytes, not 56", uid.len())));
    }
    let owner = Address::from_slice(&uid[32..52]);
    let valid_to = u32::from_be_bytes(uid[52..56].try_into().expect("4 bytes"));
    Ok((owner, valid_to))
}

pub(crate) fn owner_is_you(account: Address, owner: Address) -> Result<(), Rejection> {
    filters::recipient(account, owner, &[], "the order owner")
}

#[cfg(test)]
mod tests;
