//! EigenLayer restaking (app.eigenlayer.xyz), Ethereum mainnet.
//!
//! What a staker's wallet is asked for, and how each is checked:
//!
//! | Request | Rules |
//! |---|---|
//! | ERC-20 `approve(StrategyManager, amount)` | spender is the StrategyManager (bEIGEN may also approve EIGEN, to wrap) |
//! | StrategyManager `depositIntoStrategy(strategy, token, amount)` | a listed strategy takes only its underlying token; an unlisted one must be accepted by the StrategyManager in the simulation (whitelist); you lose at most `amount` of `token` |
//! | StrategyManager `depositIntoStrategyWithSignature` | `staker` is you; same rules |
//! | EIP-712 `Deposit` (StrategyManager) | `staker` is you; a listed strategy and its token; expiry at most an hour away |
//! | DelegationManager `delegateTo` / `redelegate` | the operator is in `EIGENLAYER_OPERATORS` when that is set; registration is proven by the simulation |
//! | DelegationManager `undelegate(staker)` | `staker` is you |
//! | DelegationManager `queueWithdrawals` | strategies and shares match; the (ignored) withdrawer is you or zero |
//! | DelegationManager `completeQueuedWithdrawal(s)` | `staker` and `withdrawer` are you; tokens match listed strategies |
//! | EigenPodManager `createPod()` | none: the pod is yours by construction |
//! | EigenPod `startCheckpoint`, `verifyWithdrawalCredentials`, `verifyCheckpointProofs`, `requestWithdrawal`, `requestConsolidation`, `recoverTokens`, `setProofSubmitter` | the pod is your own (CREATE2 from the EigenPodManager); fees capped; recovered tokens and the proof submitter are you |
//! | RewardsCoordinator `processClaim(s)` | `recipient` is you |
//! | RewardsCoordinator `setClaimerFor(claimer)` | the claimer is you, zero, or in `EIGENLAYER_CLAIMERS` |
//! | EIGEN `wrap` / `unwrap` | the EIGEN token contract only |
//!
//! Refused on purpose: `EigenPodManager.stake` (the deposit's validator key can't be tied to the
//! pod, see `guarantees/eigenlayer.md`), operator and AVS functions, `personal_sign`.
//!
//! Configuration:
//! - `EIGENLAYER_OPERATORS`: if set, the only operators you may delegate to;
//! - `EIGENLAYER_CLAIMERS`: addresses, besides you, you may make your rewards claimer;
//! - `EIGENLAYER_PROOF_SUBMITTERS`: addresses, besides you, you may make your pod's proof
//!   submitter (a proof service).

pub mod addresses;

use {
    crate::{
        filters::{self, flows, tokens, typed_data},
        policy::{AppPolicy, Inspection, Rejection, Verdict, codes},
        request::{Action, Call, Request, TypedDataRequest},
        simulate::{Asset, SimulationResult},
    },
    addresses::*,
    alloy::{
        primitives::{Address, U256},
        sol,
        sol_types::SolCall,
    },
    std::{collections::BTreeSet, str::FromStr, sync::Arc},
};

sol! {
    struct SignatureWithExpiry {
        bytes signature;
        uint256 expiry;
    }

    struct QueuedWithdrawalParams {
        address[] strategies;
        uint256[] depositShares;
        address deprecatedWithdrawer;
    }

    struct Withdrawal {
        address staker;
        address delegatedTo;
        address withdrawer;
        uint256 nonce;
        uint32 startBlock;
        address[] strategies;
        uint256[] scaledShares;
    }

    struct EarnerTreeMerkleLeaf {
        address earner;
        bytes32 earnerTokenRoot;
    }

    struct TokenTreeMerkleLeaf {
        address token;
        uint256 cumulativeEarnings;
    }

    struct RewardsMerkleClaim {
        uint32 rootIndex;
        uint32 earnerIndex;
        bytes earnerTreeProof;
        EarnerTreeMerkleLeaf earnerLeaf;
        uint32[] tokenIndices;
        bytes[] tokenTreeProofs;
        TokenTreeMerkleLeaf[] tokenLeaves;
    }

    struct StateRootProof {
        bytes32 beaconStateRoot;
        bytes proof;
    }

    struct BalanceContainerProof {
        bytes32 balanceContainerRoot;
        bytes proof;
    }

    struct BalanceProof {
        bytes32 pubkeyHash;
        bytes32 balanceRoot;
        bytes proof;
    }

    struct ConsolidationRequest {
        bytes srcPubkey;
        bytes targetPubkey;
    }

    struct WithdrawalRequest {
        bytes pubkey;
        uint64 amountGwei;
    }

    /// https://github.com/Layr-Labs/eigenlayer-contracts/blob/main/src/contracts/interfaces/IStrategyManager.sol
    interface IStrategyManager {
        function depositIntoStrategy(address strategy, address token, uint256 amount) external returns (uint256);
        function depositIntoStrategyWithSignature(address strategy, address token, uint256 amount, address staker, uint256 expiry, bytes signature) external returns (uint256);
    }

    /// The call the StrategyManager makes into a strategy it has whitelisted.
    interface IStrategy {
        function deposit(address token, uint256 amount) external returns (uint256);
    }

    /// https://github.com/Layr-Labs/eigenlayer-contracts/blob/main/src/contracts/interfaces/IDelegationManager.sol
    interface IDelegationManager {
        function delegateTo(address operator, SignatureWithExpiry approverSignatureAndExpiry, bytes32 approverSalt) external;
        function redelegate(address newOperator, SignatureWithExpiry newOperatorApproverSig, bytes32 approverSalt) external returns (bytes32[]);
        function undelegate(address staker) external returns (bytes32[]);
        function queueWithdrawals(QueuedWithdrawalParams[] params) external returns (bytes32[]);
        function completeQueuedWithdrawal(Withdrawal withdrawal, address[] tokens, bool receiveAsTokens) external;
        function completeQueuedWithdrawals(Withdrawal[] withdrawals, address[][] tokens, bool[] receiveAsTokens) external;
    }

    /// https://github.com/Layr-Labs/eigenlayer-contracts/blob/main/src/contracts/interfaces/IEigenPodManager.sol
    interface IEigenPodManager {
        function createPod() external returns (address);
        function stake(bytes pubkey, bytes signature, bytes32 depositDataRoot) external payable;
    }

    /// https://github.com/Layr-Labs/eigenlayer-contracts/blob/main/src/contracts/interfaces/IEigenPod.sol
    interface IEigenPod {
        function startCheckpoint(bool revertIfNoBalance) external;
        function verifyCheckpointProofs(BalanceContainerProof balanceContainerProof, BalanceProof[] proofs) external;
        function verifyWithdrawalCredentials(uint64 beaconTimestamp, StateRootProof stateRootProof, uint40[] validatorIndices, bytes[] validatorFieldsProofs, bytes32[][] validatorFields) external;
        function requestConsolidation(ConsolidationRequest[] requests) external payable;
        function requestWithdrawal(WithdrawalRequest[] requests) external payable;
        function recoverTokens(address[] tokenList, uint256[] amountsToWithdraw, address recipient) external;
        function setProofSubmitter(address newProofSubmitter) external;
    }

    /// https://github.com/Layr-Labs/eigenlayer-contracts/blob/main/src/contracts/interfaces/IRewardsCoordinator.sol
    interface IRewardsCoordinator {
        function processClaim(RewardsMerkleClaim claim, address recipient) external;
        function processClaims(RewardsMerkleClaim[] claims, address recipient) external;
        function setClaimerFor(address claimer) external;
    }

    /// https://github.com/Layr-Labs/eigenlayer-contracts/blob/main/src/contracts/token/Eigen.sol
    interface IEigen {
        function wrap(uint256 amount) external;
        function unwrap(uint256 amount) external;
    }
}

/// Longest an EIP-712 `Deposit` signature may stay valid.
pub const MAX_SIGNATURE_EXPIRY: u64 = 3600;
/// The most a pod's EIP-7002 / EIP-7251 request fees may take per call. The fee is tiny unless
/// the request queue is congested; the pod refunds whatever isn't used.
pub const MAX_POD_REQUEST_FEE: U256 = U256::from_limbs([100_000_000_000_000_000, 0, 0, 0]);

pub struct EigenLayer {
    /// If not empty, the only operators a staker may delegate to.
    pub operators: BTreeSet<Address>,
    /// Addresses, besides the user, the user may make their rewards claimer.
    pub claimers: BTreeSet<Address>,
    /// Addresses, besides the user, the user may make their pod's proof submitter.
    pub proof_submitters: BTreeSet<Address>,
}

fn env_addresses(k: &str) -> anyhow::Result<BTreeSet<Address>> {
    std::env::var(k)
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| Address::from_str(s).map_err(|e| anyhow::anyhow!("{k}: {s}: {e}")))
        .collect()
}

pub fn policy() -> anyhow::Result<Arc<dyn AppPolicy>> {
    Ok(Arc::new(EigenLayer {
        operators: env_addresses("EIGENLAYER_OPERATORS")?,
        claimers: env_addresses("EIGENLAYER_CLAIMERS")?,
        proof_submitters: env_addresses("EIGENLAYER_PROOF_SUBMITTERS")?,
    }))
}

fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

/// What `evaluate` must find in the simulation, beyond the shared flow checks.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Checks {
    /// Strategies the StrategyManager must have called `deposit` on (proof of the whitelist).
    deposits: Vec<Address>,
    /// Whether the user must receive something (reward claims).
    must_receive: bool,
}

fn decode<C: SolCall>(call: &Call) -> Result<C, Rejection> {
    C::abi_decode(&call.data).map_err(|e| reject(codes::MALFORMED, format!("bad calldata for {}: {e}", C::SIGNATURE)))
}

impl EigenLayer {
    /// A deposit of `amount` of `token` into `strategy`.
    fn deposit(&self, insp: &mut Inspection, checks: &mut Checks, strategy: Address, token: Address, amount: U256) -> Verdict {
        if strategy == BEACON_CHAIN_ETH_STRATEGY {
            return Err(reject(codes::UNSUPPORTED, "native ETH is restaked through an EigenPod, not deposited"));
        }
        match strategy_tokens(strategy) {
            Some(tokens) if !tokens.contains(&token) => {
                return Err(reject("eigenlayer_wrong_token", format!("strategy {strategy} doesn't take {token}")));
            }
            Some(_) => insp.note(format!("deposit {amount} of {token} into strategy {strategy}")),
            None => insp.note(format!(
                "deposit {amount} of {token} into strategy {strategy}, not a listed one: the simulation must show the StrategyManager accepts it"
            )),
        }
        insp.expect.counterparties.insert(strategy);
        insp.expect.allow_outflow(Asset::Erc20 { token }, amount);
        checks.deposits.push(strategy);
        Ok(())
    }

    fn operator(&self, operator: Address) -> Verdict {
        if !self.operators.is_empty() && !self.operators.contains(&operator) {
            return Err(reject("eigenlayer_operator_not_allowed", format!("operator {operator} isn't in EIGENLAYER_OPERATORS")));
        }
        Ok(())
    }

    /// The tokens a withdrawal is completed with must match the strategies listed here (an
    /// unlisted strategy refuses a wrong token on-chain).
    fn withdrawal(&self, account: Address, w: &Withdrawal, tokens: &[Address], as_tokens: bool) -> Verdict {
        filters::recipient(account, w.staker, &[], "withdrawal staker")?;
        filters::recipient(account, w.withdrawer, &[], "withdrawer")?;
        if w.strategies.len() != w.scaledShares.len() {
            return Err(reject(codes::MALFORMED, "withdrawal strategies and shares differ in length"));
        }
        if as_tokens {
            if tokens.len() != w.strategies.len() {
                return Err(reject(codes::MALFORMED, "withdrawal tokens and strategies differ in length"));
            }
            for (s, t) in w.strategies.iter().zip(tokens) {
                if let Some(allowed) = strategy_tokens(*s)
                    && !allowed.contains(t)
                {
                    return Err(reject("eigenlayer_wrong_token", format!("strategy {s} doesn't pay out {t}")));
                }
            }
        }
        Ok(())
    }

    fn inspect_call(&self, req: &Request, insp: &mut Inspection, checks: &mut Checks, call: &Call) -> Verdict {
        let account = req.account;
        let pod = eigen_pod(account);
        let sel = call.selector().unwrap_or_default();

        if call.to == STRATEGY_MANAGER {
            filters::no_value(call)?;
            if sel == IStrategyManager::depositIntoStrategyCall::SELECTOR {
                let c: IStrategyManager::depositIntoStrategyCall = decode(call)?;
                return self.deposit(insp, checks, c.strategy, c.token, c.amount);
            }
            if sel == IStrategyManager::depositIntoStrategyWithSignatureCall::SELECTOR {
                let c: IStrategyManager::depositIntoStrategyWithSignatureCall = decode(call)?;
                filters::recipient(account, c.staker, &[], "deposit staker")?;
                return self.deposit(insp, checks, c.strategy, c.token, c.amount);
            }
            return filters::selector(call, &[]);
        }

        if call.to == DELEGATION_MANAGER {
            filters::no_value(call)?;
            if sel == IDelegationManager::delegateToCall::SELECTOR {
                let c: IDelegationManager::delegateToCall = decode(call)?;
                self.operator(c.operator)?;
                insp.note(format!("delegate to operator {}", c.operator));
                return Ok(());
            }
            if sel == IDelegationManager::redelegateCall::SELECTOR {
                let c: IDelegationManager::redelegateCall = decode(call)?;
                self.operator(c.newOperator)?;
                insp.note(format!("redelegate to operator {} (queues a withdrawal of every share)", c.newOperator));
                return Ok(());
            }
            if sel == IDelegationManager::undelegateCall::SELECTOR {
                let c: IDelegationManager::undelegateCall = decode(call)?;
                filters::recipient(account, c.staker, &[], "undelegated staker")?;
                insp.note("undelegate (queues a withdrawal of every share)");
                return Ok(());
            }
            if sel == IDelegationManager::queueWithdrawalsCall::SELECTOR {
                let c: IDelegationManager::queueWithdrawalsCall = decode(call)?;
                for p in &c.params {
                    if p.strategies.len() != p.depositShares.len() {
                        return Err(reject(codes::MALFORMED, "withdrawal strategies and shares differ in length"));
                    }
                    // Ignored by the contract (only the staker can complete), but never signed
                    // pointing at someone else.
                    filters::recipient(account, p.deprecatedWithdrawer, &[Address::ZERO], "withdrawer")?;
                }
                insp.note(format!("queue {} withdrawal(s)", c.params.len()));
                return Ok(());
            }
            if sel == IDelegationManager::completeQueuedWithdrawalCall::SELECTOR {
                let c: IDelegationManager::completeQueuedWithdrawalCall = decode(call)?;
                self.withdrawal(account, &c.withdrawal, &c.tokens, c.receiveAsTokens)?;
                insp.note("complete a queued withdrawal");
                return Ok(());
            }
            if sel == IDelegationManager::completeQueuedWithdrawalsCall::SELECTOR {
                let c: IDelegationManager::completeQueuedWithdrawalsCall = decode(call)?;
                if c.withdrawals.len() != c.tokens.len() || c.withdrawals.len() != c.receiveAsTokens.len() {
                    return Err(reject(codes::MALFORMED, "withdrawals, tokens and receiveAsTokens differ in length"));
                }
                for ((w, t), a) in c.withdrawals.iter().zip(&c.tokens).zip(&c.receiveAsTokens) {
                    self.withdrawal(account, w, t, *a)?;
                }
                insp.note(format!("complete {} queued withdrawal(s)", c.withdrawals.len()));
                return Ok(());
            }
            return filters::selector(call, &[]);
        }

        if call.to == EIGEN_POD_MANAGER {
            filters::no_value(call)?;
            filters::selector(call, &[IEigenPodManager::createPodCall::SELECTOR])?;
            insp.note(format!("create your EigenPod at {pod}"));
            return Ok(());
        }

        if call.to == pod {
            return self.inspect_pod_call(account, insp, call);
        }

        if call.to == REWARDS_COORDINATOR {
            filters::no_value(call)?;
            if sel == IRewardsCoordinator::processClaimCall::SELECTOR {
                let c: IRewardsCoordinator::processClaimCall = decode(call)?;
                filters::recipient(account, c.recipient, &[], "rewards recipient")?;
                checks.must_receive = true;
                insp.note(format!("claim rewards earned by {}", c.claim.earnerLeaf.earner));
                return Ok(());
            }
            if sel == IRewardsCoordinator::processClaimsCall::SELECTOR {
                let c: IRewardsCoordinator::processClaimsCall = decode(call)?;
                filters::recipient(account, c.recipient, &[], "rewards recipient")?;
                checks.must_receive = true;
                insp.note(format!("claim {} rewards claim(s)", c.claims.len()));
                return Ok(());
            }
            if sel == IRewardsCoordinator::setClaimerForCall::SELECTOR {
                let c: IRewardsCoordinator::setClaimerForCall = decode(call)?;
                let also: Vec<Address> = self.claimers.iter().copied().chain([Address::ZERO]).collect();
                filters::recipient(account, c.claimer, &also, "rewards claimer")?;
                insp.note(format!("set your rewards claimer to {}", c.claimer));
                return Ok(());
            }
            return filters::selector(call, &[]);
        }

        if call.to == EIGEN {
            filters::no_value(call)?;
            if sel == IEigen::wrapCall::SELECTOR {
                let c: IEigen::wrapCall = decode(call)?;
                insp.expect.allow_outflow(Asset::Erc20 { token: BEIGEN }, c.amount);
                insp.note(format!("wrap {} bEIGEN into EIGEN", c.amount));
                return Ok(());
            }
            if sel == IEigen::unwrapCall::SELECTOR {
                let c: IEigen::unwrapCall = decode(call)?;
                insp.expect.allow_outflow(Asset::Erc20 { token: EIGEN }, c.amount);
                insp.note(format!("unwrap {} EIGEN into bEIGEN", c.amount));
                return Ok(());
            }
        }

        // Token approvals: to the StrategyManager (deposits), or bEIGEN to EIGEN (wrapping).
        let spenders: BTreeSet<Address> = if call.to == BEIGEN { [STRATEGY_MANAGER, EIGEN].into() } else { [STRATEGY_MANAGER].into() };
        match tokens::check_approval(call, &spenders)? {
            Some(tokens::TokenApproval::Approve { token, spender, amount }) => {
                insp.note(format!("approve {amount} of {token} for {spender}"));
                Ok(())
            }
            Some(other) => Err(reject(codes::APPROVAL, format!("EigenLayer never asks for {other:?}"))),
            None => Err(reject(codes::CONTRACT, format!("{} isn't an EigenLayer contract, nor your EigenPod", call.to))),
        }
    }

    fn inspect_pod_call(&self, account: Address, insp: &mut Inspection, call: &Call) -> Verdict {
        let sel = call.selector().unwrap_or_default();
        if sel == IEigenPod::requestWithdrawalCall::SELECTOR || sel == IEigenPod::requestConsolidationCall::SELECTOR {
            // Fees to the EIP-7002 / EIP-7251 predeploys; the remainder comes back to you.
            // Withdrawals land in the pod; consolidation needs both validators' credentials to
            // be the pod's (beacon chain rule).
            filters::value_at_most(call, MAX_POD_REQUEST_FEE)?;
            let n = if sel == IEigenPod::requestWithdrawalCall::SELECTOR {
                decode::<IEigenPod::requestWithdrawalCall>(call)?.requests.len()
            } else {
                decode::<IEigenPod::requestConsolidationCall>(call)?.requests.len()
            };
            insp.expect.allow_outflow(Asset::Native, call.value);
            insp.expect.counterparties.extend([WITHDRAWAL_REQUEST_PREDEPLOY, CONSOLIDATION_REQUEST_PREDEPLOY]);
            insp.note(format!("{n} validator withdrawal / consolidation request(s) from your pod"));
            return Ok(());
        }
        filters::no_value(call)?;
        if sel == IEigenPod::startCheckpointCall::SELECTOR {
            decode::<IEigenPod::startCheckpointCall>(call)?;
            insp.note("start a checkpoint on your pod");
            return Ok(());
        }
        if sel == IEigenPod::verifyCheckpointProofsCall::SELECTOR {
            decode::<IEigenPod::verifyCheckpointProofsCall>(call)?;
            insp.note("verify checkpoint proofs on your pod");
            return Ok(());
        }
        if sel == IEigenPod::verifyWithdrawalCredentialsCall::SELECTOR {
            let c: IEigenPod::verifyWithdrawalCredentialsCall = decode(call)?;
            insp.note(format!("restake {} validator(s) in your pod", c.validatorIndices.len()));
            return Ok(());
        }
        if sel == IEigenPod::recoverTokensCall::SELECTOR {
            let c: IEigenPod::recoverTokensCall = decode(call)?;
            filters::recipient(account, c.recipient, &[], "recovered tokens recipient")?;
            insp.note("recover tokens sent to your pod");
            return Ok(());
        }
        if sel == IEigenPod::setProofSubmitterCall::SELECTOR {
            let c: IEigenPod::setProofSubmitterCall = decode(call)?;
            let also: Vec<Address> = self.proof_submitters.iter().copied().chain([Address::ZERO]).collect();
            filters::recipient(account, c.newProofSubmitter, &also, "proof submitter")?;
            insp.note(format!("set your pod's proof submitter to {}", c.newProofSubmitter));
            return Ok(());
        }
        filters::selector(call, &[])
    }

    fn inspect_typed_data(&self, req: &Request, td: &TypedDataRequest) -> Result<Inspection, Rejection> {
        if td.primary_type() != "Deposit" {
            return Err(reject(codes::TYPED_DATA, format!("EigenLayer never asks a staker to sign {}", td.primary_type())));
        }
        typed_data::check_domain(td, req.chain_id, &[STRATEGY_MANAGER])?;
        let fields: Vec<&str> = td.raw["types"]["Deposit"]
            .as_array()
            .map(|a| a.iter().filter_map(|f| f["name"].as_str()).collect())
            .unwrap_or_default();
        if fields != ["staker", "strategy", "token", "amount", "nonce", "expiry"] {
            return Err(reject(codes::TYPED_DATA, "not the StrategyManager's Deposit type"));
        }
        let m = td.message();
        filters::recipient(req.account, typed_data::field_address(m, "staker")?, &[], "deposit staker")?;
        let strategy = typed_data::field_address(m, "strategy")?;
        let token = typed_data::field_address(m, "token")?;
        // Nothing is simulated: only a listed strategy with its own token.
        match strategy_tokens(strategy) {
            Some(t) if t.contains(&token) => {}
            Some(_) => return Err(reject("eigenlayer_wrong_token", format!("strategy {strategy} doesn't take {token}"))),
            None => return Err(reject("eigenlayer_unknown_strategy", format!("a deposit signature for {strategy}, which isn't a listed strategy"))),
        }
        filters::deadline(req.now, typed_data::field_u256(m, "expiry")?, MAX_SIGNATURE_EXPIRY, "deposit signature expiry")?;
        let mut insp = Inspection::default();
        insp.note(format!("deposit signature for strategy {strategy}"));
        Ok(insp)
    }
}

impl AppPolicy for EigenLayer {
    fn id(&self) -> &'static str {
        "eigenlayer"
    }

    fn chains(&self) -> Vec<u64> {
        CHAINS.to_vec()
    }

    fn inspect(&self, req: &Request) -> Result<Inspection, Rejection> {
        filters::chain(req.chain_id, CHAINS)?;
        match &req.action {
            Action::Transactions { calls } => {
                let mut insp = Inspection { simulate: true, ..Default::default() };
                // EIGEN takes bEIGEN when it wraps, and when an EIGEN-strategy withdrawal pays out
                // EIGEN; the StrategyManager is the only spender a staker approves.
                insp.expect.counterparties.insert(EIGEN);
                insp.expect.spenders.extend([STRATEGY_MANAGER, EIGEN]);
                let mut checks = Checks::default();
                for call in calls {
                    self.inspect_call(req, &mut insp, &mut checks, call)?;
                }
                insp.app_data = serde_json::to_value(&checks).map_err(|e| reject(codes::MALFORMED, e.to_string()))?;
                Ok(insp)
            }
            Action::TypedData(td) => self.inspect_typed_data(req, td),
            _ => Err(reject(codes::UNSUPPORTED, "not a transaction or typed data")),
        }
    }

    fn evaluate(&self, req: &Request, insp: &Inspection, sim: &SimulationResult) -> Verdict {
        flows::check(req.account, &insp.expect, sim)?;
        let checks: Checks = serde_json::from_value(insp.app_data.clone()).unwrap_or_default();
        for strategy in &checks.deposits {
            // `_depositIntoStrategy` checks the whitelist first, then calls `strategy.deposit`:
            // the call is the proof a strategy that isn't listed here is one EigenLayer accepts.
            let accepted = sim.calls.iter().any(|c| {
                c.from == STRATEGY_MANAGER && c.to == *strategy && c.selector == Some(IStrategy::depositCall::SELECTOR)
            });
            if !accepted {
                return Err(reject(codes::UNEXPECTED_FLOW, format!("the StrategyManager never deposits into {strategy}")));
            }
        }
        if checks.must_receive {
            let gained = sim.deltas.get(&req.account).is_some_and(|m| m.values().any(|d| d.is_positive()));
            if !gained {
                return Err(reject(codes::UNEXPECTED_FLOW, "the rewards claim pays you nothing"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
