//! Qualification of the upstream `PostgreSQL` queue before replacing the fenced outbox.
#![cfg(feature = "apalis-qualification")]

use apalis_core::task::{builder::TaskBuilder, status::Status};
use apalis_core::worker::context::WorkerContext;
use apalis_postgres::{Config, PostgresStorage, queries};
use serde_json::json;
use sqlx::PgPool;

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

    let mut tx = pool.begin().await.expect("begin rollback case");
    queries::push_tasks(&mut *tx, &queue, vec![task()])
        .await
        .expect("enqueue");
    tx.rollback().await.expect("rollback enqueue");
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM apalis.jobs WHERE job_type = $1")
        .bind(&queue)
        .fetch_one(&pool)
        .await
        .expect("count after rollback");
    assert_eq!(count, 0);

    // All remaining fixtures live inside a single rolled-back transaction.
    let mut tx = pool.begin().await.expect("begin qualification");
    sqlx::query("INSERT INTO apalis.workers (id, worker_type, storage_name, layers, last_seen) VALUES ($1, $1, 'postgres', '', now())")
        .bind(&queue).execute(&mut *tx).await.expect("worker fixture");
    queries::push_tasks(&mut *tx, &queue, vec![task()])
        .await
        .expect("enqueue");
    let config = Config::default().queue(&queue).batch_size(1);
    let first = queries::fetch_next(&mut *tx, &config, &worker)
        .await
        .expect("claim");
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].args, b"payload");
    let task_id = first[0].task_id().expect("native ULID").clone();
    let id = task_id.to_string();
    assert_eq!(
        queries::lock_tasks(&mut *tx, std::slice::from_ref(&id), &queue)
            .await
            .expect("lock"),
        1
    );
    let stale = queries::ResultPayload {
        task_id,
        attempt: 1,
        status: Status::Done,
        result: Ok(json!(null)),
    };
    assert_eq!(
        queries::reenqueue_abandoned(&mut *tx, &queue, &queue, std::slice::from_ref(&id))
            .await
            .expect("recover"),
        1
    );
    assert_eq!(
        queries::fetch_next(&mut *tx, &config, &worker)
            .await
            .expect("reclaim")
            .len(),
        1
    );
    assert_eq!(
        queries::lock_tasks(&mut *tx, std::slice::from_ref(&id), &queue)
            .await
            .expect("relock"),
        1
    );
    // A different worker cannot acknowledge the lock.
    assert_eq!(
        queries::handle_results(&mut *tx, &[&stale], "unrelated-worker")
            .await
            .expect("foreign acknowledgement"),
        0
    );
    // Migration blocker: the old attempt must not acknowledge a reclaimed task.
    // This intentionally fails until the upstream contract supports claim fencing.
    let affected = queries::handle_results(&mut *tx, &[&stale], &queue)
        .await
        .expect("stale acknowledgement");
    tx.rollback().await.expect("rollback fixtures");
    assert_eq!(
        affected, 0,
        "stale acknowledgement accepted after same-worker recovery"
    );
}
