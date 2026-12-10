# Across

Policy: `src/apps/across/`. Source chains (signed and simulated): Ethereum (1), Optimism (10),
BNB (56), Unichain (130), Polygon (137), Base (8453), Arbitrum (42161), Avalanche (43114).
Destination chains: every EVM chain with an Across token listed in `addresses.rs`. Addresses and
their sources: `src/apps/across/addresses.rs`.

## What is signed

| Flow (app.across.to, Across Swap API) | Request |
|---|---|
| Bridge a token | SpokePool `depositV3` / `deposit` / `depositNow` / `depositV3Now` |
| Bridge ETH (or the chain's native token) | the same with `value`, input token = wrapped native; `SpokePoolVerifier.deposit`; periphery `depositNative` |
| Swap then bridge (any token in, a bridgeable token out) | SpokePoolPeriphery `swapAndBridge` |
| Bridge with the output delivered through Across's `MulticallHandler` (Swap API routes) | any of the above, recipient = the destination's `MulticallHandler`, message = drain to you |
| First-time approval | ERC-20 `approve(SpokePool, periphery or Permit2, amount)` |
| Speed up a pending deposit | EIP-712 `UpdateDepositDetails`; SpokePool `speedUpDeposit` / `speedUpV3Deposit` |
| Gasless deposit or swap-and-bridge (a relayer submits it) | EIP-712 Permit2 `PermitWitnessTransferFrom` with a `DepositData` / `SwapAndDepositData` witness; EIP-712 `SignedDepositData` / `SignedSwapAndDepositData` with an EIP-2612 `Permit` to the periphery |
| Wrap / unwrap | WETH `deposit()` / `withdraw(amount)` |

Everything else is refused, including `personal_sign`.

## What source-chain simulation can and can't prove

The simulation runs on the source chain only. It proves that the user's tokens (or ETH) go into
Across's SpokePool, in the amount the calldata says, that nothing else leaves the account, that
routers keep nothing, and that approvals go only to Across. It can't see the destination chain:
whether a relayer fills, who receives the output there, how much, or what runs there. The fill
is a separate transaction, by a third party, on another chain, possibly hours later.

What stands for the destination leg is the deposit's own parameters, which the SpokePool emits
in `FundsDeposited` and which a relayer must honour to be repaid. The policy decodes them from
the calldata (or the signed witness) and checks them statically:

- **Who receives:** `recipient` (32 bytes) is your account, or the destination's
  `MulticallHandler` with a message that only drains the output token to your account.
- **Where:** `destinationChainId` is a chain Across serves (has the output token listed), and
  not the source chain.
- **What:** `outputToken` is the destination's equivalent of the input token (USDC to
  USDC/USDC.e/USDbC, USDT to USDT, WETH to WETH, DAI, WBTC), per Across's own token map.
- **How much:** `outputAmount`, normalized for decimals (BNB's USDC and USDT have 18), is at
  least the input minus `ACROSS_MAX_FEE_BPS` (5% by default). A relayer that fills pays exactly
  `outputAmount`; there is no way to fill for less.
- **When, or a refund:** `fillDeadline` is at most 6 hours away (the SpokePool's own buffer).
  If nobody fills by then, the deposit is refunded to the depositor, which must be you.
- **Exclusivity:** an exclusive relayer's window ends before the fill deadline, so others can
  fill if it doesn't.

Each leg is listed in the inspection's `cross_chain`, for logs.

## What the policy guarantees

On top of [the shared guarantees](../GUARANTEES.md#what-every-policy-guarantees):

1. **Only Across's contracts.** The SpokePool, both SpokePoolPeriphery generations and the
   SpokePoolVerifier listed per chain; a deposit through the verifier or periphery must name
   this chain's SpokePool. Approvals only to these and Permit2.
2. **You are the depositor and the recipient.** Refunds and speed-ups belong to the depositor;
   the output goes to the recipient. Both must be you (see the MulticallHandler exception).
3. **Destination messages are read to the end.** A non-empty `message` is only allowed to the
   destination's `MulticallHandler`, and every call in it must be `drainLeftoverTokens(token,
   you)` on the handler or `emitData` tracking (no value, not on the token), with the output
   token drained to you, and a fallback recipient of you or none.
4. **The output is the same asset, within the fee cap** (above).
5. **Time bounds:** the quote is at most an hour old (the SpokePool enforces this too), the fill
   deadline is at most 6 hours away, and gasless signatures expire within 2 hours.
6. **Native value:** only for the wrapped native token, and exactly the input amount.
7. **Swap-and-bridge:** the exchange is a Uniswap Universal Router or LI.FI (plus
   `ACROSS_EXCHANGES`). There is no submission fee on a transaction you send yourself. After
   simulation, the SpokePool must have received at least `minExpectedInputTokenAmount` of the
   deposit's input token, and the periphery, its `SwapProxy` and the exchange keep nothing. The
   deposit is checked with the minimum as its input.
8. **Gasless deposits:** the Permit2 spender is the periphery; the permitted token, amount and
   nonce are exactly the deposit's input plus its submission fee; the submission fee counts
   against the fee cap (for swaps, it's capped as a share of the swap amount).
9. **Speed-ups:** the signature's domain is the SpokePool's (`ACROSS-V2`, `1.0.0`, this chain,
   no verifying contract), the origin chain is this chain, the recipient stays you, and no
   message is added.

## Cases that can't be guaranteed

1. **The destination fill.** Nothing on the source chain can prove a relayer will fill, or that
   the destination chain's MulticallHandler or token behaves as listed.
   - Mitigation: the deposit's parameters bind any fill (recipient, token, amount); unfilled
     deposits are refunded to you after the fill deadline (at most 6 hours, plus the refund
     bundle's delay).
2. **Speed-ups can lower your output.** A speed-up signature names a deposit by id and a new
   output amount. The original deposit isn't in what you sign, so the policy can't compare the
   new output with the old one.
   - Mitigation: recipient and message can't change; the output can't be zero. A wallet should
     still show the new amount.
3. **A bad price on the swap leg.** Swap-and-bridge routes through pools the calldata doesn't
   name. The policy can't price `swapToken` against the bridged token; the floor is
   `minExpectedInputTokenAmount`, from the frontend's quote. For gasless swaps there is no
   simulation at all.
   - Mitigation: the minimum is enforced on-chain and after simulation; contracts that didn't
     run code (EOAs) can't gain value; the deposit after the swap is checked like any other.
4. **The fee cap is static.** The policy doesn't fetch Across's live suggested fees. A deposit
   within `ACROSS_MAX_FEE_BPS` but above the live quote is signed; a small deposit whose real
   fee (destination gas) is above the cap is refused (fail closed).
   - Mitigation: set `ACROSS_MAX_FEE_BPS` to what the interface may legitimately charge.
5. **Token behavior.** Fee-on-transfer, pausable or blocklisting tokens; bridged token variants
   that Across maps 1:1 but that trade apart on the destination.
6. **State drift.** Between simulation and inclusion: price moves for swaps, a paused SpokePool
   (the deposit reverts).
7. **Upgradeable contracts.** The SpokePools are upgradeable proxies controlled by Across's
   governance; the policy trusts the deployed implementation.
8. **Refused on purpose:**
   - deposits to a recipient other than you (the interface lets you type one): refused;
   - destination actions other than draining to you (destination swaps, deposits into other
     protocols): the destination calls can't be simulated from the source chain;
   - ERC-3009 `ReceiveWithAuthorization` gasless deposits: the deposit is only a hash in the
     signed message (`nonce`), so where funds go can't be read from what you sign;
   - Across V5 gateway orders, counterfactual deposit addresses, sponsored CCTP and OFT routes,
     `unsafeDeposit` and the periphery's relayer-only entry points;
   - non-EVM destinations (Solana): the recipient can't be compared with your EVM account;
   - destination chains whose MulticallHandler isn't listed (a message to them is refused).
