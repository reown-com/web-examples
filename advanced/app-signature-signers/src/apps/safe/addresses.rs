//! Safe deployments, per chain. Every address is copied from Safe's own deployment registries:
//!
//! - Safe singletons, proxy factories, MultiSend / MultiSendCallOnly, fallback handlers,
//!   SignMessageLib, SafeMigration, SafeToL2Migration, SafeToL2Setup:
//!   https://github.com/safe-global/safe-deployments/tree/main/src/assets (`v1.1.1/`, `v1.2.0/`,
//!   `v1.3.0/`, `v1.4.1/`, `v1.5.0/`; each JSON's `deployments` gives the address per deployment
//!   type and `networkAddresses` says which types are on which chain).
//! - Safe4337Module, SafeModuleSetup, AddModulesLib, AllowanceModule (spending limits):
//!   https://github.com/safe-global/safe-modules-deployments/tree/main/src/assets
//!   (`safe-4337-module/v0.2.0`, `safe-4337-module/v0.3.0`, `allowance-module/v0.1.0`,
//!   `allowance-module/v0.1.1`).
//! - ERC-4337 EntryPoints v0.6 and v0.7: https://github.com/eth-infinitism/account-abstraction
//!   (releases v0.6.0 and v0.7.0), the EntryPoints Safe4337Module v0.2.0 and v0.3.0 are built for.
//!
//! Only the CREATE2 deployments that share an address across chains are listed (`canonical` and,
//! for v1.3.0, `eip155`); zkSync's own deployments aren't, so zkSync isn't a supported chain. A
//! contract missing here is refused (fail closed), never signed blind.

use {
    crate::chains::{ARBITRUM, AVALANCHE, BASE, BNB, ETHEREUM, OPTIMISM, POLYGON},
    alloy::primitives::{Address, address},
};

pub const GNOSIS: u64 = 100;

/// Chains where Safe{Wallet} runs and every contract below is deployed.
pub const CHAINS: &[u64] = &[
    ETHEREUM, OPTIMISM, BNB, GNOSIS, POLYGON, BASE, ARBITRUM, AVALANCHE,
];

/// Safe singletons (mastercopies) a proxy may delegate to, with their version.
const SINGLETONS: &[(Address, &str)] = &[
    // v1.3.0 `gnosis_safe.json` / `gnosis_safe_l2.json`, canonical and eip155.
    (address!("d9Db270c1B5E3Bd161E8c8503c55cEABeE709552"), "1.3.0"),
    (address!("69f4D1788e39c87893C980c06EdF4b7f686e2938"), "1.3.0"),
    (address!("3E5c63644E683549055b9Be8653de26E0B4CD36E"), "1.3.0+L2"),
    (address!("fb1bffC9d739B8D520DaF37dF666da4C687191EA"), "1.3.0+L2"),
    // v1.4.1 `safe.json` / `safe_l2.json`.
    (address!("41675C099F32341bf84BFc5382aF534df5C7461a"), "1.4.1"),
    (address!("29fcB43b46531BcA003ddC8FCB67FFE91900C762"), "1.4.1+L2"),
    // v1.5.0 `safe.json` / `safe_l2.json`.
    (address!("Ff51A5898e281Db6DfC7855790607438dF2ca44b"), "1.5.0"),
    (address!("EdD160fEBBD92E350D4D398fb636302fccd67C7e"), "1.5.0+L2"),
];

/// Singletons deployed only on Ethereum and Gnosis Chain: Safes created before v1.3.0.
const LEGACY_SINGLETONS: &[(Address, &str)] = &[
    // v1.1.1 `gnosis_safe.json`.
    (address!("34CfAC646f301356fAa8B21e94227e3583Fe3F5F"), "1.1.1"),
    // v1.2.0 `gnosis_safe.json`.
    (address!("6851D6fDFAfD08c0295C392436245E5bc78B0185"), "1.2.0"),
];

/// Proxy factories Safe{Wallet} creates Safes with.
const FACTORIES: &[Address] = &[
    // v1.3.0 `proxy_factory.json`, canonical and eip155.
    address!("a6B71E26C5e0845f74c812102Ca7114b6a896AB2"),
    address!("C22834581EbC8527d974F8a1c97E1bEA4EF910BC"),
    // v1.4.1 `safe_proxy_factory.json`.
    address!("4e1DCf7AD4e460CfD30791CCC4F9c8a4f820ec67"),
    // v1.5.0 `safe_proxy_factory.json`.
    address!("14F2982D601c9458F93bd70B218933A6f8165e7b"),
];

/// MultiSend: batches whose entries may themselves be delegatecalls.
const MULTI_SEND: &[Address] = &[
    // v1.3.0 `multi_send.json`, canonical and eip155.
    address!("A238CBeb142c10Ef7Ad8442C6D1f9E89e07e7761"),
    address!("998739BFdAAdde7C933B942a68053933098f9EDa"),
    // v1.4.1 `multi_send.json`.
    address!("38869bf66a61cF6bDB996A6aE40D5853Fd43B526"),
    // v1.5.0 `multi_send.json`.
    address!("218543288004CD07832472D464648173c77D7eB7"),
];

/// MultiSendCallOnly: batches of plain calls (the contract reverts on a delegatecall entry).
const MULTI_SEND_CALL_ONLY: &[Address] = &[
    // v1.3.0 `multi_send_call_only.json`, canonical and eip155.
    address!("40A2aCCbd92BCA938b02010E17A5b8929b49130D"),
    address!("A1dabEF33b3B82c7814B6D82A79e50F4AC44102B"),
    // v1.4.1 `multi_send_call_only.json`.
    address!("9641d764fc13c8B624c04430C7356C1C7C8102e2"),
    // v1.5.0 `multi_send_call_only.json`.
    address!("A83c336B20401Af773B6219BA5027174338D1836"),
];

/// SignMessageLib: on-chain message signatures (`signedMessages[hash] = 1`), by delegatecall.
const SIGN_MESSAGE_LIBS: &[Address] = &[
    // v1.3.0 `sign_message_lib.json`, canonical and eip155.
    address!("A65387F16B013cf2Af4605Ad8aA5ec25a2cbA3a2"),
    address!("98FFBBF51bb33A056B08ddf711f289936AafF717"),
    // v1.4.1 `sign_message_lib.json`.
    address!("d53cd0aB83D845Ac265BE939c57F53AD838012c9"),
    // v1.5.0 `sign_message_lib.json`.
    address!("4FfeF8222648872B3dE295Ba1e49110E61f5b5aa"),
];

/// SafeMigration: Safe{Wallet}'s "update Safe" for v1.3.0+ Safes, by delegatecall.
const MIGRATIONS: &[Address] = &[
    // v1.4.1 `safe_migration.json`.
    address!("526643F69b81B008F46d95CD5ced5eC0edFFDaC6"),
    // v1.5.0 `safe_migration.json`.
    address!("6439e7ABD8Bb915A5263094784C5CF561c4172AC"),
];

/// SafeToL2Migration: moves an L1 singleton Safe (or a v1.1.1 Safe) to the L2 singleton.
const TO_L2_MIGRATIONS: &[Address] = &[
    // v1.4.1 `safe_to_l2_migration.json`.
    address!("fF83F6335d8930cBad1c0D439A841f01888D9f69"),
];

/// SafeToL2Setup: called by `setup` at creation, switches to the L2 singleton on L2s.
const TO_L2_SETUPS: &[Address] = &[
    // v1.4.1 `safe_to_l2_setup.json`.
    address!("BD89A1CE4DDe368FFAB0eC35506eEcE0b1fFdc54"),
    // v1.5.0 `safe_to_l2_setup.json`.
    address!("900C7589200010D6C6eCaaE5B06EBe653bc2D82a"),
];

/// Fallback handlers Safe{Wallet} sets. A fallback handler answers `isValidSignature` (EIP-1271)
/// for the Safe, so a handler outside this list could forge the Safe's signatures.
const FALLBACK_HANDLERS: &[Address] = &[
    // v1.3.0 `compatibility_fallback_handler.json`, canonical and eip155.
    address!("f48f2B2d2a534e402487b3ee7C18c33Aec0Fe5e4"),
    address!("017062a1dE2FE6b99BE3d9d37841FeD19F573804"),
    // v1.4.1 `compatibility_fallback_handler.json`.
    address!("fd0732Dc9E303f09fCEf3a7388Ad10A83459Ec99"),
    // v1.5.0 `compatibility_fallback_handler.json`, `extensible_fallback_handler.json`,
    // `token_callback_handler.json`.
    address!("3EfCBb83A4A7AfcB4F68D501E2c2203a38be77f4"),
    address!("85a8ca358D388530ad0fB95D0cb89Dd44Fc242c3"),
    address!("54e86d004d71a8D2112ec75FaCE57D730b0433F3"),
];

/// Libraries `setup` may delegatecall to enable the 4337 module at creation.
const MODULE_SETUPS: &[Address] = &[
    // safe-4337-module v0.3.0 `safe-module-setup.json`.
    address!("2dd68b007B46fBe91B9A7c3EDa5A7a1063cB5b47"),
    // safe-4337-module v0.2.0 `add-modules-lib.json`.
    address!("8EcD4ec46D4D2a6B64fE960B3D64e8B94B2234eb"),
];

/// ERC-4337 EntryPoint v0.6, for Safe4337Module v0.2.0.
pub const ENTRY_POINT_V06: Address = address!("5FF137D4b0FDCD49DcA30c7CF57E578a026d2789");
/// ERC-4337 EntryPoint v0.7, for Safe4337Module v0.3.0.
pub const ENTRY_POINT_V07: Address = address!("0000000071727De22E5E9d8BAf0edAc6f37da032");

/// Safe4337Module versions: the module (also the Safe's fallback handler) and its EntryPoint.
const MODULES_4337: &[(Address, Address)] = &[
    // safe-4337-module v0.2.0 `safe-4337-module.json`.
    (
        address!("a581c4A4DB7175302464fF3C06380BC3270b4037"),
        ENTRY_POINT_V06,
    ),
    // safe-4337-module v0.3.0 `safe-4337-module.json`.
    (
        address!("75cf11467937ce3F2f357CE24ffc3DBF8fD5c226"),
        ENTRY_POINT_V07,
    ),
];

/// AllowanceModule (Safe{Wallet}'s spending limits), per chain: v0.1.0 and v0.1.1 aren't on
/// every chain, and v0.1.0 has a second address on Polygon and Avalanche.
fn allowance_modules(chain_id: u64) -> Vec<Address> {
    const V010: Address = address!("CFbFaC74C26F8647cBDb8c5caf80BB5b32E43134");
    const V010_ALT: Address = address!("1Fb403834C911eB98d56E74F5182b0d64C3b3b4D");
    const V011: Address = address!("AA46724893dedD72658219405185Fb0Fc91e091C");
    match chain_id {
        ETHEREUM | BNB => vec![V010],
        OPTIMISM | ARBITRUM => vec![V011],
        GNOSIS | BASE => vec![V010, V011],
        POLYGON => vec![V010_ALT, V011],
        AVALANCHE => vec![V010_ALT],
        _ => vec![],
    }
}

/// Every Safe contract the policy knows on one chain.
#[derive(Debug, Clone)]
pub struct Contracts {
    pub chain_id: u64,
    pub singletons: Vec<(Address, &'static str)>,
    pub factories: Vec<Address>,
    pub multi_send: Vec<Address>,
    pub multi_send_call_only: Vec<Address>,
    pub sign_message_libs: Vec<Address>,
    pub migrations: Vec<Address>,
    pub to_l2_migrations: Vec<Address>,
    pub to_l2_setups: Vec<Address>,
    pub fallback_handlers: Vec<Address>,
    pub module_setups: Vec<Address>,
    /// `(module, entry point)`.
    pub modules_4337: Vec<(Address, Address)>,
    pub allowance_modules: Vec<Address>,
}

impl Contracts {
    pub fn singleton(&self, a: Address) -> Option<&'static str> {
        self.singletons
            .iter()
            .find(|(s, _)| *s == a)
            .map(|(_, v)| *v)
    }

    pub fn is_multi_send(&self, a: Address) -> bool {
        self.multi_send.contains(&a) || self.multi_send_call_only.contains(&a)
    }

    pub fn module_4337(&self, a: Address) -> Option<Address> {
        self.modules_4337
            .iter()
            .find(|(m, _)| *m == a)
            .map(|(_, ep)| *ep)
    }

    /// Contracts a Safe may delegatecall into during a transaction: its singleton and the
    /// libraries Safe{Wallet} uses (batches, message signing, upgrades, setup).
    pub fn delegate_targets(&self) -> Vec<Address> {
        let mut v: Vec<Address> = self.singletons.iter().map(|(a, _)| *a).collect();
        v.extend(&self.multi_send);
        v.extend(&self.multi_send_call_only);
        v.extend(&self.sign_message_libs);
        v.extend(&self.migrations);
        v.extend(&self.to_l2_migrations);
        v.extend(&self.to_l2_setups);
        v.extend(&self.module_setups);
        v
    }

    /// Safe infrastructure: never the target of a plain call from a Safe transaction, except
    /// through the paths the policy decodes.
    pub fn infrastructure(&self) -> Vec<Address> {
        let mut v = self.delegate_targets();
        v.extend(&self.factories);
        v.extend(&self.fallback_handlers);
        v.extend(self.modules_4337.iter().map(|(m, _)| *m));
        v
    }
}

/// The Safe contracts on `chain_id`, or `None` if Safe{Wallet} isn't supported there.
pub fn contracts(chain_id: u64) -> Option<Contracts> {
    if !CHAINS.contains(&chain_id) {
        return None;
    }
    let mut singletons = SINGLETONS.to_vec();
    if matches!(chain_id, ETHEREUM | GNOSIS) {
        singletons.extend(LEGACY_SINGLETONS);
    }
    // safe-modules-deployments lists the 4337 module and its setup library on every chain here
    // but Avalanche.
    let (modules_4337, module_setups) = if chain_id == AVALANCHE {
        (vec![], vec![])
    } else {
        (MODULES_4337.to_vec(), MODULE_SETUPS.to_vec())
    };
    Some(Contracts {
        chain_id,
        singletons,
        factories: FACTORIES.to_vec(),
        multi_send: MULTI_SEND.to_vec(),
        multi_send_call_only: MULTI_SEND_CALL_ONLY.to_vec(),
        sign_message_libs: SIGN_MESSAGE_LIBS.to_vec(),
        migrations: MIGRATIONS.to_vec(),
        to_l2_migrations: TO_L2_MIGRATIONS.to_vec(),
        to_l2_setups: TO_L2_SETUPS.to_vec(),
        fallback_handlers: FALLBACK_HANDLERS.to_vec(),
        module_setups,
        modules_4337,
        allowance_modules: allowance_modules(chain_id),
    })
}
