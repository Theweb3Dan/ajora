# Ajora

**Rotating savings circles (ajo / esusu) that cannot be run away with.**

Ajora is an AI agent that runs ajo/esusu rotating savings circles on [Concordium](https://www.concordium.com/). Every member is identity-verified, the payout rotation is locked publicly in a smart contract, contributions are recorded on-chain, and each round's pot can only be paid to the verified member whose turn it is.

The classic ajo disaster — a collector, or a member who received an early payout, disappearing with everyone's money — is made impossible by design rather than punished after the fact:

- The **contract holds the pot**, not a person.
- The **rotation order is immutable** contract state, fixed when the circle is created.
- The **payout recipient is read from state**, never passed as a parameter — no one can redirect it.
- **Membership is gated by identity**: the contract checks each sender's on-chain credential policy (Concordium native account identity) and rejects accounts that do not meet the circle's requirements.

Built for the **Concordium Trusted Agents Hackathon** (Encode Club), running on Concordium **testnet**.

## Status

**Live on Concordium testnet** (deployed 4 Dec 2026). The design is documented in [docs/design.md](docs/design.md).

- Contract: **<13237, 0>** — [view on CCDScan (testnet)](https://testnet.ccdscan.io/contracts?dcount=1&dentity=contract&dcontractAddressIndex=13237&dcontractAddressSubIndex=0)
- Module reference: `b57e813749c1806c202280906ff52514f7f369188cf0af8d51bf9f7735479603`
- Circle terms: 10 CCD per round; the v1 demonstration circle has one member (the operator's own verified account) — a multi-member circle uses the identical code path.
- Round 1, completed on-chain: [contribution — 10 CCD into the pot](https://testnet.ccdscan.io/transactions?dcount=1&dentity=transaction&dhash=6d27ffe485f9443dc4c19b308f7dd9272eac6de86eaf82eaa4e5770db0033842) → [payout — 10 CCD from the contract to the member whose turn it was](https://testnet.ccdscan.io/transactions?dcount=1&dentity=transaction&dhash=14b56562d1017937694f9b3484ebe2473a161c1a6187a6fa60abd49249a48368)
- Full deployment record: [deploy-log.txt](deploy-log.txt)

## How it works

1. An operator creates a circle: contribution amount + ordered member list.
2. Members contribute exactly the contribution amount each round; the contract records who has paid.
3. When the round is complete, anyone can trigger `payout` — the pot goes to `members[turn]`, the turn advances, and the next round begins.
4. The agent layer monitors circle state, reminds members who have not contributed, and publishes a plain-language status page per circle with links to the underlying testnet transactions.

## Concordium components

- **Concordium ID / Verify and Access** — credential-policy checks inside the contract gate membership and contributions.
- **Agent Registry & Verified by Concordium badge (CIS-8004)** — the Ajora agent's own registration with an Agent Card, so the operator behind the agent is as verifiable as the members (registration in progress as part of the hackathon submission).
- **Agent Registry MCP server** — the registration route (build_agent_card → build_register → verify_agent_card).

Not used in v1: x402, Protocol-Level Tokens (contributions are in testnet CCD).

## Layout

- `contract/` — the Ajora smart contract (Rust, `concordium-std`), with unit tests covering the full rotation, wrong-amount / non-member / double-contribution rejections, and pause behaviour
- `docs/` — design and path-to-production notes
- `deploy-log.txt` — the full testnet deployment and round-1 record (tooling, transaction hashes, costs)
- `init-params.json` — the parameters the live circle was initialised with
- Live circle status page: https://theweb3dan.github.io/ajora/ (source: `docs/index.html`)
- Demo video (2:00, narrated, recorded from live testnet state): https://github.com/Theweb3Dan/ajora/releases/download/demo-v1/demo.mp4
- **Registered agent (4 Dec 2026):** Ajora is CIS-8004 agent **token 1730** in the testnet Agent Registry (contract <12802, 0>), badge **JyP9XYm73RExzQQDKK1cg** — `verify_agent_card` match: true, `check_badge` badge_valid: true (all checks pass). Agent Card: https://theweb3dan.github.io/ajora/agent-card.json · Badge check: https://agent-registry-mcp.concordium.com/v1/check-badge/JyP9XYm73RExzQQDKK1cg · Registration tx: https://testnet.ccdscan.io/transactions?dcount=1&dentity=transaction&dhash=648ca87eadfef26da4934867a7ff3e4d6d1abf1d4d59c7e3548063c8f2ba1816

## Licence

MIT
