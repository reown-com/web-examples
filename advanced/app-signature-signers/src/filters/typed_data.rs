//! EIP-712 typed data: domain checks, Permit2 and EIP-2612 permits, and field helpers for
//! app-specific orders (UniswapX, CoW, 1inch, Seaport, ...).
//!
//! Off-chain signatures can't be simulated: what they authorize happens later, when someone
//! submits them. So the policy must read the message itself. The domain check comes first: a
//! signature is only valid for the `verifyingContract` and `chainId` in its domain, so pinning
//! both to an allowlisted app contract on the request's chain stops a request from borrowing
//! the app's identity for another contract's signature.

use {
    crate::{
        chains::PERMIT2,
        policy::{Rejection, Verdict, codes},
        request::{TypedDataRequest, parse_address, parse_u256},
    },
    alloy::primitives::{Address, U256},
    serde_json::Value,
    std::collections::BTreeSet,
};

fn reject(msg: impl Into<String>) -> Rejection {
    Rejection::new(codes::TYPED_DATA, msg)
}

/// The domain's `chainId` must be the request's chain, and `verifyingContract` one of `allowed`.
pub fn check_domain(td: &TypedDataRequest, chain_id: u64, allowed: &[Address]) -> Verdict {
    match td.domain_chain_id() {
        Some(c) if c == chain_id => {}
        Some(c) => {
            return Err(reject(format!(
                "typed data is for chain {c}, the request for {chain_id}"
            )));
        }
        None => {
            return Err(reject(
                "typed data without a domain chainId can be replayed on any chain",
            ));
        }
    }
    match td.verifying_contract() {
        Some(v) if allowed.contains(&v) => Ok(()),
        Some(v) => Err(reject(format!(
            "typed data for {v}, which isn't one of the app's contracts"
        ))),
        None => Err(reject("typed data without a verifyingContract")),
    }
}

/// A field by dotted path (`"witness.info.swapper"`), with array indexes (`"outputs.0.token"`).
pub fn field<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.')
        .try_fold(v, |v, key| match key.parse::<usize>() {
            Ok(i) => v.get(i),
            Err(_) => v.get(key),
        })
}

pub fn field_address(v: &Value, path: &str) -> Result<Address, Rejection> {
    let f = field(v, path).ok_or_else(|| reject(format!("typed data without {path}")))?;
    parse_address(f).map_err(|_| reject(format!("{path} isn't an address")))
}

pub fn field_u256(v: &Value, path: &str) -> Result<U256, Rejection> {
    let f = field(v, path).ok_or_else(|| reject(format!("typed data without {path}")))?;
    parse_u256(f).map_err(|_| reject(format!("{path} isn't a number")))
}

pub fn field_array<'a>(v: &'a Value, path: &str) -> Result<&'a Vec<Value>, Rejection> {
    field(v, path)
        .and_then(Value::as_array)
        .ok_or_else(|| reject(format!("typed data without the {path} list")))
}

/// Every address anywhere in `v` (for blocklists).
pub fn addresses_in(v: &Value, out: &mut BTreeSet<Address>) {
    match v {
        Value::String(s) if s.len() == 42 => {
            if let Ok(a) = s.parse::<Address>() {
                out.insert(a);
            }
        }
        Value::Array(a) => a.iter().for_each(|v| addresses_in(v, out)),
        Value::Object(o) => o.values().for_each(|v| addresses_in(v, out)),
        _ => {}
    }
}

/// A Permit2 signature, by primary type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Permit2Message {
    /// `PermitSingle` / `PermitBatch`: an allowance for `spender` inside Permit2.
    Allowance {
        details: Vec<AllowanceDetails>,
        spender: Address,
        sig_deadline: U256,
    },
    /// `PermitTransferFrom` / `PermitBatchTransferFrom`, with or without a witness: a one-time
    /// transfer `spender` may execute.
    Transfer {
        permitted: Vec<(Address, U256)>,
        spender: Address,
        nonce: U256,
        deadline: U256,
        /// `witness`, for `Permit…WitnessTransferFrom`: the order the transfer is bound to.
        witness: Option<Value>,
        /// The witness's type name (the struct the `witness` field has).
        witness_type: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowanceDetails {
    pub token: Address,
    pub amount: U256,
    pub expiration: U256,
    pub nonce: U256,
}

/// Decodes typed data for Permit2 (domain `name: "Permit2"`, verifying contract Permit2).
/// `None` if it isn't Permit2's; an error if it claims to be and doesn't parse.
pub fn permit2(td: &TypedDataRequest) -> Result<Option<Permit2Message>, Rejection> {
    if td.verifying_contract() != Some(PERMIT2) {
        return Ok(None);
    }
    if td.typed.domain.name.as_deref() != Some("Permit2") {
        return Err(reject(
            "Permit2 typed data with a domain name other than Permit2",
        ));
    }
    let m = td.message();
    let details = |d: &Value| -> Result<AllowanceDetails, Rejection> {
        Ok(AllowanceDetails {
            token: field_address(d, "token")?,
            amount: field_u256(d, "amount")?,
            expiration: field_u256(d, "expiration")?,
            nonce: field_u256(d, "nonce")?,
        })
    };
    let permitted = |p: &Value| -> Result<(Address, U256), Rejection> {
        Ok((field_address(p, "token")?, field_u256(p, "amount")?))
    };
    Ok(Some(match td.primary_type() {
        "PermitSingle" => Permit2Message::Allowance {
            details: vec![details(
                field(m, "details").ok_or_else(|| reject("no details"))?,
            )?],
            spender: field_address(m, "spender")?,
            sig_deadline: field_u256(m, "sigDeadline")?,
        },
        "PermitBatch" => Permit2Message::Allowance {
            details: field_array(m, "details")?
                .iter()
                .map(details)
                .collect::<Result<_, _>>()?,
            spender: field_address(m, "spender")?,
            sig_deadline: field_u256(m, "sigDeadline")?,
        },
        t @ ("PermitTransferFrom"
        | "PermitWitnessTransferFrom"
        | "PermitBatchTransferFrom"
        | "PermitBatchWitnessTransferFrom") => {
            let permitted_field = field(m, "permitted").ok_or_else(|| reject("no permitted"))?;
            let permitted = match permitted_field {
                Value::Array(a) => a.iter().map(permitted).collect::<Result<_, _>>()?,
                p => vec![permitted(p)?],
            };
            let witness = t
                .contains("Witness")
                .then(|| m.get("witness").cloned())
                .flatten();
            if t.contains("Witness") && witness.is_none() {
                return Err(reject(format!("{t} without a witness")));
            }
            let witness_type = td.raw["types"][t]
                .as_array()
                .and_then(|props| props.iter().find(|p| p["name"] == "witness"))
                .and_then(|p| p["type"].as_str())
                .map(str::to_owned);
            Permit2Message::Transfer {
                permitted,
                spender: field_address(m, "spender")?,
                nonce: field_u256(m, "nonce")?,
                deadline: field_u256(m, "deadline")?,
                witness,
                witness_type,
            }
        }
        other => return Err(reject(format!("Permit2 typed data of type {other}"))),
    }))
}

/// Limits for Permit2 allowance signatures.
pub struct AllowanceLimits {
    /// Longest the allowance may last (`expiration - now`).
    pub max_expiration: u64,
    /// Longest the signature may stay usable (`sigDeadline - now`).
    pub max_sig_deadline: u64,
}

/// A Permit2 allowance (`PermitSingle` / `PermitBatch`) must be for an allowed spender, with a
/// bounded expiration and signature deadline. The amount isn't capped: the spender is the app's
/// own contract, which only moves tokens for the user's own transactions.
pub fn check_permit2_allowance(
    msg: &Permit2Message,
    now: u64,
    spenders: &[Address],
    limits: &AllowanceLimits,
) -> Verdict {
    let Permit2Message::Allowance {
        details,
        spender,
        sig_deadline,
    } = msg
    else {
        return Err(reject("expected a Permit2 allowance"));
    };
    if !spenders.contains(spender) {
        return Err(Rejection::new(
            codes::APPROVAL,
            format!("Permit2 allowance for {spender}, which isn't one of the app's contracts"),
        ));
    }
    crate::filters::deadline(
        now,
        *sig_deadline,
        limits.max_sig_deadline,
        "Permit2 sigDeadline",
    )?;
    for d in details {
        crate::filters::deadline(
            now,
            d.expiration,
            limits.max_expiration,
            "Permit2 expiration",
        )?;
    }
    Ok(())
}

/// An EIP-2612 `Permit(owner, spender, value, nonce, deadline)`, or DAI's
/// `Permit(holder, spender, nonce, expiry, allowed)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Erc20Permit {
    pub token: Address,
    pub owner: Address,
    pub spender: Address,
    /// `U256::MAX` for DAI's `allowed: true`.
    pub value: U256,
    pub deadline: U256,
}

pub fn erc20_permit(td: &TypedDataRequest) -> Result<Option<Erc20Permit>, Rejection> {
    if td.primary_type() != "Permit" {
        return Ok(None);
    }
    let m = td.message();
    let token = td
        .verifying_contract()
        .ok_or_else(|| reject("permit without verifyingContract"))?;
    if m.get("holder").is_some() {
        let allowed = m.get("allowed").and_then(Value::as_bool).unwrap_or(false);
        return Ok(Some(Erc20Permit {
            token,
            owner: field_address(m, "holder")?,
            spender: field_address(m, "spender")?,
            value: if allowed { U256::MAX } else { U256::ZERO },
            deadline: match field_u256(m, "expiry")? {
                // DAI: expiry 0 never expires.
                e if e.is_zero() => U256::MAX,
                e => e,
            },
        }));
    }
    Ok(Some(Erc20Permit {
        token,
        owner: field_address(m, "owner")?,
        spender: field_address(m, "spender")?,
        value: field_u256(m, "value")?,
        deadline: field_u256(m, "deadline")?,
    }))
}

/// An ERC-20 permit must be from the account, to an allowed spender, with a bounded deadline.
pub fn check_erc20_permit(
    p: &Erc20Permit,
    account: Address,
    now: u64,
    spenders: &[Address],
    max_deadline: u64,
) -> Verdict {
    if p.owner != account {
        return Err(reject(format!(
            "permit owner {} isn't your account",
            p.owner
        )));
    }
    if !p.value.is_zero() && !spenders.contains(&p.spender) {
        return Err(Rejection::new(
            codes::APPROVAL,
            format!(
                "permit for {}, which isn't one of the app's contracts",
                p.spender
            ),
        ));
    }
    crate::filters::deadline(now, p.deadline, max_deadline, "permit deadline")
}

#[cfg(test)]
mod tests {
    use {super::*, alloy::primitives::address, serde_json::json};

    const USER: Address = address!("1111111111111111111111111111111111111111");
    const ROUTER: Address = address!("66a9893cc07d91d95644aedd05d03f95e1dba8af");

    fn typed(v: Value) -> TypedDataRequest {
        TypedDataRequest {
            typed: serde_json::from_value(v.clone()).unwrap(),
            raw: v,
        }
    }

    fn permit_single(
        chain: u64,
        spender: &str,
        sig_deadline: u64,
        expiration: u64,
    ) -> TypedDataRequest {
        typed(json!({
            "types": {
                "EIP712Domain": [{"name":"name","type":"string"},{"name":"chainId","type":"uint256"},{"name":"verifyingContract","type":"address"}],
                "PermitSingle": [{"name":"details","type":"PermitDetails"},{"name":"spender","type":"address"},{"name":"sigDeadline","type":"uint256"}],
                "PermitDetails": [{"name":"token","type":"address"},{"name":"amount","type":"uint160"},{"name":"expiration","type":"uint48"},{"name":"nonce","type":"uint48"}]
            },
            "domain": {"name":"Permit2","chainId":chain,"verifyingContract":"0x000000000022D473030F116dDEE9F6B43aC78BA3"},
            "primaryType": "PermitSingle",
            "message": {
                "details": {"token":"0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48","amount":"1461501637330902918203684832716283019655932542975","expiration": expiration,"nonce":0},
                "spender": spender, "sigDeadline": sig_deadline.to_string()
            }
        }))
    }

    #[test]
    fn domain_must_match_chain_and_contract() {
        let td = permit_single(1, "0x66a9893cc07d91d95644aedd05d03f95e1dba8af", 2000, 3000);
        assert!(check_domain(&td, 1, &[PERMIT2]).is_ok());
        assert!(check_domain(&td, 10, &[PERMIT2]).is_err());
        assert!(check_domain(&td, 1, &[ROUTER]).is_err());
    }

    #[test]
    fn permit2_allowance_spender_and_windows() {
        let limits = AllowanceLimits {
            max_expiration: 30 * 86400,
            max_sig_deadline: 3600,
        };
        let ok = permit2(&permit_single(
            1,
            "0x66a9893cc07d91d95644aedd05d03f95e1dba8af",
            2000,
            5000,
        ))
        .unwrap()
        .unwrap();
        assert!(check_permit2_allowance(&ok, 1000, &[ROUTER], &limits).is_ok());
        let evil = permit2(&permit_single(
            1,
            "0x5555555555555555555555555555555555555555",
            2000,
            5000,
        ))
        .unwrap()
        .unwrap();
        assert_eq!(
            check_permit2_allowance(&evil, 1000, &[ROUTER], &limits)
                .unwrap_err()
                .code,
            codes::APPROVAL
        );
        let forever = permit2(&permit_single(
            1,
            "0x66a9893cc07d91d95644aedd05d03f95e1dba8af",
            2000,
            99_999_999,
        ))
        .unwrap()
        .unwrap();
        assert_eq!(
            check_permit2_allowance(&forever, 1000, &[ROUTER], &limits)
                .unwrap_err()
                .code,
            codes::DEADLINE
        );
    }

    #[test]
    fn eip2612_permit_owner_and_spender() {
        let td = typed(json!({
            "types": {
                "EIP712Domain": [{"name":"name","type":"string"},{"name":"version","type":"string"},{"name":"chainId","type":"uint256"},{"name":"verifyingContract","type":"address"}],
                "Permit": [{"name":"owner","type":"address"},{"name":"spender","type":"address"},{"name":"value","type":"uint256"},{"name":"nonce","type":"uint256"},{"name":"deadline","type":"uint256"}]
            },
            "domain": {"name":"USD Coin","version":"2","chainId":1,"verifyingContract":"0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"},
            "primaryType": "Permit",
            "message": {"owner": USER, "spender": "0x5555555555555555555555555555555555555555", "value": "1", "nonce": 0, "deadline": 1500}
        }));
        let p = erc20_permit(&td).unwrap().unwrap();
        assert_eq!(
            check_erc20_permit(&p, USER, 1000, &[ROUTER], 3600)
                .unwrap_err()
                .code,
            codes::APPROVAL
        );
    }

    #[test]
    fn field_paths_and_address_walk() {
        let v = json!({"a": {"b": [{"c": "0x1111111111111111111111111111111111111111"}]}});
        assert_eq!(field_address(&v, "a.b.0.c").unwrap(), USER);
        let mut set = BTreeSet::new();
        addresses_in(&v, &mut set);
        assert!(set.contains(&USER));
    }
}
