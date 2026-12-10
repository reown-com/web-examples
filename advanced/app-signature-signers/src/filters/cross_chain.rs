//! Value that leaves the chain: bridge deposits and cross-chain intents.
//!
//! Simulation only sees the source chain: the user's tokens go into the bridge or spoke
//! contract, and that's all. Where they arrive is in the calldata or the signed message
//! (destination chain id, recipient, output token, minimum output). The policy decodes those and
//! checks them with these helpers, and lists each leg in [`Inspection::cross_chain`].
//!
//! [`Inspection::cross_chain`]: crate::policy::Inspection::cross_chain

use {
    crate::policy::{CrossChainLeg, Rejection, Verdict, codes},
    alloy::primitives::{Address, B256},
};

/// An EVM address from a 32-byte recipient, if its top 12 bytes are zero.
pub fn evm_address(recipient: B256) -> Option<Address> {
    recipient.0[..12]
        .iter()
        .all(|b| *b == 0)
        .then(|| Address::from_word(recipient))
}

/// The destination must be one of `destinations` (chains the app supports), and the recipient
/// the user's own account on it (the same address: EOAs and most smart accounts are the same
/// on every EVM chain; a policy that supports per-chain smart-account addresses must say so).
pub fn check_leg(account: Address, leg: &CrossChainLeg, destinations: &[u64]) -> Verdict {
    if !destinations.contains(&leg.destination_chain) {
        return Err(Rejection::new(
            codes::CROSS_CHAIN,
            format!(
                "destination chain {} isn't one the app bridges to",
                leg.destination_chain
            ),
        ));
    }
    match evm_address(leg.recipient) {
        Some(r) if r == account => Ok(()),
        Some(r) => Err(Rejection::new(
            codes::RECIPIENT,
            format!("the destination recipient {r} isn't your account"),
        )),
        None => Err(Rejection::new(
            codes::CROSS_CHAIN,
            "the destination recipient isn't an EVM address",
        )),
    }
}

#[cfg(test)]
mod tests {
    use {super::*, alloy::primitives::address};

    const USER: Address = address!("1111111111111111111111111111111111111111");

    fn leg(chain: u64, to: Address) -> CrossChainLeg {
        CrossChainLeg {
            destination_chain: chain,
            recipient: to.into_word(),
            output_token: None,
            min_output: None,
        }
    }

    #[test]
    fn destination_chain_and_recipient() {
        assert!(check_leg(USER, &leg(10, USER), &[10, 8453]).is_ok());
        assert_eq!(
            check_leg(USER, &leg(56, USER), &[10]).unwrap_err().code,
            codes::CROSS_CHAIN
        );
        let other = address!("5555555555555555555555555555555555555555");
        assert_eq!(
            check_leg(USER, &leg(10, other), &[10]).unwrap_err().code,
            codes::RECIPIENT
        );
        let non_evm = CrossChainLeg {
            recipient: B256::repeat_byte(0xab),
            ..leg(10, USER)
        };
        assert!(check_leg(USER, &non_evm, &[10]).is_err());
    }
}
