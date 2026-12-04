//! Ajora — a rotating savings circle (ajo / esusu) on Concordium.
//!
//! A circle has a fixed contribution amount and a fixed, ordered member
//! list. The order of the member list is the payout rotation and cannot be
//! changed after the circle is created. Every round, each member contributes
//! exactly the contribution amount to the contract; the contract — not a
//! person — holds the pot. When the round is complete, the pot is paid to
//! the member whose turn it is. The payout recipient is read from the
//! contract state only, never supplied by the caller, so nobody can
//! redirect the money.
//!
//! Membership is gated by identity: `contribute` additionally requires the
//! sender to present a currently valid credential policy (Concordium native
//! account identity), checked via [`check_policy`].

#![no_std]

use concordium_std::*;

/// Name of the contract as deployed on-chain. (Used by the tests to build
/// entrypoint names.)
#[allow(dead_code)]
const CONTRACT_NAME: &str = "ajora";

/// State of an Ajora circle.
#[derive(Debug, Serial, Deserial, SchemaType)]
pub struct State {
    /// The account that created the circle. Only the operator can pause and
    /// resume the circle.
    operator: AccountAddress,
    /// The fixed amount every member contributes each round.
    contribution_amount: Amount,
    /// The members of the circle, in payout rotation order. Immutable after
    /// initialisation.
    members: Vec<AccountAddress>,
    /// Contribution flags for the current round, parallel to `members`:
    /// `contributed[i]` is true once `members[i]` has contributed this
    /// round.
    contributed: Vec<bool>,
    /// Index into `members` of the member who receives the pot this round.
    turn: u32,
    /// While paused, new contributions are rejected. Payouts remain
    /// possible so a completed round's pot can always reach the member
    /// whose turn it is.
    paused: bool,
}

/// Parameters for creating a circle.
#[derive(Debug, Serial, Deserial, SchemaType)]
pub struct InitParams {
    /// The fixed amount every member contributes each round. Must be
    /// greater than zero.
    contribution_amount: Amount,
    /// The members of the circle, in payout rotation order. Must be
    /// non-empty and contain no duplicates.
    members: Vec<AccountAddress>,
}

/// A read-only snapshot of the circle state, returned by `view`.
#[derive(Debug, PartialEq, Eq, Serial, Deserial, SchemaType)]
pub struct ViewState {
    /// The account that created the circle.
    pub operator: AccountAddress,
    /// The fixed contribution amount.
    pub contribution_amount: Amount,
    /// The members, in payout rotation order.
    pub members: Vec<AccountAddress>,
    /// Contribution flags for the current round, parallel to `members`.
    pub contributed: Vec<bool>,
    /// Index of the member who receives the pot this round.
    pub turn: u32,
    /// The member who receives the pot this round, i.e. `members[turn]`.
    pub recipient: AccountAddress,
    /// Whether the circle is paused.
    pub paused: bool,
}

/// Errors the contract can reject with.
#[derive(Debug, PartialEq, Eq, Reject, Serial, Deserial, SchemaType)]
pub enum Error {
    /// The parameter could not be parsed.
    #[from(ParseError)]
    ParseParams,
    /// The initialisation parameters are invalid (empty member list,
    /// duplicate members, or a zero contribution amount).
    InvalidInitParams,
    /// The sender is not a member of the circle.
    NotMember,
    /// The sender has already contributed this round.
    AlreadyContributed,
    /// The amount sent does not equal the fixed contribution amount.
    WrongAmount,
    /// The payout was attempted before every member contributed this round.
    RoundIncomplete,
    /// The sender is not the operator.
    NotOperator,
    /// The sender is neither the operator nor a member (used by `payout`).
    NotAuthorized,
    /// The circle is paused.
    Paused,
    /// The sender did not present a currently valid credential policy.
    PolicyCheckFailed,
    /// The transfer of the pot to the recipient failed.
    TransferFailed,
}

/// Check that the sender presents at least one credential policy that is
/// currently valid: the policy must already have been created
/// (`created_at <= slot time`) and must not have expired
/// (`slot time < valid_to`).
///
/// This is the v1 identity gate. It is deliberately structured as a
/// separate function so it can be tightened later (e.g. requiring a
/// specific identity provider or revealed attributes) without touching the
/// entrypoint logic.
///
/// Note: a contract sees only the attributes revealed when the account
/// credential was created, and one identity can hold multiple accounts, so
/// this check makes no anti-sybil claim.
fn check_policy(ctx: &ReceiveContext) -> Result<(), Error> {
    let now = ctx.metadata().slot_time();
    let has_valid_policy = ctx
        .policies()
        .any(|policy| policy.created_at() <= now && now < policy.valid_to());
    ensure!(has_valid_policy, Error::PolicyCheckFailed);
    Ok(())
}

/// Create a new circle. The invoker becomes the operator.
#[init(contract = "ajora", parameter = "InitParams", error = "Error")]
fn init(ctx: &InitContext, _state_builder: &mut StateBuilder) -> InitResult<State> {
    let params: InitParams = ctx.parameter_cursor().get()?;
    ensure!(!params.members.is_empty(), Error::InvalidInitParams.into());
    ensure!(
        params.contribution_amount > Amount::zero(),
        Error::InvalidInitParams.into()
    );
    // Reject duplicate members: a duplicate would corrupt the rotation and
    // the contribution bookkeeping.
    let mut members_sorted = params.members.clone();
    members_sorted.sort();
    ensure!(
        members_sorted.windows(2).all(|pair| pair[0] != pair[1]),
        Error::InvalidInitParams.into()
    );

    let member_count = params.members.len();
    let mut contributed = Vec::new();
    contributed.resize(member_count, false);
    Ok(State {
        operator: ctx.init_origin(),
        contribution_amount: params.contribution_amount,
        members: params.members,
        contributed,
        turn: 0,
        paused: false,
    })
}

/// Contribute this round's fixed amount to the pot.
///
/// The sender must be a member who has not yet contributed this round,
/// must send exactly the contribution amount, and must present a currently
/// valid credential policy (see [`check_policy`]).
#[receive(
    contract = "ajora",
    name = "contribute",
    payable,
    mutable,
    error = "Error"
)]
fn contribute(
    ctx: &ReceiveContext,
    host: &mut Host<State>,
    amount: Amount,
) -> ReceiveResult<()> {
    ensure!(!host.state().paused, Error::Paused.into());
    let sender = match ctx.sender() {
        Address::Account(account) => account,
        Address::Contract(_) => bail!(Error::NotMember.into()),
    };
    check_policy(ctx)?;

    let state = host.state_mut();
    let member_index = state
        .members
        .iter()
        .position(|member| *member == sender)
        .ok_or(Error::NotMember)?;
    ensure!(amount == state.contribution_amount, Error::WrongAmount.into());
    ensure!(
        !state.contributed[member_index],
        Error::AlreadyContributed.into()
    );
    state.contributed[member_index] = true;
    Ok(())
}

/// Pay out the pot to the member whose turn it is.
///
/// Callable by the operator or any member once every member has
/// contributed this round. The recipient is read from the state
/// (`members[turn]`) and is never supplied by the caller. After the payout,
/// the turn advances (wrapping around) and the contribution flags reset
/// for the next round.
///
/// Payouts remain possible while the circle is paused, so a completed
/// round's pot can always reach its rightful recipient.
#[receive(contract = "ajora", name = "payout", mutable, error = "Error")]
fn payout(ctx: &ReceiveContext, host: &mut Host<State>) -> ReceiveResult<()> {
    let sender = match ctx.sender() {
        Address::Account(account) => account,
        Address::Contract(_) => bail!(Error::NotAuthorized.into()),
    };
    let (recipient, pot) = {
        let state = host.state();
        ensure!(
            sender == state.operator || state.members.contains(&sender),
            Error::NotAuthorized.into()
        );
        ensure!(
            state.contributed.iter().all(|has_contributed| *has_contributed),
            Error::RoundIncomplete.into()
        );
        let recipient = state.members[state.turn as usize];
        let pot = state.contribution_amount * state.members.len() as u64;
        (recipient, pot)
    };

    host.invoke_transfer(&recipient, pot)
        .map_err(|_| Error::TransferFailed)?;

    let member_count = host.state().members.len() as u32;
    let state = host.state_mut();
    state.turn = (state.turn + 1) % member_count;
    state.contributed.iter_mut().for_each(|flag| *flag = false);
    Ok(())
}

/// Pause the circle. Only the operator can call this. While paused, new
/// contributions are rejected.
#[receive(contract = "ajora", name = "set_paused", mutable, error = "Error")]
fn set_paused(ctx: &ReceiveContext, host: &mut Host<State>) -> ReceiveResult<()> {
    let sender = match ctx.sender() {
        Address::Account(account) => account,
        Address::Contract(_) => bail!(Error::NotOperator.into()),
    };
    let state = host.state_mut();
    ensure!(sender == state.operator, Error::NotOperator.into());
    state.paused = true;
    Ok(())
}

/// Resume a paused circle. Only the operator can call this.
#[receive(contract = "ajora", name = "resume", mutable, error = "Error")]
fn resume(ctx: &ReceiveContext, host: &mut Host<State>) -> ReceiveResult<()> {
    let sender = match ctx.sender() {
        Address::Account(account) => account,
        Address::Contract(_) => bail!(Error::NotOperator.into()),
    };
    let state = host.state_mut();
    ensure!(sender == state.operator, Error::NotOperator.into());
    state.paused = false;
    Ok(())
}

/// View the current state of the circle: the public record.
#[receive(contract = "ajora", name = "view", return_value = "ViewState", error = "Error")]
fn view(_ctx: &ReceiveContext, host: &Host<State>) -> ReceiveResult<ViewState> {
    let state = host.state();
    Ok(ViewState {
        operator: state.operator,
        contribution_amount: state.contribution_amount,
        members: state.members.clone(),
        contributed: state.contributed.clone(),
        turn: state.turn,
        recipient: state.members[state.turn as usize],
        paused: state.paused,
    })
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use concordium_smart_contract_testing::*;
    // `concordium_std` also exports a `Chain` type; pin the name to the
    // testing library's chain.
    use concordium_smart_contract_testing::Chain;

    /// Path to the compiled module, produced by `cargo concordium build`.
    /// When the tests are run via `cargo concordium test`, the module is
    /// loaded from the environment instead (see `load_module`).
    const MODULE_PATH: &str =
        concat!(env!("CARGO_MANIFEST_DIR"), "/concordium-out/module.wasm.v1");

    const OPERATOR: AccountAddress = AccountAddress([0; 32]);
    const ALICE: AccountAddress = AccountAddress([1; 32]);
    const BOB: AccountAddress = AccountAddress([2; 32]);
    const CAROL: AccountAddress = AccountAddress([3; 32]);
    const OUTSIDER: AccountAddress = AccountAddress([9; 32]);

    /// The fixed contribution per member per round: 10 CCD.
    const CONTRIBUTION: Amount = Amount {
        micro_ccd: 10_000_000,
    };
    /// The pot for a full round of the three-member test circle: 30 CCD.
    const POT: Amount = Amount {
        micro_ccd: 30_000_000,
    };
    /// Starting balance of every test account: 1000 CCD.
    const INITIAL_BALANCE: Amount = Amount {
        micro_ccd: 1_000_000_000,
    };

    /// Create a chain with all test accounts funded, deploy the module and
    /// initialise a three-member circle (Alice, Bob, Carol) operated by
    /// OPERATOR.
    fn setup() -> (Chain, ContractAddress) {
        let mut chain = Chain::new();
        for account in [OPERATOR, ALICE, BOB, CAROL, OUTSIDER] {
            chain.create_account(Account::new(account, INITIAL_BALANCE));
        }
        // Load the compiled module: from the environment when run via
        // `cargo concordium test`, otherwise from the build output.
        let module = match module_load_output() {
            Ok(module) => module,
            Err(_) => module_load_v1(MODULE_PATH).expect(
                "Failed to load the Wasm module. Build it first with `cargo concordium build`.",
            ),
        };
        let deployment = chain
            .module_deploy_v1(Signer::with_one_key(), OPERATOR, module)
            .expect("module deployment should succeed");
        let params = InitParams {
            contribution_amount: CONTRIBUTION,
            members: std::vec![ALICE, BOB, CAROL],
        };
        let initialization = chain
            .contract_init(
                Signer::with_one_key(),
                OPERATOR,
                Energy::from(100_000),
                InitContractPayload {
                    amount: Amount::zero(),
                    mod_ref: deployment.module_reference,
                    init_name: OwnedContractName::new_unchecked(
                        std::format!("init_{}", CONTRACT_NAME).into(),
                    ),
                    param: OwnedParameter::from_serial(&params)
                        .expect("parameter serialisation should succeed"),
                },
            )
            .expect("contract initialisation should succeed");
        (chain, initialization.contract_address)
    }

    fn update(
        chain: &mut Chain,
        contract_address: ContractAddress,
        sender: AccountAddress,
        receive_name: &str,
        amount: Amount,
    ) -> Result<ContractInvokeSuccess, ContractInvokeError> {
        chain.contract_update(
            Signer::with_one_key(),
            sender,
            Address::Account(sender),
            Energy::from(100_000),
            UpdateContractPayload {
                amount,
                address: contract_address,
                receive_name: OwnedReceiveName::new_unchecked(
                    std::format!("{}.{}", CONTRACT_NAME, receive_name).into(),
                ),
                message: OwnedParameter::empty(),
            },
        )
    }

    fn contribute(
        chain: &mut Chain,
        contract_address: ContractAddress,
        member: AccountAddress,
        amount: Amount,
    ) -> Result<ContractInvokeSuccess, ContractInvokeError> {
        update(chain, contract_address, member, "contribute", amount)
    }

    fn get_view(chain: &Chain, contract_address: ContractAddress) -> ViewState {
        let result = chain
            .contract_invoke(
                OPERATOR,
                Address::Account(OPERATOR),
                Energy::from(100_000),
                UpdateContractPayload {
                    amount: Amount::zero(),
                    address: contract_address,
                    receive_name: OwnedReceiveName::new_unchecked(
                        std::format!("{}.view", CONTRACT_NAME).into(),
                    ),
                    message: OwnedParameter::empty(),
                },
            )
            .expect("view should succeed");
        from_bytes(&result.return_value).expect("view return value should deserialise")
    }

    /// Assert that an update rejected with exactly the expected contract
    /// error.
    fn expect_reject(result: Result<ContractInvokeSuccess, ContractInvokeError>, expected: Error) {
        let error = result.expect_err("the update should have been rejected");
        let return_value = error
            .return_value()
            .expect("a contract rejection should carry a return value");
        let actual: Error =
            from_bytes(return_value).expect("the rejection should deserialise to the Error type");
        assert_eq!(actual, expected);
    }

    #[test]
    fn test_full_round_payout_and_turn_advance() {
        let (mut chain, contract_address) = setup();

        // Round 1: everyone contributes.
        contribute(&mut chain, contract_address, ALICE, CONTRIBUTION)
            .expect("Alice's contribution should succeed");
        contribute(&mut chain, contract_address, BOB, CONTRIBUTION)
            .expect("Bob's contribution should succeed");
        contribute(&mut chain, contract_address, CAROL, CONTRIBUTION)
            .expect("Carol's contribution should succeed");
        assert_eq!(chain.contract_balance(contract_address), Some(POT));

        let view = get_view(&chain, contract_address);
        assert_eq!(view.contributed, std::vec![true, true, true]);
        assert_eq!(view.turn, 0);
        assert_eq!(view.recipient, ALICE);

        // The operator triggers the payout; Alice (members[0]) receives the
        // whole pot. Because the operator invoked the payout, Alice's
        // balance grows by exactly the pot.
        let alice_before = chain.account_balance_available(ALICE).unwrap();
        update(&mut chain, contract_address, OPERATOR, "payout", Amount::zero())
            .expect("payout should succeed");
        let alice_after = chain.account_balance_available(ALICE).unwrap();
        assert_eq!(alice_after, alice_before + POT);
        assert_eq!(chain.contract_balance(contract_address), Some(Amount::zero()));

        // The turn advanced and the flags reset for round 2.
        let view = get_view(&chain, contract_address);
        assert_eq!(view.turn, 1);
        assert_eq!(view.recipient, BOB);
        assert_eq!(view.contributed, std::vec![false, false, false]);
    }

    #[test]
    fn test_second_round_pays_second_member() {
        let (mut chain, contract_address) = setup();

        // Round 1.
        for member in [ALICE, BOB, CAROL] {
            contribute(&mut chain, contract_address, member, CONTRIBUTION)
                .expect("round 1 contribution should succeed");
        }
        update(&mut chain, contract_address, OPERATOR, "payout", Amount::zero())
            .expect("round 1 payout should succeed");

        // Round 2: everyone contributes again, then a member (not the
        // operator) triggers the payout. Bob (members[1]) receives the pot.
        for member in [ALICE, BOB, CAROL] {
            contribute(&mut chain, contract_address, member, CONTRIBUTION)
                .expect("round 2 contribution should succeed");
        }
        assert_eq!(chain.contract_balance(contract_address), Some(POT));
        let bob_before = chain.account_balance_available(BOB).unwrap();
        update(&mut chain, contract_address, CAROL, "payout", Amount::zero())
            .expect("round 2 payout should succeed");
        let bob_after = chain.account_balance_available(BOB).unwrap();
        // Carol invoked the payout and paid the fee, so Bob's balance grows
        // by exactly the pot.
        assert_eq!(bob_after, bob_before + POT);
        assert_eq!(chain.contract_balance(contract_address), Some(Amount::zero()));

        let view = get_view(&chain, contract_address);
        assert_eq!(view.turn, 2);
        assert_eq!(view.recipient, CAROL);
        assert_eq!(view.contributed, std::vec![false, false, false]);
    }

    #[test]
    fn test_wrong_amount_rejected() {
        let (mut chain, contract_address) = setup();
        let result = contribute(&mut chain, contract_address, ALICE, Amount::from_ccd(9));
        expect_reject(result, Error::WrongAmount);
        // Nothing was recorded and the contract received nothing.
        let view = get_view(&chain, contract_address);
        assert_eq!(view.contributed, std::vec![false, false, false]);
        assert_eq!(chain.contract_balance(contract_address), Some(Amount::zero()));
    }

    #[test]
    fn test_non_member_rejected() {
        let (mut chain, contract_address) = setup();
        let result = contribute(&mut chain, contract_address, OUTSIDER, CONTRIBUTION);
        expect_reject(result, Error::NotMember);
    }

    #[test]
    fn test_double_contribution_rejected() {
        let (mut chain, contract_address) = setup();
        contribute(&mut chain, contract_address, ALICE, CONTRIBUTION)
            .expect("first contribution should succeed");
        let result = contribute(&mut chain, contract_address, ALICE, CONTRIBUTION);
        expect_reject(result, Error::AlreadyContributed);
    }

    #[test]
    fn test_payout_before_round_complete_rejected() {
        let (mut chain, contract_address) = setup();
        contribute(&mut chain, contract_address, ALICE, CONTRIBUTION)
            .expect("contribution should succeed");
        let result = update(&mut chain, contract_address, OPERATOR, "payout", Amount::zero());
        expect_reject(result, Error::RoundIncomplete);
    }

    #[test]
    fn test_pause_permissions_and_effect() {
        let (mut chain, contract_address) = setup();

        // A member cannot pause the circle.
        let result = update(&mut chain, contract_address, ALICE, "set_paused", Amount::zero());
        expect_reject(result, Error::NotOperator);

        // The operator pauses; contributions are now rejected.
        update(&mut chain, contract_address, OPERATOR, "set_paused", Amount::zero())
            .expect("operator should be able to pause");
        assert!(get_view(&chain, contract_address).paused);
        let result = contribute(&mut chain, contract_address, ALICE, CONTRIBUTION);
        expect_reject(result, Error::Paused);

        // The operator resumes; contributions work again.
        update(&mut chain, contract_address, OPERATOR, "resume", Amount::zero())
            .expect("operator should be able to resume");
        assert!(!get_view(&chain, contract_address).paused);
        contribute(&mut chain, contract_address, ALICE, CONTRIBUTION)
            .expect("contribution after resume should succeed");
    }
}
