//! Shared filters. Every app policy composes these; none of them is app-specific.
//!
//! - this module: chain, contract, selector, recipient, value and deadline checks;
//! - [`tokens`]: ERC-20 / ERC-721 / ERC-1155 approvals in calldata (`approve`,
//!   `increaseAllowance`, `setApprovalForAll`) and Permit2 / wrapped-native calls;
//! - [`typed_data`]: EIP-712 domain checks, Permit2 and EIP-2612 permits, address walking;
//! - [`flows`]: the simulation checks (who gains, who loses, approvals granted);
//! - [`cross_chain`]: destination chain and recipient of value that leaves the chain;
//! - [`blocklist`]: addresses never signed for.

pub mod blocklist;
pub mod cross_chain;
pub mod flows;
pub mod tokens;
pub mod typed_data;

use {
    crate::{
        policy::{Rejection, Verdict, codes},
        request::Call,
    },
    alloy::primitives::{Address, U256},
};

/// The request's chain must be one of `allowed`.
pub fn chain(chain_id: u64, allowed: &[u64]) -> Verdict {
    if allowed.contains(&chain_id) {
        Ok(())
    } else {
        Err(Rejection::new(
            codes::CHAIN,
            format!("chain {chain_id} isn't one this app uses"),
        ))
    }
}

/// `to` must be one of `allowed` (the app's contracts on this chain).
pub fn contract(to: Address, allowed: &[Address]) -> Verdict {
    if allowed.contains(&to) {
        Ok(())
    } else {
        Err(Rejection::new(
            codes::CONTRACT,
            format!("{to} isn't one of the app's contracts on this chain"),
        ))
    }
}

/// The call's selector must be one of `allowed`.
pub fn selector(call: &Call, allowed: &[[u8; 4]]) -> Verdict {
    match call.selector() {
        Some(s) if allowed.contains(&s) => Ok(()),
        Some(s) => Err(Rejection::new(
            codes::SELECTOR,
            format!(
                "selector 0x{} isn't allowed on {}",
                alloy::hex::encode(s),
                call.to
            ),
        )),
        None => Err(Rejection::new(
            codes::SELECTOR,
            format!("a call to {} without a function selector", call.to),
        )),
    }
}

/// `recipient` must be the account itself or one of `also`.
pub fn recipient(account: Address, recipient: Address, also: &[Address], what: &str) -> Verdict {
    if recipient == account || also.contains(&recipient) {
        Ok(())
    } else {
        Err(Rejection::new(
            codes::RECIPIENT,
            format!("{what} {recipient} isn't your account"),
        ))
    }
}

/// The call sends no native value.
pub fn no_value(call: &Call) -> Verdict {
    if call.value.is_zero() {
        Ok(())
    } else {
        Err(Rejection::new(
            codes::VALUE,
            format!(
                "the call to {} sends {} wei it shouldn't",
                call.to, call.value
            ),
        ))
    }
}

/// The call sends at most `max` wei.
pub fn value_at_most(call: &Call, max: U256) -> Verdict {
    if call.value <= max {
        Ok(())
    } else {
        Err(Rejection::new(
            codes::VALUE,
            format!("the call sends {} wei, more than {max}", call.value),
        ))
    }
}

/// `deadline` (unix seconds) must be in the future and at most `max_ahead` seconds away.
pub fn deadline(now: u64, deadline: U256, max_ahead: u64, what: &str) -> Verdict {
    let now = U256::from(now);
    if deadline <= now {
        return Err(Rejection::new(
            codes::DEADLINE,
            format!("{what} {deadline} has passed"),
        ));
    }
    if deadline > now + U256::from(max_ahead) {
        return Err(Rejection::new(
            codes::DEADLINE,
            format!("{what} {deadline} is more than {max_ahead}s ahead"),
        ));
    }
    Ok(())
}

/// Whether `amount` is an "unlimited" approval: the type's max, or anything at least 2^128.
pub fn is_unlimited(amount: U256) -> bool {
    amount >= (U256::from(1) << 128)
}

/// Selector of a Solidity signature, for allowlists.
pub const fn sel(s: alloy::primitives::Selector) -> [u8; 4] {
    s.0
}

#[cfg(test)]
mod tests {
    use {super::*, alloy::primitives::address};

    const A: Address = address!("1111111111111111111111111111111111111111");
    const B: Address = address!("2222222222222222222222222222222222222222");

    #[test]
    fn chain_and_contract_allowlists() {
        assert!(chain(1, &[1, 10]).is_ok());
        assert_eq!(chain(56, &[1]).unwrap_err().code, codes::CHAIN);
        assert!(contract(A, &[A]).is_ok());
        assert_eq!(contract(B, &[A]).unwrap_err().code, codes::CONTRACT);
    }

    #[test]
    fn selectors() {
        let call = Call {
            to: A,
            data: vec![1, 2, 3, 4, 5].into(),
            value: U256::ZERO,
        };
        assert!(selector(&call, &[[1, 2, 3, 4]]).is_ok());
        assert!(selector(&call, &[[9, 9, 9, 9]]).is_err());
        let empty = Call {
            to: A,
            data: Default::default(),
            value: U256::ZERO,
        };
        assert!(selector(&empty, &[[1, 2, 3, 4]]).is_err());
    }

    #[test]
    fn recipients() {
        assert!(recipient(A, A, &[], "recipient").is_ok());
        assert!(recipient(A, B, &[B], "recipient").is_ok());
        assert_eq!(
            recipient(A, B, &[], "recipient").unwrap_err().code,
            codes::RECIPIENT
        );
    }

    #[test]
    fn values() {
        let call = Call {
            to: A,
            data: Default::default(),
            value: U256::from(5),
        };
        assert!(no_value(&call).is_err());
        assert!(value_at_most(&call, U256::from(5)).is_ok());
        assert!(value_at_most(&call, U256::from(4)).is_err());
    }

    #[test]
    fn deadlines() {
        assert!(deadline(100, U256::from(150), 60, "deadline").is_ok());
        assert!(deadline(100, U256::from(100), 60, "deadline").is_err());
        assert!(deadline(100, U256::from(161), 60, "deadline").is_err());
    }

    #[test]
    fn unlimited() {
        assert!(is_unlimited(U256::MAX));
        assert!(is_unlimited((U256::from(1) << 160) - U256::from(1)));
        assert!(!is_unlimited(U256::from(10u64.pow(18))));
    }
}
