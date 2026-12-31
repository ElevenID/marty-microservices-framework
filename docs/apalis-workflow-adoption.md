# Apalis workflow adoption decision

## Existing boundary

Reviewed `apalis-workflow` 1.1.1 and the indexed Application default branch
(`891cda2b`). The PostgreSQL fork's native `test_workflow_complete` exercises
a typed stepped pipeline on the restricted-role database. It passed. No
application production caller of MMF's `WorkflowExecution`, `WorkflowDefinition`,
`WorkflowRepository`, `WorkflowActionProvider` or saga executor was found in
the inspected Application Rust tree. MMF Patterns re-exports some of those
types. Flow's only direct MMF workflow dependency is `WorkflowRetryPolicy`
in `services/flow/src/domain.rs`, used to compute callback backoff.

The approximately 714-line MMF workflow module plus its tests is therefore
a candidate for deletion, not for a wholesale adapter around Apalis. Confirm
other repositories and in-flight integrations/SDK consumers before deleting
the public exports. Preserve the callback backoff contract until its queue
moves to native Apalis. Marty flow graphs are evaluated by
`marty_verification::flow`; definition, protocol state, approvals, delegation,
authorization and credential lifecycle remain authoritative Marty domain data.

## Native reuse

- Use ordinary Apalis jobs for a single durable asynchronous operation:
  delivery, retry, timing, claims and queue administration.
- Use `SteppedFlow` for a statically defined typed multi-step worker pipeline.
- Use `GraphFlow` for static DAG dependencies, fan-out and joins. It has
  typed Rust graph construction, metadata for task relationships, and result
  waiting through the backend. Do not translate existing Marty dynamic flow
  definitions into two independent sources of truth.
- Adopt no custom MMF workflow facade unless a concrete caller needs one.

## Upstream gap

The current workflow graph service enqueues successor jobs with newly
generated IDs; fan-out calls the backend separately for each child
(`graph/service.rs`, `fan_out_next_nodes`). A crash or partial enqueue
before parent acknowledgement can create duplicate successors upon replay.
Core claim fencing prevents stale ACK, but not repeated side effects.
The existing happy-path stepped workflow test does not qualify this window.

Propose an additive fork change only when selecting the first production
pipeline: durable workflow-instance and edge/step keys, idempotent insertion
of successors, and a backend capability for atomic fenced parent completion
plus successor enqueue (or a durable transition record with recoverable
idempotent successors). Test duplicate parent execution, partial fan-out,
join retries, killed/expired parent, worker crash, and concurrent replay.
Keep generic change in the Apalis forks; never implement another MMF DAG.
A generic saga compensation primitive would need a separate documented
contract and failure tests, not a claim that graph support supplies it.

## Migration order

1. Finish Auth and Organization native outboxes and application qualification.
2. Move Flow callback delivery to an Apalis queue, preserving the service's
   signing secret, endpoint validation, retention, retry/callback identity
   and transactional event creation. Audit `callback_delivery.rs` and
   the repository's claim/mark/retry SQL; those are additional deletion
   targets. This is an ordinary job, not a DAG.
3. Audit all public MMF consumers, eliminate the remaining retry-policy
   dependency, delete the unused workflow/saga state machine and redundant
   tests/re-exports rather than replace unused code. Account for the breaking
   public API in release notes.
4. Select an actual multi-step technical pipeline, add the upstream
   crash-safe workflow capability and qualify it before adoption. Keep
   dynamic Marty authorization and protocol decisions in their domain owners.

No workflow production code or database migration is proposed in this
investigation; it defines the boundary and deletion order.
