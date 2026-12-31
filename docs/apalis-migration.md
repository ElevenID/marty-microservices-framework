# Native Apalis PostgreSQL outbox migration

MMF's `postgres` feature now uses Apalis PostgreSQL as its **only** production
outbox. The `apalis-qualification` feature remains an alias for compatibility.
Marty owns the canonical message envelope, partition hash, transport port and
durable inbox; Apalis owns transactional job storage, leases, claims, polling,
retry scheduling, acknowledgement, recovery, replay, expiry and retention.
No second queue, broker or service is necessary.

## Contributions and dependencies

- [Apalis core claim fencing](https://github.com/apalis-dev/apalis/pull/853)
- [Apalis PostgreSQL claim fencing](https://github.com/apalis-dev/apalis-postgres/pull/158)
- [Fork queue contracts](https://github.com/ElevenID/apalis-postgres/pull/1)
- [Fork routing, retention and administration](https://github.com/ElevenID/apalis-postgres/pull/2)

The last two PRs are stacked on the claim-fencing branch for future upstream
contribution. The workspace pins the MIT-licensed forks. **Cargo patches in a
dependency workspace do not propagate**: the application root must copy the
two patches from MMF's root Cargo.toml and update its MMF revisions and lockfile.
The temporary Git dependencies disable the existing public compiler cache.
Use a single consistent apalis-core source throughout the dependency graph.

## API and behavior

Auth and Organization on the indexed marty-ui default branch use
`PostgresOutboxStore::new`, `migrate`, `health`, `enqueue`,
`enqueue_in_transaction` and `run_outbox_dispatcher`. Those signatures remain.
The custom public `OutboxLeaseStore`, `dispatch_outbox_once`, dispatch report,
manual claim/failure/ack methods and old outbox admin methods are removed. No
production callers of these were found in the indexed default branches; verify
active branches before integration. Adopt `outbox_queries` (re-exported native
queries) for global-key lookup, exhausted listing, metadata-filtered historical
selection, replay, expiry scrubbing and terminal cleanup; use the native task
ID separately from the canonical Marty message ID. `cleanup` retains the
transactional native terminal/inbox cleanup operation. Inbox insertion and
transactional enqueue semantics are unchanged.

Native queues are `mmf.outbox/<source_service>`. The canonical ID is a database-
global idempotency key; partition filters use the existing stable hash. Native
order is priority, zero-padded creation milliseconds/canonical ID, due time and
native ID. All-partition workers see all source partitions. A single worker
processes messages serially; multiple workers may complete out of claim order.
Due time and retry-after delays retain milliseconds. The worker checks claim
validity and expiry against the database immediately before publish. A claim
lost while an external side effect is in progress cannot undo that side effect:
delivery remains at-least-once, and the receiver must be idempotent.
Unfinished expired work is scrubbed to a redacted envelope while preserving its
identity; completed jobs retain the original payload until terminal cleanup.
A scrubbed terminal record is now eligible for terminal cleanup.

## Fresh installation

Call the existing store `migrate()` before enqueuing or starting the worker.
This creates the Apalis schema and native migrations plus the independent MMF inbox. Fresh installations use the extension-free fork baseline. The obsolete schema is kept as a test fixture, not a production migration.
When an old outbox table exists, startup fails with an explicit cutover
instruction. Apply only with a database role authorized to create the required
schema and migrate data; fresh setup does not require extensions or CREATE on public. Existing Apalis hstore metadata is upgraded in place to JSONB without removing shared extensions.

## Existing installation: explicit cutover

1. Stop **every old producer and dispatcher** for this database, including
   Auth and Organization. Prevent deployment automation from restarting an
   old version. Take and verify a database backup and reconcile any in-flight
   external publishes. No mixed-version operation is supported.
2. Build the new MMF revision and downstream applications with the same fork
   patches. Update downstream acceptance assertions from the legacy outbox
   table to the native Apalis schema. Qualify the target database role and
   application integration before scheduling cutover.
3. Run the one-time database-wide operator command from this MMF checkout
   (provide the database URL through the environment, not command arguments):

   ```sh
   cargo run --locked -p mmf-messaging --features postgres \
     --example migrate_apalis_outbox -- --confirm-all-legacy-workers-stopped
   ```

   Environment variable: `MMF_MIGRATION_DATABASE_URL`. Alternatively invoke
   `PostgresOutboxStore::migrate_legacy_outbox()` explicitly from an operator
   process. It acquires the migration lock, copies the old table under an
   exclusive table lock, and drops that table in the **same transaction**.
   Global-key collisions or SQL errors roll back the transfer. All source
   queues are moved; the durable inbox is not modified. Calling again is a
   no-op. Completed and dead-letter records, original payload metadata and
   partition/order/expiry are retained. Previously processing work is
   requeued, allowing one replacement attempt because delivery outcome is
   unknown; downstream idempotency is required. Expired work is ineligible
   and scrubbed by native maintenance.
4. Smoke-test the new producer, worker, inbox and native queue administration.
   Do not restart an old binary: its migration could recreate an empty legacy
   table. After new delivery begins, restoring an old backup alone is not
   a lossless rollback; reconcile new records and side effects first.

No production database has been migrated by this branch.

## Qualification and remaining gates

Use a **disposable** PostgreSQL database only. The legacy migration test
creates and drops the old table. Point both MMF test URL environment variables
at that database.

```sh
cargo clippy --locked -p mmf-messaging --features apalis-qualification --all-targets -- -D warnings
cargo test --locked -p mmf-messaging --features apalis-qualification
cargo test --locked -p mmf-messaging --features apalis-qualification \
  --test apalis_qualification -- --ignored --nocapture
cargo test --locked -p mmf-messaging --features postgres \
  --test postgres_outbox_behavior -- --ignored --test-threads=1 --nocapture
```

Live PostgreSQL 18.7: 16 fork library tests, three native MMF qualification
tests, seven MMF unit tests and two production adapter tests passed. Adapter
tests exercise real native-worker delivery/retry, transaction rollback,
deduplication, inbox, explicit cutover with legacy state and atomic rollback
on collision. Remaining: downstream root pin/lockfile and acceptance updates,
full downstream restricted-role acceptance, process-crash/sustained-load and
production cutover rehearsal. The native fork was qualified under a restricted role without pgcrypto or hstore. The generic in-memory store and domain inbox
remain independent. See [workflow adoption decision](apalis-workflow-adoption.md); Marty protocol flow
orchestration, approvals, delegation and authorization are not a generic DAG.
