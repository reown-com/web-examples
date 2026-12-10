//! Safe creation: `SafeProxyFactory.createProxyWithNonce` (and its chain-specific and callback
//! variants) with a `setup` initializer, as Safe{Wallet}'s "Create account" sends it. The same
//! check covers the `initCode` of a 4337 `SafeOp` that deploys the Safe.

use {
    super::{
        Options,
        abi::{ISafe, ISafeModuleSetup, ISafeProxyFactory, ISafeToL2Setup},
        addresses::Contracts,
        envelope::{SAFE_FALLBACK_HANDLER, SAFE_OWNERS, SENTINEL},
        reject,
    },
    crate::policy::{Rejection, Verdict, codes},
    alloy::{
        primitives::{Address, U256},
        sol_types::SolCall,
    },
    std::collections::BTreeSet,
};

pub const SAFE_SETUP: &str = "safe_setup_not_allowed";
/// Safe{Wallet} caps owners in its UI well below this; the Safe itself has no cap.
pub const MAX_OWNERS: usize = 50;

/// A Safe the request creates.
#[derive(Debug, Clone)]
pub struct Creation {
    pub singleton: Address,
    pub owners: Vec<Address>,
    pub threshold: U256,
    pub notes: Vec<String>,
}

/// The fallback handler a Safe is set up with, or switches to: an official handler, the 4337
/// module (which is the fallback handler of 4337 Safes), one the operator configured, or none.
pub fn check_fallback_handler(c: &Contracts, opts: &Options, h: Address) -> Verdict {
    if h == Address::ZERO
        || c.fallback_handlers.contains(&h)
        || c.module_4337(h).is_some()
        || opts.fallback_handlers.contains(&h)
    {
        Ok(())
    } else {
        Err(reject(
            SAFE_FALLBACK_HANDLER,
            format!(
                "fallback handler {h} isn't an official Safe handler: it would answer EIP-1271 signature checks for the Safe"
            ),
        ))
    }
}

/// Decodes a factory call. `data` is the calldata sent to the factory.
pub fn check(c: &Contracts, opts: &Options, data: &[u8]) -> Result<Creation, Rejection> {
    use ISafeProxyFactory::*;
    let sel: Option<[u8; 4]> = data.get(..4).map(|s| s.try_into().expect("4 bytes"));
    let malformed = |e: alloy::sol_types::Error| reject(codes::MALFORMED, format!("factory call: {e}"));
    let (singleton, initializer) = match sel {
        Some(createProxyWithNonceCall::SELECTOR) => {
            let c = createProxyWithNonceCall::abi_decode(data).map_err(malformed)?;
            (c._singleton, c.initializer)
        }
        Some(createChainSpecificProxyWithNonceCall::SELECTOR) => {
            let c = createChainSpecificProxyWithNonceCall::abi_decode(data).map_err(malformed)?;
            (c._singleton, c.initializer)
        }
        Some(createProxyWithCallbackCall::SELECTOR) => {
            let c = createProxyWithCallbackCall::abi_decode(data).map_err(malformed)?;
            if c.callback != Address::ZERO {
                return Err(reject(SAFE_SETUP, format!("creation callback {}: Safe{{Wallet}} never sets one", c.callback)));
            }
            (c._singleton, c.initializer)
        }
        _ => {
            return Err(reject(codes::SELECTOR, "a factory function Safe{Wallet} doesn't use"));
        }
    };
    let version = c
        .singleton(singleton)
        .ok_or_else(|| reject(SAFE_SETUP, format!("singleton {singleton} isn't an official Safe singleton")))?;
    if initializer.get(..4) != Some(&ISafe::setupCall::SELECTOR[..]) {
        return Err(reject(SAFE_SETUP, "the new Safe's initializer isn't setup(...)"));
    }
    let s = ISafe::setupCall::abi_decode(&initializer).map_err(malformed)?;
    let mut notes = vec![format!("create a Safe {version} with {} owners, threshold {}", s._owners.len(), s._threshold)];

    // Owners and threshold.
    if s._owners.is_empty() || s._owners.len() > MAX_OWNERS {
        return Err(reject(SAFE_OWNERS, format!("{} owners", s._owners.len())));
    }
    let mut seen = BTreeSet::new();
    for o in &s._owners {
        if *o == Address::ZERO || *o == SENTINEL || !seen.insert(*o) {
            return Err(reject(SAFE_OWNERS, format!("{o} can't be an owner (zero, sentinel or duplicate)")));
        }
    }
    if s._threshold.is_zero() || s._threshold > U256::from(s._owners.len()) {
        return Err(reject(SAFE_OWNERS, format!("threshold {} with {} owners", s._threshold, s._owners.len())));
    }

    // The setup delegatecall: none, SafeToL2Setup, or the 4337 module setup.
    if s.to == Address::ZERO {
        if !s.data.is_empty() {
            return Err(reject(SAFE_SETUP, "setup data without a target"));
        }
    } else if c.to_l2_setups.contains(&s.to) {
        let l2 = ISafeToL2Setup::setupToL2Call::abi_decode(&s.data).map_err(malformed)?.l2Singleton;
        if !c.singleton(l2).is_some_and(|v| v.ends_with("+L2")) {
            return Err(reject(SAFE_SETUP, format!("setupToL2 with {l2}, which isn't an official L2 singleton")));
        }
        notes.push(format!("use the L2 singleton {l2} on L2s"));
    } else if c.module_setups.contains(&s.to) {
        let modules = ISafeModuleSetup::enableModulesCall::abi_decode(&s.data).map_err(malformed)?.modules;
        if modules.is_empty() || modules.iter().any(|m| c.module_4337(*m).is_none()) {
            return Err(reject(SAFE_SETUP, format!("enable modules {modules:?} at creation: only the Safe 4337 module is allowed")));
        }
        notes.push(format!("enable the 4337 module {modules:?}"));
    } else {
        return Err(reject(
            SAFE_SETUP,
            format!("setup delegatecalls {}, which isn't a Safe setup library: it would run with the new Safe's storage", s.to),
        ));
    }
    check_fallback_handler(c, opts, s.fallbackHandler)?;

    // Safe{Wallet} never pays a deployment refund (its `paymentReceiver` is only an ecosystem tag).
    if !s.payment.is_zero() {
        return Err(reject(
            SAFE_SETUP,
            format!("setup pays {} of {} to {}", s.payment, s.paymentToken, s.paymentReceiver),
        ));
    }
    Ok(Creation { singleton, owners: s._owners, threshold: s._threshold, notes })
}
