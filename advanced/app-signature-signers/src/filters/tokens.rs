//! Token calls in calldata: approvals (ERC-20 `approve` / `increaseAllowance`, ERC-721
//! `approve`, ERC-721 / ERC-1155 `setApprovalForAll`), Permit2's own `approve`, and wrapping
//! native tokens.
//!
//! Approvals are the most abused signature in phishing: an approval to an attacker's spender is
//! a drain waiting to happen. The rule here: granting anything to a spender that isn't one of the
//! app's contracts is refused; revoking (zero amount, `false`, the zero address) is always fine.

use {
    crate::{
        abi::{IERC20, IERC721, IPermit2, IWETH9},
        chains::PERMIT2,
        policy::{Rejection, codes},
        request::Call,
    },
    alloy::{
        primitives::{Address, U256},
        sol_types::SolCall,
    },
    std::collections::BTreeSet,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenApproval {
    /// ERC-20 `approve` / `increaseAllowance`, or ERC-721 `approve` (same selector: `amount` is
    /// then the token id; the policy can't tell them apart from calldata alone).
    Approve {
        token: Address,
        spender: Address,
        amount: U256,
    },
    /// ERC-721 / ERC-1155 `setApprovalForAll`.
    ForAll {
        collection: Address,
        operator: Address,
        approved: bool,
    },
    /// Permit2 `approve(token, spender, amount, expiration)`.
    Permit2 {
        token: Address,
        spender: Address,
        amount: U256,
        expiration: u64,
    },
}

impl TokenApproval {
    pub fn spender(&self) -> Address {
        match self {
            Self::Approve { spender, .. } | Self::Permit2 { spender, .. } => *spender,
            Self::ForAll { operator, .. } => *operator,
        }
    }

    /// Whether it grants anything.
    pub fn grants(&self) -> bool {
        match self {
            Self::Approve {
                amount, spender, ..
            } => !amount.is_zero() && *spender != Address::ZERO,
            Self::ForAll { approved, .. } => *approved,
            Self::Permit2 { amount, .. } => !amount.is_zero(),
        }
    }
}

/// Decodes `call` if it's an approval; `None` if it isn't one.
pub fn decode_approval(call: &Call) -> Option<TokenApproval> {
    let sel = call.selector()?;
    if sel == IERC20::approveCall::SELECTOR {
        let c = IERC20::approveCall::abi_decode(&call.data).ok()?;
        return Some(TokenApproval::Approve {
            token: call.to,
            spender: c.spender,
            amount: c.amount,
        });
    }
    if sel == IERC20::increaseAllowanceCall::SELECTOR {
        let c = IERC20::increaseAllowanceCall::abi_decode(&call.data).ok()?;
        return Some(TokenApproval::Approve {
            token: call.to,
            spender: c.spender,
            amount: c.addedValue,
        });
    }
    if sel == IERC721::setApprovalForAllCall::SELECTOR {
        let c = IERC721::setApprovalForAllCall::abi_decode(&call.data).ok()?;
        return Some(TokenApproval::ForAll {
            collection: call.to,
            operator: c.operator,
            approved: c.approved,
        });
    }
    if call.to == PERMIT2 && sel == IPermit2::approveCall::SELECTOR {
        let c = IPermit2::approveCall::abi_decode(&call.data).ok()?;
        return Some(TokenApproval::Permit2 {
            token: c.token,
            spender: c.spender,
            amount: U256::from(c.amount),
            expiration: c.expiration.to::<u64>(),
        });
    }
    None
}

/// If `call` is an approval, it must grant only to `spenders` (revocations always pass).
/// Returns the approval, or `None` when the call isn't one.
pub fn check_approval(
    call: &Call,
    spenders: &BTreeSet<Address>,
) -> Result<Option<TokenApproval>, Rejection> {
    let Some(a) = decode_approval(call) else {
        return Ok(None);
    };
    crate::filters::no_value(call)?;
    if a.grants() && !spenders.contains(&a.spender()) {
        return Err(Rejection::new(
            codes::APPROVAL,
            format!(
                "approval to {} isn't to one of the app's contracts",
                a.spender()
            ),
        ));
    }
    Ok(Some(a))
}

/// Permit2 calls that only take permissions away: `lockdown`, `invalidateNonces`,
/// `invalidateUnorderedNonces`. Safe to sign for anyone.
pub fn is_permit2_revocation(call: &Call) -> bool {
    call.to == PERMIT2
        && call.selector().is_some_and(|s| {
            s == IPermit2::lockdownCall::SELECTOR
                || s == IPermit2::invalidateNoncesCall::SELECTOR
                || s == IPermit2::invalidateUnorderedNoncesCall::SELECTOR
        })
}

/// Wrapping or unwrapping the chain's native token with `deposit()` / `withdraw(uint256)`.
pub enum Wrap {
    Deposit(U256),
    Withdraw(U256),
}

pub fn decode_wrap(call: &Call, wrapped_native: Address) -> Option<Wrap> {
    if call.to != wrapped_native {
        return None;
    }
    let sel = call.selector()?;
    if sel == IWETH9::depositCall::SELECTOR && call.data.len() == 4 {
        return Some(Wrap::Deposit(call.value));
    }
    if sel == IWETH9::withdrawCall::SELECTOR && call.value.is_zero() {
        return IWETH9::withdrawCall::abi_decode(&call.data)
            .ok()
            .map(|c| Wrap::Withdraw(c.wad));
    }
    None
}

#[cfg(test)]
mod tests {
    use {super::*, alloy::primitives::address};

    const TOKEN: Address = address!("3333333333333333333333333333333333333333");
    const GOOD: Address = address!("4444444444444444444444444444444444444444");
    const EVIL: Address = address!("5555555555555555555555555555555555555555");

    fn call(to: Address, data: Vec<u8>) -> Call {
        Call {
            to,
            data: data.into(),
            value: U256::ZERO,
        }
    }

    #[test]
    fn unlimited_approval_only_to_app_spenders() {
        let spenders = BTreeSet::from([GOOD]);
        let ok = call(
            TOKEN,
            IERC20::approveCall {
                spender: GOOD,
                amount: U256::MAX,
            }
            .abi_encode(),
        );
        assert!(check_approval(&ok, &spenders).unwrap().is_some());
        let bad = call(
            TOKEN,
            IERC20::approveCall {
                spender: EVIL,
                amount: U256::MAX,
            }
            .abi_encode(),
        );
        assert_eq!(
            check_approval(&bad, &spenders).unwrap_err().code,
            codes::APPROVAL
        );
        let revoke = call(
            TOKEN,
            IERC20::approveCall {
                spender: EVIL,
                amount: U256::ZERO,
            }
            .abi_encode(),
        );
        assert!(check_approval(&revoke, &spenders).is_ok());
    }

    #[test]
    fn set_approval_for_all_needs_an_app_operator() {
        let spenders = BTreeSet::from([GOOD]);
        let bad = call(
            TOKEN,
            IERC721::setApprovalForAllCall {
                operator: EVIL,
                approved: true,
            }
            .abi_encode(),
        );
        assert!(check_approval(&bad, &spenders).is_err());
        let revoke = call(
            TOKEN,
            IERC721::setApprovalForAllCall {
                operator: EVIL,
                approved: false,
            }
            .abi_encode(),
        );
        assert!(check_approval(&revoke, &spenders).is_ok());
    }

    #[test]
    fn permit2_approve_and_revocations() {
        let spenders = BTreeSet::from([GOOD]);
        let bad = call(
            PERMIT2,
            IPermit2::approveCall {
                token: TOKEN,
                spender: EVIL,
                amount: alloy::primitives::U160::MAX,
                expiration: alloy::primitives::aliases::U48::from(1),
            }
            .abi_encode(),
        );
        assert!(check_approval(&bad, &spenders).is_err());
        let lockdown = call(
            PERMIT2,
            IPermit2::lockdownCall { approvals: vec![] }.abi_encode(),
        );
        assert!(is_permit2_revocation(&lockdown));
    }

    #[test]
    fn non_approvals_pass_through() {
        let t = call(
            TOKEN,
            IERC20::transferCall {
                to: EVIL,
                amount: U256::from(1),
            }
            .abi_encode(),
        );
        assert_eq!(check_approval(&t, &BTreeSet::new()).unwrap(), None);
    }
}
