# Ajora — Design

## Problem

Rotating savings and credit associations (ROSCAs) — ajo/esusu in West Africa, tandas in Mexico, chit funds in India, susus across Africa and the diaspora — are how millions of people save for school fees, rent and business stock. A group contributes a fixed amount every round; each round, one member receives the whole pot.

They run entirely on trust, and the failure mode is well known: the collector, or a member who took an early payout, disappears. The losses fall on the people least able to absorb them, and there is no record anyone can check.

## Design principle

Keep the social structure people already trust. Remove the single point of human failure: custody of the money.

## Contract (Rust, concordium-std, Concordium testnet)

State: operator address; fixed contribution amount; ordered member list; per-round contribution flags; current turn index; paused flag.

Entrypoints:

- `init` — operator creates a circle with the amount, member list and rotation order. The order is immutable afterwards.
- `contribute` (payable) — accepts exactly the contribution amount from a member who has not yet contributed this round; records it. Rejects non-members and senders whose credential policy does not meet the circle's requirements.
- `payout` — callable when all members have contributed for the round; transfers the pot to `members[turn]`, advances the turn, resets the flags. The recipient is read from state, never supplied by the caller.
- `view` — returns members, turn and contribution status: the public record.

Identity: entrypoints read the sender's credential policies from the receive context (Concordium native account identity) — the v1 gate is on-chain and real. Known limits, stated openly: a contract sees only the attributes revealed when the account credential was created, and one identity can hold multiple accounts, so v1 makes no anti-sybil claim.

## Agent layer

The Ajora agent monitors circle state, reminds members who have not contributed, triggers payouts when a round completes, and maintains a plain-language status page per circle. The agent itself is registered in the Concordium Agent Registry (CIS-8004) with an Agent Card and the Verified by Concordium badge, so the operator is verifiable too.

## Path to mainnet

1. Member-facing mobile web app — joining a circle from a phone, with wallet account creation and identity verification inside the flow.
2. Contributions in a stable Protocol-Level Token, so savings are not exposed to CCD price movement.
3. Sponsored transactions, so members never need to hold CCD for fees.
4. Reminder/escalation rules for missed rounds, agreed before a circle starts.
5. Before real funds: mainnet identities (full document verification), a contract audit, and a legal review of rotating-savings rules per launch market.
