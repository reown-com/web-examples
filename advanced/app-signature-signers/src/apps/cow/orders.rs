//! CoW Protocol orders: EIP-712 `Order` and cancellations for GPv2Settlement
//! (https://github.com/cowprotocol/contracts/blob/main/src/contracts/libraries/GPv2Order.sol),
//! the settlement's own order calls, and eth-flow orders
//! (https://github.com/cowprotocol/ethflowcontract/blob/main/src/CoWSwapEthFlow.sol).

#![allow(missing_docs)]

use {
    super::{
        MAX_ETH_FLOW_VALIDITY, MAX_ORDER_VALIDITY,
        addresses::{Deployment, ETH_FLOW, NATIVE_PLACEHOLDER},
        owner_is_you, reject, uid_parts,
    },
    crate::{
        filters::{self, typed_data},
        policy::{Inspection, Rejection, Verdict, codes},
        request::{Call, Request, TypedDataRequest},
        simulate::Asset,
    },
    alloy::{
        primitives::{Address, Bytes, U256},
        sol,
        sol_types::SolCall,
    },
    serde_json::Value,
};

sol! {
    interface IGPv2Settlement {
        function setPreSignature(bytes orderUid, bool signed) external;
        function invalidateOrder(bytes orderUid) external;
    }

    /// `EthFlowOrder.Data`.
    struct EthFlowOrderData {
        address buyToken;
        address receiver;
        uint256 sellAmount;
        uint256 buyAmount;
        bytes32 appData;
        uint256 feeAmount;
        uint32 validTo;
        bool partiallyFillable;
        int64 quoteId;
    }

    interface ICoWSwapEthFlow {
        function createOrder(EthFlowOrderData order) external payable returns (bytes32 orderHash);
        function invalidateOrder(EthFlowOrderData order) external;
    }
}

/// `GPv2Order.TYPE_HASH`'s struct, field by field: the type must be exactly this.
pub const ORDER_TYPE: &[(&str, &str)] = &[
    ("sellToken", "address"),
    ("buyToken", "address"),
    ("receiver", "address"),
    ("sellAmount", "uint256"),
    ("buyAmount", "uint256"),
    ("validTo", "uint32"),
    ("appData", "bytes32"),
    ("feeAmount", "uint256"),
    ("kind", "string"),
    ("partiallyFillable", "bool"),
    ("sellTokenBalance", "string"),
    ("buyTokenBalance", "string"),
];

fn td_reject(msg: impl Into<String>) -> Rejection {
    reject(codes::TYPED_DATA, msg)
}

/// The domain is CoW's: `Gnosis Protocol` / `v2`, GPv2Settlement on the request's chain.
pub fn check_domain(td: &TypedDataRequest, chain_id: u64) -> Verdict {
    typed_data::check_domain(td, chain_id, &[super::addresses::SETTLEMENT])?;
    let d = &td.typed.domain;
    if d.name.as_deref() != Some("Gnosis Protocol") || d.version.as_deref() != Some("v2") {
        return Err(td_reject("a GPv2Settlement domain that isn't Gnosis Protocol v2"));
    }
    Ok(())
}

fn type_fields(td: &TypedDataRequest, name: &str) -> Vec<(String, String)> {
    td.raw["types"][name]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| {
            (
                f["name"].as_str().unwrap_or_default().to_owned(),
                f["type"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

fn field_str<'a>(m: &'a Value, name: &str) -> Result<&'a str, Rejection> {
    m.get(name).and_then(Value::as_str).ok_or_else(|| td_reject(format!("order without {name}")))
}

/// An `Order` the frontend would create: the user is the owner (the signer), receives the
/// output, trades ERC-20 balances, pays no signed fee, and the order expires within a year.
pub fn check_order(req: &Request, td: &TypedDataRequest, insp: &mut Inspection) -> Verdict {
    let fields = type_fields(td, "Order");
    let expected: Vec<(String, String)> =
        ORDER_TYPE.iter().map(|(n, t)| ((*n).to_owned(), (*t).to_owned())).collect();
    if fields != expected {
        return Err(td_reject("the Order type isn't GPv2Order's"));
    }
    let m = td.message();
    let sell = typed_data::field_address(m, "sellToken")?;
    let buy = typed_data::field_address(m, "buyToken")?;
    if sell == buy {
        return Err(td_reject("an order selling and buying the same token"));
    }
    if sell == NATIVE_PLACEHOLDER || sell == Address::ZERO || buy == Address::ZERO {
        return Err(td_reject("an order with an invalid token (native ETH is sold through eth-flow)"));
    }
    // Zero means "the owner", who is the signer.
    let receiver = typed_data::field_address(m, "receiver")?;
    filters::recipient(req.account, receiver, &[Address::ZERO], "the order receiver")?;
    let sell_amount = typed_data::field_u256(m, "sellAmount")?;
    let buy_amount = typed_data::field_u256(m, "buyAmount")?;
    if sell_amount.is_zero() || buy_amount.is_zero() {
        return Err(reject(codes::UNEXPECTED_FLOW, "an order with a zero sell or buy amount"));
    }
    if !typed_data::field_u256(m, "feeAmount")?.is_zero() {
        return Err(reject(codes::UNEXPECTED_FLOW, "CoW orders carry no signed fee; this one does"));
    }
    filters::deadline(req.now, typed_data::field_u256(m, "validTo")?, MAX_ORDER_VALIDITY, "order validTo")?;
    let kind = field_str(m, "kind")?;
    if kind != "sell" && kind != "buy" {
        return Err(td_reject(format!("order kind {kind}")));
    }
    if !m.get("partiallyFillable").is_some_and(Value::is_boolean) {
        return Err(td_reject("partiallyFillable isn't a boolean"));
    }
    // `external` / `internal` use Balancer vault balances and relayer approvals the frontend
    // never sets up.
    for b in ["sellTokenBalance", "buyTokenBalance"] {
        let v = field_str(m, b)?;
        if v != "erc20" {
            return Err(td_reject(format!("{b} {v}: only ERC-20 balances are signed")));
        }
    }
    let app_data = field_str(m, "appData")?;
    if app_data.len() != 66 || !app_data.starts_with("0x") {
        return Err(td_reject("appData isn't 32 bytes"));
    }
    insp.note(format!(
        "{kind} order: {sell_amount} of {sell} for {buy_amount} of {buy}, appData {app_data}"
    ));
    Ok(())
}

/// `OrderCancellations { bytes[] orderUids }` (or the legacy single `OrderCancellation`): every
/// order is the user's.
pub fn check_cancellation(req: &Request, td: &TypedDataRequest, insp: &mut Inspection) -> Verdict {
    let m = td.message();
    let uids: Vec<&Value> = if td.primary_type() == "OrderCancellations" {
        typed_data::field_array(m, "orderUids")?.iter().collect()
    } else {
        vec![m.get("orderUid").ok_or_else(|| td_reject("cancellation without orderUid"))?]
    };
    if uids.is_empty() {
        return Err(td_reject("a cancellation of no orders"));
    }
    for v in uids {
        let uid: Bytes = v
            .as_str()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| td_reject("an order uid that isn't hex"))?;
        let (owner, _) = uid_parts(&uid)?;
        owner_is_you(req.account, owner)?;
    }
    insp.note("cancel orders");
    Ok(())
}

/// GPv2Settlement `setPreSignature` and `invalidateOrder`.
pub fn inspect_settlement(
    req: &Request,
    call: &Call,
    allow_pre_sign: bool,
    insp: &mut Inspection,
) -> Verdict {
    filters::no_value(call)?;
    filters::selector(
        call,
        &[IGPv2Settlement::setPreSignatureCall::SELECTOR, IGPv2Settlement::invalidateOrderCall::SELECTOR],
    )?;
    let bad = |_| reject(codes::MALFORMED, "undecodable GPv2Settlement call");
    if call.selector() == Some(IGPv2Settlement::invalidateOrderCall::SELECTOR) {
        let c = IGPv2Settlement::invalidateOrderCall::abi_decode(&call.data).map_err(bad)?;
        let (owner, _) = uid_parts(&c.orderUid)?;
        owner_is_you(req.account, owner)?;
        insp.note("cancel an order on-chain");
        return Ok(());
    }
    let c = IGPv2Settlement::setPreSignatureCall::abi_decode(&call.data).map_err(bad)?;
    let (owner, valid_to) = uid_parts(&c.orderUid)?;
    owner_is_you(req.account, owner)?;
    if !c.signed {
        insp.note("revoke a pre-signature");
        return Ok(());
    }
    if !allow_pre_sign {
        return Err(reject(
            "cow_pre_sign_disabled",
            "a pre-signature authorizes an order the request doesn't show (only its digest); set COW_ALLOW_PRE_SIGN to sign them",
        ));
    }
    filters::deadline(req.now, U256::from(valid_to), MAX_ORDER_VALIDITY, "order validTo")?;
    insp.note("pre-sign an order");
    Ok(())
}

/// CoWSwapEthFlow `createOrder` (current contract only) and `invalidateOrder` (current or legacy).
pub fn inspect_eth_flow(d: &Deployment, req: &Request, call: &Call, insp: &mut Inspection) -> Verdict {
    let bad = |_| reject(codes::MALFORMED, "undecodable CoWSwapEthFlow call");
    match call.selector() {
        Some(s) if s == ICoWSwapEthFlow::createOrderCall::SELECTOR && call.to == ETH_FLOW => {
            let o = ICoWSwapEthFlow::createOrderCall::abi_decode(&call.data).map_err(bad)?.order;
            // The contract reverts on a zero receiver; it must be the user.
            filters::recipient(req.account, o.receiver, &[], "the order receiver")?;
            if !o.feeAmount.is_zero() {
                return Err(reject(codes::UNEXPECTED_FLOW, "CoW orders carry no signed fee; this one does"));
            }
            if o.sellAmount.is_zero() || o.buyAmount.is_zero() {
                return Err(reject(codes::UNEXPECTED_FLOW, "an order with a zero sell or buy amount"));
            }
            if call.value != o.sellAmount {
                return Err(reject(codes::VALUE, "the ETH sent isn't the order's sell amount"));
            }
            if o.buyToken == Address::ZERO || o.buyToken == NATIVE_PLACEHOLDER || o.buyToken == d.wrapped_native {
                return Err(reject(
                    codes::UNEXPECTED_FLOW,
                    format!("an eth-flow order buying {} (the frontend wraps instead)", o.buyToken),
                ));
            }
            filters::deadline(req.now, U256::from(o.validTo), MAX_ETH_FLOW_VALIDITY, "order validTo")?;
            insp.expect.allow_outflow(Asset::Native, call.value);
            insp.expect.counterparties.insert(ETH_FLOW);
            insp.note(format!(
                "sell {} wei for {} of {}, appData {}",
                o.sellAmount, o.buyAmount, o.buyToken, o.appData
            ));
            Ok(())
        }
        Some(s) if s == ICoWSwapEthFlow::invalidateOrderCall::SELECTOR => {
            filters::no_value(call)?;
            ICoWSwapEthFlow::invalidateOrderCall::abi_decode(&call.data).map_err(bad)?;
            // The contract refunds the order's recorded owner, and only lets the owner cancel
            // before expiry; the simulation shows the refund.
            insp.note("cancel an ETH order");
            Ok(())
        }
        _ => Err(reject(codes::SELECTOR, format!("only createOrder and invalidateOrder are signed on {}", call.to))),
    }
}
