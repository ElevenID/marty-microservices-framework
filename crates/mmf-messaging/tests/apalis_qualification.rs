//! Qualification of the upstream `PostgreSQL` queue before replacing the fenced outbox.
#![cfg(feature = "apalis-qualification")]

use apalis_core::worker::context::WorkerContext;
use apalis_core::{
    backend::persistence::ClaimToken,
    task::{builder::TaskBuilder, status::Status},
};
use apalis_postgres::{Config, PostgresStorage, queries};
use serde_json::json;
use sqlx::{Acquire, PgPool};

fn claim(task: &apalis_postgres::PgTask) -> queries::ClaimedTask {
    queries::ClaimedTask {
        task_id: task.task_id().expect("native ULID").clone(),
        claim_token: task
            .ctx()
            .data()
            .get::<ClaimToken>()
            .expect("native claim token")
            .clone(),
    }
}

fn acknowledgement(claim: &queries::ClaimedTask, attempt: usize) -> queries::ClaimedResult {
    queries::ClaimedResult {
        claim_token: claim.claim_token.clone(),
        result: queries::ResultPayload {
            task_id: claim.task_id.clone(),
            attempt,
            status: Status::Done,
            result: Ok(json!(null)),
        },
    }
}

async fn assert_transaction_rollback(pool: &PgPool, queue: &str, task: apalis_postgres::PgTask) {
    let mut tx = pool.begin().await.expect("begin rollback case");
    queries::push_tasks(&mut *tx, queue, vec![task])
        .await
        .expect("enqueue");
    tx.rollback().await.expect("rollback enqueue");
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM apalis.jobs WHERE job_type = $1")
        .bind(queue)
        .fetch_one(pool)
        .await
        .expect("count after rollback");
    assert_eq!(count, 0);
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL database; see docs/apalis-migration.md"]
async fn native_queue_transaction_and_acknowledgement_contract() {
    let url = std::env::var("MMF_APALIS_TEST_URL").expect("disposable PostgreSQL URL required");
    let pool = PgPool::connect(&url).await.expect("connect PostgreSQL");
    PostgresStorage::<()>::setup(&pool)
        .await
        .expect("native migrations");
    let queue = format!("mmf-apalis-{}", uuid::Uuid::new_v4());
    let worker = WorkerContext::new(&queue);
    let task = || {
        TaskBuilder::new(b"payload".to_vec())
            .idempotency_key("message-1")
            .max_attempts(4)
            .run_at_timestamp(0)
            .build()
    };

    assert_transaction_rollback(&pool, &queue, task()).await;

    // All remaining fixtures live inside a single rolled-back transaction.
    let mut tx = pool.begin().await.expect("begin qualification");
    sqlx::query("INSERT INTO apalis.workers (id, worker_type, storage_name, layers, last_seen) VALUES ($1, $1, 'postgres', '', now())")
        .bind(&queue).execute(&mut *tx).await.expect("worker fixture");
    queries::push_tasks(&mut *tx, &queue, vec![task()])
        .await
        .expect("enqueue");
    // Native deduplication is queue scoped and duplicate errors roll back only the savepoint.
    let mut duplicate = tx.begin().await.expect("duplicate savepoint");
    assert!(
        queries::push_tasks(&mut *duplicate, &queue, vec![task()])
            .await
            .is_err()
    );
    duplicate.rollback().await.expect("duplicate rollback");
    let other_queue = format!("{queue}-other");
    queries::push_tasks(&mut *tx, &other_queue, vec![task()])
        .await
        .expect("isolated queue");
    let config = Config::default().queue(&queue).batch_size(1);
    let first = queries::fetch_next(&mut *tx, &config, &worker)
        .await
        .expect("claim");
    assert_eq!(first[0].args, b"payload");
    let first = claim(&first[0]);
    assert_eq!(
        queries::lock_tasks(&mut *tx, std::slice::from_ref(&first), &queue)
            .await
            .expect("lock"),
        1
    );
    assert_eq!(
        queries::reenqueue_abandoned(&mut *tx, &queue, &queue, std::slice::from_ref(&first))
            .await
            .expect("recover"),
        1
    );
    let second = queries::fetch_next(&mut *tx, &config, &worker)
        .await
        .expect("reclaim");
    let second = claim(&second[0]);
    assert_eq!(first.task_id, second.task_id);
    assert_ne!(first.claim_token, second.claim_token);
    assert_eq!(
        queries::lock_tasks(&mut *tx, std::slice::from_ref(&first), &queue)
            .await
            .expect("stale lock"),
        0
    );
    assert_eq!(
        queries::reenqueue_abandoned(&mut *tx, &queue, &queue, std::slice::from_ref(&first))
            .await
            .expect("stale recovery"),
        0
    );
    assert_eq!(
        queries::lock_tasks(&mut *tx, std::slice::from_ref(&second), &queue)
            .await
            .expect("relock"),
        1
    );
    assert_eq!(
        queries::handle_results(&mut *tx, &[acknowledgement(&second, 2)], "unrelated-worker")
            .await
            .expect("foreign acknowledgement"),
        0
    );
    assert_eq!(
        queries::handle_results(&mut *tx, &[acknowledgement(&first, 1)], &queue)
            .await
            .expect("stale acknowledgement"),
        0
    );
    assert_eq!(
        queries::handle_results(&mut *tx, &[acknowledgement(&second, 2)], &queue)
            .await
            .expect("current acknowledgement"),
        1
    );
    assert_eq!(
        queries::handle_results(&mut *tx, &[acknowledgement(&second, 2)], &queue)
            .await
            .expect("duplicate acknowledgement"),
        0
    );
    tx.rollback().await.expect("rollback fixtures");
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL database; see docs/apalis-migration.md"]
async fn native_priority_scheduling_and_retry_exhaustion_contract() {
    let url = std::env::var("MMF_APALIS_TEST_URL").expect("disposable PostgreSQL URL required");
    let pool = PgPool::connect(&url).await.expect("connect PostgreSQL");
    PostgresStorage::<()>::setup(&pool)
        .await
        .expect("native migrations");
    let queue = format!("mmf-apalis-priority-{}", uuid::Uuid::new_v4());
    let worker = WorkerContext::new(&queue);
    let config = Config::default().queue(&queue).batch_size(1);
    let mut tx = pool.begin().await.expect("begin qualification");
    sqlx::query(
        "INSERT INTO apalis.workers (id, worker_type, storage_name) VALUES ($1,$1,'postgres')",
    )
    .bind(&queue)
    .execute(&mut *tx)
    .await
    .expect("worker fixture");
    let task = |payload: &[u8], priority, run_at| {
        TaskBuilder::new(payload.to_vec())
            .priority(priority)
            .run_at_timestamp(run_at)
            .max_attempts(1)
            .build()
    };
    queries::push_tasks(
        &mut *tx,
        &queue,
        vec![
            task(b"low", 1, 0),
            task(b"high", 10, 0),
            task(b"future", 100, 4_102_444_800),
        ],
    )
    .await
    .expect("enqueue");
    let high = queries::fetch_next(&mut *tx, &config, &worker)
        .await
        .expect("priority claim");
    assert_eq!(high[0].args, b"high");
    let mut failed = acknowledgement(&claim(&high[0]), 1);
    failed.result.status = Status::Failed;
    failed.result.result = Err("delivery failure".into());
    assert_eq!(
        queries::handle_results(&mut *tx, &[failed], &queue)
            .await
            .expect("exhausted attempt"),
        1
    );
    let low = queries::fetch_next(&mut *tx, &config, &worker)
        .await
        .expect("next due claim");
    assert_eq!(low[0].args, b"low");
    assert_eq!(
        queries::handle_results(&mut *tx, &[acknowledgement(&claim(&low[0]), 1)], &queue)
            .await
            .expect("complete"),
        1
    );
    assert!(
        queries::fetch_next(&mut *tx, &config, &worker)
            .await
            .expect("no remaining due jobs")
            .is_empty()
    );
    tx.rollback().await.expect("rollback fixtures");
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL database; see docs/apalis-migration.md"]
async fn native_global_id_lease_and_replay_contract() {
    use apalis_postgres::{GlobalIdempotencyKey, RunAtMillis};
    use std::time::Duration;
    let url = std::env::var("MMF_APALIS_TEST_URL").expect("disposable PostgreSQL URL required");
    let pool = PgPool::connect(&url).await.expect("connect");
    PostgresStorage::<()>::setup(&pool)
        .await
        .expect("migrations");
    let queue = format!("mmf-apalis-global-{}", uuid::Uuid::new_v4());
    let worker = WorkerContext::new(&queue);
    let config = Config::default()
        .queue(&queue)
        .batch_size(1)
        .claim_timeout(Duration::from_secs(60));
    let mut tx = pool.begin().await.expect("transaction");
    sqlx::query(
        "INSERT INTO apalis.workers (id, worker_type, storage_name) VALUES ($1,$1,'postgres')",
    )
    .bind(&queue)
    .execute(&mut *tx)
    .await
    .expect("worker fixture");
    let task = || {
        TaskBuilder::new(b"canonical message".to_vec())
            .data(GlobalIdempotencyKey(queue.clone()))
            .data(RunAtMillis(1_001))
            .max_attempts(1)
            .build()
    };
    queries::push_tasks(&mut *tx, &queue, vec![task()])
        .await
        .expect("enqueue");
    let mut duplicate = tx.begin().await.expect("savepoint");
    assert!(
        queries::push_tasks(&mut *duplicate, &format!("{queue}-other"), vec![task()])
            .await
            .is_err()
    );
    duplicate.rollback().await.expect("rollback");
    let first = queries::fetch_next(&mut *tx, &config, &worker)
        .await
        .expect("claim");
    assert_eq!(
        first[0].ctx().data().get::<RunAtMillis>(),
        Some(&RunAtMillis(1_001))
    );
    let first = claim(&first[0]);
    sqlx::query(
        "UPDATE apalis.jobs SET claim_expires_at=clock_timestamp()-interval '1 second' WHERE id=$1",
    )
    .bind(first.task_id.to_string())
    .execute(&mut *tx)
    .await
    .expect("expire claim");
    assert_eq!(
        queries::handle_results(&mut *tx, &[acknowledgement(&first, 1)], &queue)
            .await
            .expect("stale ack"),
        0
    );
    assert!(
        queries::fetch_next(&mut *tx, &config, &worker)
            .await
            .expect("recover exhausted claim")
            .is_empty()
    );
    assert!(
        queries::retry_exhausted(&mut *tx, &queue, &first.task_id)
            .await
            .expect("replay")
    );
    let second = queries::fetch_next(&mut *tx, &config, &worker)
        .await
        .expect("reclaim");
    assert_eq!(second[0].args, b"canonical message");
    let second = claim(&second[0]);
    assert_eq!(first.task_id, second.task_id);
    assert_ne!(first.claim_token, second.claim_token);
    assert_eq!(
        queries::handle_results(&mut *tx, &[acknowledgement(&first, 1)], &queue)
            .await
            .expect("stale ack"),
        0
    );
    assert_eq!(
        queries::handle_results(&mut *tx, &[acknowledgement(&second, 1)], &queue)
            .await
            .expect("current ack"),
        1
    );
    tx.rollback().await.expect("rollback fixtures");
}
