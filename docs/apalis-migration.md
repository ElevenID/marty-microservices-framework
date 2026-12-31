# Apalis migration: deletion-first qualification

Apalis is proposed to replace MMF-owned generic PostgreSQL job infrastructure, not Marty domain policy or the durable inbox. The branch pins the MIT-licensed ElevenID forks of `apalis-postgres` 1.3.0 and `apalis-core` 1.5.0 on the existing SQLx 0.9 stack. The commit-pinned root Cargo patches are temporary until compatible upstream releases are available. The existing public compiler cache intentionally disables itself for non-registry sources. No additional service or broker is required. The `apalis-qualification` feature is opt-in and does not change runtime behavior.

## Qualification

Use a **disposable PostgreSQL database** (the upstream migrations create the `apalis` schema, SQL migration history and extensions). Never use a production or MMF application database for this experiment.

```sh
cargo clippy --locked -p mmf-messaging --features apalis-qualification --all-targets -- -D warnings
MMF_APALIS_TEST_URL=postgresql://localhost/apalis_test \
  cargo test --locked -p mmf-messaging --features apalis-qualification \
  --test apalis_qualification -- --ignored --nocapture
```

The original upstream version accepted a stale acknowledgement after same-worker recovery (one row affected instead of zero). Both forks now carry an opaque per-claim token from PostgreSQL through the worker's persistence events. Upstream contributions are open: [Apalis core #853](https://github.com/apalis-dev/apalis/pull/853) and [PostgreSQL #158](https://github.com/apalis-dev/apalis-postgres/pull/158).

Live PostgreSQL 18.7 qualification with the pinned commits passes transactional rollback, queue-scoped duplicate rejection and isolation, fresh claim identity on recovery, rejection of stale lock/recovery/acknowledgement operations and acceptance of exactly one current-claim acknowledgement. The second qualification also passes native priority selection, future-job exclusion at second precision, and retry exhaustion after a recorded failure. Existing MMF messaging and PostgreSQL outbox contracts also pass. The native backend still delivers at least once; consumers must remain idempotent. No production worker is switched until the remaining contracts are qualified. Stop old Apalis workers before applying the fork's migration; mixed-version workers are unsupported.

## Migration sequence and deletion gates

1. **Upstream claim fencing — implemented and submitted:** the same-worker regression and downstream qualification pass; upstream review is pending. The fork is pinned for qualification. Two concurrent database transactions now qualify distinct SKIP LOCKED claims; process-crash and sustained load qualification remain before cutover.
2. **Outbox semantics — substantially qualified:** Transactional submission/rollback, queue-local and opt-in database-global deduplication, native priority ordering, millisecond due-time via `RunAtMillis`, millisecond retry-after delays, persisted per-claim leases independent of worker heartbeat and exhausted-failure replay via `queries::retry_exhausted` are implemented in the [stacked fork PR](https://github.com/ElevenID/apalis-postgres/pull/1). The new MMF contract passes global duplicate rejection across queues, exact timestamp round-trip, expiry with stale acknowledgement rejection, exhausted replay and fresh claim identity. Native claims sort by priority, run_at and native ULID; MMF requires stable creation timestamp/canonical message ID ordering, so this is not exact ordering parity yet. Remaining gates: native partition routing (including all-partition workers), canonical creation ordering, payload retention/scrubbing, dead-letter listing and historical replay selection, integration with the native worker retry policy and migration of existing records without dual dispatch or data loss. Use the canonical Marty ID as a global idempotency key while retaining the native task ULID as a separate identifier. Preserve message metadata, delivery guarantee and the independent durable inbox.
3. **Delete queue implementation:** once equivalent, replace `postgres_outbox.rs` queue SQL, claim/retry/acknowledgement and recovery operations with native calls. Keep only the small domain adapter and independent inbox behavior; remove the obsolete outbox schema only after a safe migration. Replace custom `outbox_dispatcher.rs` polling, retry and worker lifecycle with native Apalis workers. Remove superseded implementation-only tests while retaining external contract/security tests.
4. **Consumers and jobs:** migrate MMF-owned background tasks one at a time. Retire unnecessary runtime glue rather than introducing parallel worker abstractions. No changes to OID4VCgo or midPoint integration as part of this phase.
5. **Workflow boundaries:** evaluate `apalis-workflow` for generic scheduling/DAG execution separately. Marty protocol flow orchestration, human approval/wait, compensation, delegation and authorization semantics are not proven replaceable by a DAG. Preserve them unless equivalent behavior is qualified.

Report actual net handwritten production lines removed by subsystem, dependency/runtime footprint and remaining blockers at each step. Do not count added tests or dependency lockfile lines as production code. No MMF production lines were removed in the qualification, claim-fencing or queue-contract milestones: the existing delivery path remains active. Do not introduce a parallel custom outbox; close the remaining native capability gaps, then switch and delete the legacy store and dispatcher together.

### Queue-contract qualification results

The fork branch `feat/queue-contracts` is stacked on claim fencing, not yet submitted to upstream separately. All 14 fork library tests pass on disposable PostgreSQL 18.7; all three downstream MMF qualification tests pass against the pinned fork. No production deployment or main merge has been performed.
