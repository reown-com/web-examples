//! Pool addresses, derived rather than trusted.
//!
//! v2 pairs and v3 pools are CREATE2 deployments of Uniswap's factory: their address follows from
//! the factory, the sorted token pair (and fee), and the pool init code hash. A swap path names
//! the tokens and fees, so the policy computes the pools the swap must touch, and the
//! simulation may only move the user's tokens into those. A look-alike pool deployed by anyone
//! else has a different address. v4 pools all live inside the PoolManager singleton.

use {
    super::addresses::{Deployment, V2_INIT_CODE_HASH, V3_FEE_TIERS, V3_POOL_INIT_CODE_HASH},
    alloy::{
        primitives::{Address, U256, keccak256},
        sol_types::SolValue as _,
    },
    std::collections::BTreeSet,
};

fn sorted(a: Address, b: Address) -> (Address, Address) {
    if a < b { (a, b) } else { (b, a) }
}

pub fn v2_pair(factory: Address, a: Address, b: Address) -> Address {
    let (t0, t1) = sorted(a, b);
    let mut packed = [0u8; 40];
    packed[..20].copy_from_slice(t0.as_slice());
    packed[20..].copy_from_slice(t1.as_slice());
    factory.create2(keccak256(packed), V2_INIT_CODE_HASH)
}

pub fn v3_pool(factory: Address, a: Address, b: Address, fee: u32) -> Address {
    let (t0, t1) = sorted(a, b);
    let salt = keccak256((t0, t1, alloy::primitives::aliases::U24::from(fee)).abi_encode());
    factory.create2(salt, V3_POOL_INIT_CODE_HASH)
}

/// A v3 path: `token (20) | fee (3) | token (20) | ...`. Returns the tokens and fees.
pub fn decode_v3_path(path: &[u8]) -> Option<(Vec<Address>, Vec<u32>)> {
    if path.len() < 43 || !(path.len() - 20).is_multiple_of(23) {
        return None;
    }
    let mut tokens = vec![Address::from_slice(&path[..20])];
    let mut fees = Vec::new();
    let mut i = 20;
    while i < path.len() {
        fees.push(u32::from_be_bytes([0, path[i], path[i + 1], path[i + 2]]));
        tokens.push(Address::from_slice(&path[i + 3..i + 23]));
        i += 23;
    }
    Some((tokens, fees))
}

/// Every v2 pair and v3 pool (any standard fee tier) among `tokens`: used to recognize the pool
/// behind a position (`tokenId`) whose tokens only the simulation reveals.
pub fn candidate_pools(d: &Deployment, tokens: &BTreeSet<Address>) -> BTreeSet<Address> {
    let tokens: Vec<_> = tokens.iter().copied().collect();
    let mut out = BTreeSet::new();
    for (i, a) in tokens.iter().enumerate() {
        for b in &tokens[i + 1..] {
            if let Some(f) = d.v2_factory {
                out.insert(v2_pair(f, *a, *b));
            }
            for fee in V3_FEE_TIERS {
                out.insert(v3_pool(d.v3_factory, *a, *b, *fee));
            }
        }
    }
    out
}

/// `amount` as the Universal Router's `CONTRACT_BALANCE` sentinel (`1 << 255`): "use whatever the
/// router holds".
pub fn is_contract_balance(amount: U256) -> bool {
    amount == U256::from(1) << 255
}

#[cfg(test)]
mod tests {
    use {super::*, alloy::primitives::address};

    // Well-known mainnet pools.
    const V2_FACTORY: Address = address!("5C69bEe701ef814a2B6a3EDD4B1652CB9cc5aA6f");
    const V3_FACTORY: Address = address!("1F98431c8aD98523631AE4a59f267346ea31F984");
    const USDC: Address = address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48");
    const WETH: Address = address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2");

    #[test]
    fn computes_the_usdc_weth_pools() {
        // USDC/WETH v2 pair and the 0.05% v3 pool, as listed on Etherscan.
        assert_eq!(v2_pair(V2_FACTORY, WETH, USDC), address!("B4e16d0168e52d35CaCD2c6185b44281Ec28C9Dc"));
        assert_eq!(v3_pool(V3_FACTORY, USDC, WETH, 500), address!("88e6A0c2dDD26FEEb64F039a2c41296FcB3f5640"));
    }

    #[test]
    fn decodes_v3_paths() {
        let mut path = USDC.to_vec();
        path.extend_from_slice(&[0x00, 0x01, 0xf4]);
        path.extend_from_slice(WETH.as_slice());
        let (tokens, fees) = decode_v3_path(&path).unwrap();
        assert_eq!(tokens, vec![USDC, WETH]);
        assert_eq!(fees, vec![500]);
        assert!(decode_v3_path(&path[..42]).is_none());
    }
}
