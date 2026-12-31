# Apalis migration: deletion-first qualification

Apalis is proposed to replace MMF-owned generic PostgreSQL job infrastructure, not Marty domain policy or the durable inbox. The initial branch pins `apalis-postgres` 1.3.0 (MIT) and resolves `apalis-core` 1.5.0 on the existing SQLx 0.9 stack. No additional service or broker is required. The `apalis-qualification` feature is opt-in and does not change runtime behavior.

## Qualification

Use a **disposable PostgreSQL database** (the upstream migrations create the `apalis` schema, SQL migration history and extensions). Never use a production or MMF application database for this experiment.

```sh
cargo clippy --locked -p mmf-messaging --features apalis-qualification --all-targets -- -D warnings
MMF_APALIS_TEST_URL=postgresql://localhost/apalis_test \
  cargo test --locked -p mmf-messaging --features apalis-qualification \
  --test apalis_qualification -- --ignored --nocapture
```

The qualification deliberately demands stale acknowledgements affect zero rows after a task is recovered and claimed by the same worker identity. Native `handle_results` in the inspected version checks the worker ID, not a claim generation; its current SQL fails this test. On PostgreSQL 18.7, the qualification reached the final assertion after rollback, native claim/recovery and rejection of an unrelated worker all succeeded. A stale acknowledgement from the recovered worker identity affected one row (expected zero). The test uses native enqueue, claim, lock, recovery and acknowledgement APIs; it is ignored by ordinary tests until the explicit database qualification is requested. No workaround that weakens fencing is acceptable.

## Migration sequence and deletion gates

1. **Upstream claim fencing:** reproduce the same-worker stale result failure; work with Apalis maintainers on an opaque per-claim identity checked on acknowledgement and recovery (or prove an equivalent invariant). Ensure successful current-owner acknowledgement, stale rejection, crash recovery, and concurrent claim exclusion. Prefer an upstream release or maintained upstream-bound fork, not a second custom MMF queue.
2. **Outbox semantics:** qualify transactional submission/rollback, queue isolation, duplicate rejection, priority, deterministic ordering, partition routing, expiry, delay precision, retry exhaustion and replay. The PostgreSQL backend decodes native task IDs as ULIDs; keep the canonical Marty message ID separate and use an appropriately scoped idempotency key. The native queue currently schedules in seconds and MMF exposes milliseconds; no silent truncation or early delivery. Preserve the canonical message metadata, delivery guarantee and durable inbox. Establish how existing pending/dead-letter records are drained or migrated without dual dispatch or data loss.
3. **Delete queue implementation:** once equivalent, replace `postgres_outbox.rs` queue SQL, claim/retry/acknowledgement and recovery operations with native calls. Keep only the small domain adapter and independent inbox behavior; remove the obsolete outbox schema only after a safe migration. Replace custom `outbox_dispatcher.rs` polling, retry and worker lifecycle with native Apalis workers. Remove superseded implementation-only tests while retaining external contract/security tests.
4. **Consumers and jobs:** migrate MMF-owned background tasks one at a time. Retire unnecessary runtime glue rather than introducing parallel worker abstractions. No changes to OID4VCgo or midPoint integration as part of this phase.
5. **Workflow boundaries:** evaluate `apalis-workflow` for generic scheduling/DAG execution separately. Marty protocol flow orchestration, human approval/wait, compensation, delegation and authorization semantics are not proven replaceable by a DAG. Preserve them unless equivalent behavior is qualified.

Report actual net handwritten production lines removed by subsystem, dependency/runtime footprint and remaining blockers at each step. Do not count added tests or dependency lockfile lines as production code. The first qualification milestone intentionally deletes no production lines; the existing delivery path remains active.
