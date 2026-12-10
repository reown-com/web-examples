//! EigenLayer core deployment on Ethereum mainnet (protocol v1.13.x).
//!
//! Source: the "Current Deployment Contracts → Mainnet Ethereum" table in
//! https://github.com/Layr-Labs/eigenlayer-contracts/blob/main/README.md (proxy addresses), and the
//! EigenPod CREATE2 init code from
//! https://github.com/Layr-Labs/eigenlayer-contracts/blob/main/src/contracts/pods/EigenPodManagerStorage.sol
//! (`beaconProxyBytecode`). Each was cross-checked on-chain: `StrategyManager.delegation()`,
//! `EigenPodManager.eigenPodBeacon()`, `strategy.underlyingToken()`,
//! `StrategyManager.strategyIsWhitelistedForDeposit(strategy)`, `EigenPodManager.getPod(owner)`.
//!
//! EigenLayer's core protocol (deposits, delegation, withdrawals, pods, rewards) exists only on
//! Ethereum mainnet. Base only hosts the multichain verification contracts, which no staker uses.

use alloy::primitives::{Address, B256, address, b256};

pub const CHAINS: &[u64] = &[crate::chains::ETHEREUM];

/// DelegationManager (proxy).
pub const DELEGATION_MANAGER: Address = address!("39053D51B77DC0d36036Fc1fCc8Cb819df8Ef37A");
/// StrategyManager (proxy).
pub const STRATEGY_MANAGER: Address = address!("858646372CC42E1A627fcE94aa7A7033e7CF075A");
/// EigenPodManager (proxy).
pub const EIGEN_POD_MANAGER: Address = address!("91E677b07F7AF907ec9a428aafA9fc14a0d3A338");
/// RewardsCoordinator (proxy).
pub const REWARDS_COORDINATOR: Address = address!("7750d328b314EfFa365A0402CcfD489B80B0adda");
/// EigenPod beacon (`EigenPodManager.eigenPodBeacon()`).
pub const EIGEN_POD_BEACON: Address = address!("5a2a4F2F3C18f09179B6703e63D9eDD165909073");
/// EIGEN token (proxy): wraps bEIGEN 1:1 (`wrap` / `unwrap`).
pub const EIGEN: Address = address!("ec53bf9167f50cdeb3ae105f56099aaab9061f83");
/// Backing Eigen (bEIGEN), the EIGEN strategy's underlying token.
pub const BEIGEN: Address = address!("83E9115d334D248Ce39a6f36144aEaB5b3456e75");
/// The virtual strategy for native (beacon chain) ETH shares. Not a contract.
pub const BEACON_CHAIN_ETH_STRATEGY: Address = address!("beaC0eeEeeeeEEeEeEEEEeeEEeEeeeEeeEEBEaC0");
/// EigenPodManager's `keccak256(beaconProxyBytecode ++ abi.encode(EIGEN_POD_BEACON, ""))`: a
/// pod's address is `CREATE2(EigenPodManager, salt = owner, this hash)`.
pub const EIGEN_POD_INIT_CODE_HASH: B256 =
    b256!("71d434908b1e0680c8d79f8e54ab2bf022aab159b5c87073bd081eba22f779b3");
/// The beacon chain deposit contract (EIP-6110 / ethereum.org staking deposit contract).
pub const BEACON_DEPOSIT_CONTRACT: Address = address!("00000000219ab540356cBB839Cbe05303d7705Fa");
/// EIP-7002 withdrawal request predeploy, as `EigenPod.WITHDRAWAL_REQUEST_ADDRESS`.
pub const WITHDRAWAL_REQUEST_PREDEPLOY: Address = address!("00000961Ef480Eb55e80D19ad83579A64c007002");
/// EIP-7251 consolidation request predeploy, as `EigenPod.CONSOLIDATION_REQUEST_ADDRESS`.
pub const CONSOLIDATION_REQUEST_PREDEPLOY: Address = address!("0000BBdDc7CE488642fb579F8B00f3a590007251");

/// The strategies listed in the README: the LST strategies whitelisted outside the
/// `StrategyFactory`, and the EIGEN strategy, with their underlying token (`underlyingToken()`).
/// Strategies the `StrategyFactory` deployed later for other tokens aren't listed: a deposit into
/// one is signed only after the simulation shows the StrategyManager accepted it (see `mod.rs`).
pub const STRATEGIES: &[(&str, Address, Address)] = &[
    ("cbETH", address!("54945180dB7943c0ed0FEE7EdaB2Bd24620256bc"), address!("Be9895146f7AF43049ca1c1AE358B0541Ea49704")),
    ("stETH", address!("93c4b944D05dfe6df7645A86cd2206016c51564D"), address!("ae7ab96520DE3A18E5e111B5EaAb095312D7fE84")),
    ("rETH", address!("1BeE69b7dFFfA4E2d53C2a2Df135C388AD25dCD2"), address!("ae78736Cd615f374D3085123A210448E74Fc6393")),
    ("ETHx", address!("9d7eD45EE2E8FC5482fa2428f15C971e6369011d"), address!("A35b1B31Ce002FBF2058D22F30f95D405200A15b")),
    ("ankrETH", address!("13760F50a9d7377e4F20CB8CF9e4c26586c658ff"), address!("E95A203B1a91a908F9B9CE46459d101078c2c3cb")),
    ("OETH", address!("a4C637e0F704745D182e4D38cAb7E7485321d059"), address!("856c4Efb76C1D1AE02e20CEB03A2A6a08b0b8dC3")),
    ("osETH", address!("57ba429517c3473B6d34CA9aCd56c0e735b94c02"), address!("f1C9acDc66974dFB6dEcB12aA385b9cD01190E38")),
    ("swETH", address!("0Fe4F44beE93503346A3Ac9EE5A26b130a5796d6"), address!("f951E335afb289353dc249e82926178EaC7DEd78")),
    ("wBETH", address!("7CA911E83dabf90C90dD3De5411a10F1A6112184"), address!("a2E3356610840701BDf5611a53974510Ae27E2e1")),
    ("sfrxETH", address!("8CA7A5d6f3acd3A7A8bC468a8CD0FB14B6BD28b6"), address!("ac3E018457B222d93114458476f3E3416Abbe38F")),
    ("lsETH", address!("Ae60d8180437b5C34bB956822ac2710972584473"), address!("8c1BEd5b9a0928467c9B1341Da1D7BD5e10b6549")),
    ("mETH", address!("298aFB19A105D59E74658C4C334Ff360BadE6dd2"), address!("d5F7838F5C461fefF7FE49ea5ebaF7728bB0ADfa")),
    // EigenStrategy: underlying bEIGEN, also accepts EIGEN (unwrapped on deposit).
    ("EIGEN", address!("aCB55C530Acdb2849e6d4f36992Cd8c9D50ED8F7"), BEIGEN),
];

pub const EIGEN_STRATEGY: Address = address!("aCB55C530Acdb2849e6d4f36992Cd8c9D50ED8F7");

/// The tokens a listed strategy accepts, or `None` for a strategy not listed here.
pub fn strategy_tokens(strategy: Address) -> Option<Vec<Address>> {
    if strategy == EIGEN_STRATEGY {
        return Some(vec![BEIGEN, EIGEN]);
    }
    STRATEGIES
        .iter()
        .find(|(_, s, _)| *s == strategy)
        .map(|(_, _, t)| vec![*t])
}

/// The EigenPod `owner` has, or would get: `EigenPodManager.getPod(owner)`, computed offline.
pub fn eigen_pod(owner: Address) -> Address {
    EIGEN_POD_MANAGER.create2(owner.into_word(), EIGEN_POD_INIT_CODE_HASH)
}

/// Every EigenLayer contract a staker's request may move value into or approve.
pub fn core() -> [Address; 4] {
    [STRATEGY_MANAGER, DELEGATION_MANAGER, EIGEN_POD_MANAGER, REWARDS_COORDINATOR]
}
