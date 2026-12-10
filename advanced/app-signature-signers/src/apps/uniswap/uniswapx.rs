//! UniswapX orders: an EIP-712 Permit2 `PermitWitnessTransferFrom` whose spender is a reactor
//! and whose witness is the order (https://github.com/Uniswap/UniswapX/tree/main/src/lib).
//!
//! The signature lets the reactor pull the input from the user once, when a filler executes the
//! order, and only if the filler delivers the outputs. So the order itself is what's checked:
//! - the reactor is allowlisted on this chain, and is both the permit's spender and the order's
//!   `info.reactor`; the witness type is the one that reactor reads;
//! - `info.swapper` is the user; the permit's nonce and deadline are the order's;
//! - no `additionalValidationContract` (an arbitrary contract the reactor would call);
//! - the input token is the permitted token, and the most the order can take is at most the
//!   permitted amount;
//! - every output goes to the user, except fees to configured recipients within the fee cap;
//! - the deadline is at most an hour away.

use {
    super::{FeeConfig, MAX_ORDER_DEADLINE, addresses::{Deployment, ReactorKind}},
    crate::{
        filters::{self, typed_data::{Permit2Message, field_address, field_array, field_u256}},
        policy::{Rejection, Verdict, codes},
        request::Request,
    },
    alloy::primitives::{Address, U256},
    serde_json::Value,
    std::collections::BTreeMap,
};

fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

/// An order's input and outputs, normalized across order types: the most the input can be,
/// and per output its token, the least the recipient gets, and the recipient.
struct Order {
    input_token: Address,
    input_max: U256,
    outputs: Vec<(Address, U256, Address)>,
}

fn outputs(witness: &Value, list: &str, min_field: &[&str]) -> Result<Vec<(Address, U256, Address)>, Rejection> {
    field_array(witness, list)?
        .iter()
        .map(|o| {
            // The least the output can decay to: the smallest of the amount fields present.
            let min = min_field
                .iter()
                .filter_map(|f| field_u256(o, f).ok())
                .min()
                .ok_or_else(|| reject(codes::TYPED_DATA, "an output without an amount"))?;
            Ok((field_address(o, "token")?, min, field_address(o, "recipient")?))
        })
        .collect()
}

fn order(kind: ReactorKind, w: &Value) -> Result<Order, Rejection> {
    Ok(match kind {
        ReactorKind::ExclusiveDutch => Order {
            input_token: field_address(w, "inputToken")?,
            input_max: field_u256(w, "inputStartAmount")?.max(field_u256(w, "inputEndAmount")?),
            outputs: outputs(w, "outputs", &["startAmount", "endAmount"])?,
        },
        ReactorKind::DutchV2 => Order {
            input_token: field_address(w, "baseInputToken")?,
            input_max: field_u256(w, "baseInputStartAmount")?.max(field_u256(w, "baseInputEndAmount")?),
            outputs: outputs(w, "baseOutputs", &["startAmount", "endAmount"])?,
        },
        ReactorKind::DutchV3 => Order {
            input_token: field_address(w, "baseInput.token")?,
            input_max: field_u256(w, "baseInput.maxAmount")?.max(field_u256(w, "baseInput.startAmount")?),
            outputs: outputs(w, "baseOutputs", &["startAmount", "minAmount"])?,
        },
        ReactorKind::Priority => Order {
            input_token: field_address(w, "input.token")?,
            input_max: field_u256(w, "input.amount")?,
            outputs: outputs(w, "outputs", &["amount"])?,
        },
    })
}

pub fn check_order(d: &Deployment, req: &Request, msg: &Permit2Message, fees: &FeeConfig) -> Verdict {
    let Permit2Message::Transfer { permitted, spender, nonce, deadline, witness, witness_type } = msg else {
        return Err(reject(codes::TYPED_DATA, "not a Permit2 transfer"));
    };
    let kind = d
        .reactor(*spender)
        .ok_or_else(|| reject(codes::APPROVAL, format!("Permit2 transfer for {spender}, which isn't a UniswapX reactor on this chain")))?;
    let w = witness.as_ref().ok_or_else(|| reject(codes::TYPED_DATA, "a Permit2 transfer without an order"))?;
    if witness_type.as_deref() != Some(kind.witness_type()) {
        return Err(reject(codes::TYPED_DATA, format!("{spender} reads {} orders, not {witness_type:?}", kind.witness_type())));
    }
    if field_address(w, "info.reactor")? != *spender {
        return Err(reject(codes::TYPED_DATA, "the order's reactor isn't the permit's spender"));
    }
    if field_address(w, "info.swapper")? != req.account {
        return Err(reject(codes::RECIPIENT, "the order's swapper isn't you"));
    }
    if field_u256(w, "info.nonce")? != *nonce || field_u256(w, "info.deadline")? != *deadline {
        return Err(reject(codes::TYPED_DATA, "the permit's nonce or deadline differs from the order's"));
    }
    if field_address(w, "info.additionalValidationContract")? != Address::ZERO {
        return Err(reject(codes::TYPED_DATA, "orders with an additional validation contract aren't signed"));
    }
    filters::deadline(req.now, *deadline, MAX_ORDER_DEADLINE, "order deadline")?;
    let [(permitted_token, permitted_amount)] = permitted.as_slice() else {
        return Err(reject(codes::TYPED_DATA, "a UniswapX order permits exactly one token"));
    };
    let o = order(kind, w)?;
    if o.input_token != *permitted_token {
        return Err(reject(codes::TYPED_DATA, "the order's input isn't the permitted token"));
    }
    if o.input_max > *permitted_amount {
        return Err(reject(codes::TYPED_DATA, "the order can take more than the permit allows"));
    }
    // Outputs: to you, or fees within the cap of what you receive in the same token.
    let mut to_you: BTreeMap<Address, U256> = BTreeMap::new();
    let mut fee_out: BTreeMap<Address, U256> = BTreeMap::new();
    for (token, min, recipient) in &o.outputs {
        if *recipient == req.account {
            *to_you.entry(*token).or_default() += *min;
        } else if fees.recipients.contains(recipient) {
            *fee_out.entry(*token).or_default() += *min;
        } else {
            return Err(reject(codes::RECIPIENT, format!("an output goes to {recipient}, not you")));
        }
    }
    if to_you.is_empty() {
        return Err(reject(codes::RECIPIENT, "no output goes to you"));
    }
    for (token, fee) in fee_out {
        let mine = to_you.get(&token).copied().unwrap_or_default();
        if fee * U256::from(10_000) > (fee + mine) * U256::from(fees.max_bps) {
            return Err(reject(codes::UNEXPECTED_FLOW, format!("the fee in {token} is above {} bps", fees.max_bps)));
        }
    }
    Ok(())
}
