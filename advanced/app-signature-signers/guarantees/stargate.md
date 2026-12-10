# Stargate

Policy: `src/apps/stargate/`. Source chains (signed and simulated): Ethereum (1), Optimism (10),
BNB (56), Unichain (130), Polygon (137), Base (8453), Arbitrum (42161), Avalanche (43114).
Destinations: every chain Stargate V2 is deployed on (`addresses::EIDS`). Addresses and their
sources: `src/apps/stargate/addresses.rs`.

## What is signed

| Flow (stargate.finance) | Request |
|---|---|
| Bridge, fast ("taxi") or cheap ("bus") | pool `send` / `sendToken(SendParam, MessagingFee, refundAddress)` |
| Bridge with gas on arrival | the same, with a native drop to you in `extraOptions` (taxi) or the bus's native drop |
| Add liquidity | pool `deposit(you, amount)` |
| Remove liquidity, here or on another chain | pool `redeem(amount, you)`; pool `redeemSend` (taxi) |
| Farm | StargateStaking `deposit` / `withdraw` / `emergencyWithdraw` / `claim` with listed LP tokens |
| First-time approval | ERC-20 `approve` to a listed pool or StargateStaking |

Everything else is refused: Stargate asks for no signatures (typed data, `personal_sign`).

## What source-chain simulation can and can't prove

The simulation runs on the source chain only. It proves that your tokens go into the listed
Stargate pool and no further, that the native value pays only the pool, Stargate's
`TokenMessaging`, the LayerZero endpoint and its send library (any excess fee is refunded to you),
that nothing else leaves your account, and that approvals go only to Stargate.

It can't see the destination: whether LayerZero's DVNs verify the message, whether the executor
delivers it, or what the destination pool pays out. That is a later transaction, by LayerZero's
workers, on another chain. What stands for it is the `SendParam` the pool encodes into the
LayerZero message, which the destination pool honours as written. The policy checks it
statically:

- **Who receives:** `to` (32 bytes) is your account. A native drop (gas on arrival) is to you.
- **Where:** `dstEid` is a LayerZero endpoint id Stargate V2 is deployed on, mapped to its EVM
  chain, and not this chain.
- **What:** the pool's own asset; Stargate pools only bridge one asset to its counterpart (USDC to
  USDC, ETH to ETH), so the output token is set by the pool, not by the calldata.
- **How much:** `minAmountLD` is at least `amountLD` minus `STARGATE_MAX_FEE_BPS` (1% by
  default). The source pool reverts if its fee would leave less than `minAmountLD` (the
  simulation sees that); the destination pays what the message says.
- **What runs there:** nothing but the transfer. `composeMsg` must be empty and `extraOptions`
  may carry only `lzReceive` gas (no value) and native drops to you; compose options, ordered
  delivery and options for other workers are refused.
- **Refunds:** the LayerZero fee refund goes to you.

Each leg is listed in the inspection's `cross_chain`, for logs.

## What the policy guarantees

On top of [the shared guarantees](../GUARANTEES.md#what-every-policy-guarantees):

1. **Only Stargate V2's own pools and staking contract,** per chain, from Stargate's deployment
   files. Approvals only to those.
2. **You receive.** The destination `to`, native drops, the LP receiver on `deposit`, the token
   receiver on `redeem` and the fee refund address are all you.
3. **No destination calls.** No compose message; no compose option.
4. **Bounded loss:** `minAmountLD` within the fee cap; no LZ-token fee; `value` exactly the
   messaging fee (plus the amount, for the native pool).
5. **Farming:** only LP tokens of listed pools (each pool's LP token is the contract it creates).
6. **Canonical calldata:** no trailing bytes.

## Cases that can't be guaranteed

1. **Delivery.** Nothing on the source chain proves that LayerZero delivers the message or that
   the destination pool has the liquidity (credit) to pay it out.
   - Mitigation: Stargate V2 checks credit on the source chain before sending (a send without
     destination credit reverts, which the simulation sees). Undelivered tokens are cached on
     the destination and can be retried by anyone (`retryReceiveToken`), to the same receiver.
2. **The messaging fee's size.** The native fee is quoted by LayerZero's workers; the policy
   can't price it. An inflated fee is refunded to you by the endpoint only above what the
   workers charge.
   - Mitigation: the value is exactly what the calldata declares, and the refund address is you.
     A wallet should show the fee.
3. **Bus mode timing.** A bus ride waits for other passengers; the policy can't say when it
   leaves.
4. **The fee cap is static.** The policy doesn't fetch Stargate's live quote (`quoteOFT`); a
   send within `STARGATE_MAX_FEE_BPS` of loss but worse than the live quote is signed.
5. **Destination address.** The recipient is your address on the destination chain. A smart
   account that has a different address there (or isn't deployed there) may not control it.
6. **Upgradeable pieces.** LayerZero's send library and DVN configuration are set by Stargate's
   owner (the OApp's delegate); the policy trusts the configuration in place.
7. **Refused on purpose:**
   - Stargate V1 (`Router`, `RouterETH`, V1 pools, `swapETH`, veSTG), sunset by Stargate;
   - Hydra OFTs (`StargateOFT*`) and the `OFTWrapper` used by integrators: not listed per chain;
   - bridges with a compose message (swaps or deposits on arrival by aggregators such as
     LI.FI or Squid): the destination call can't be simulated from the source chain;
   - sends to a recipient other than you;
   - `depositTo` and `withdrawToAndCall` on StargateStaking (contracts only).
