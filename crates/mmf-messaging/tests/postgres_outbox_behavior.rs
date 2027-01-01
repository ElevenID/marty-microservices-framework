#![cfg(feature = "postgres")]

use apalis_postgres::queries;
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::sync::watch;

use mmf_messaging::{
    DeliveryGuarantee, EventFilter, EventKind, MemoryTransport, Message, MessageConsumer,
    MessageMetadata, MessagePriority, MessageStatus, MessageTransport, MessagingConfig,
    MessagingPattern, OutboxDispatcherConfig, PostgresOutboxStore, Subscription,
    run_outbox_dispatcher,
};
use serde_json::json;
use sqlx::postgres::PgPoolOptions;

fn message(id: &str, now_ms: u64) -> Message {
    Message {
        metadata: MessageMetadata {
            message_id: id.into(),
            correlation_id: None,
            causation_id: None,
            tenant_id: Some("tenant-1".into()),
            source_service: None,
            target_service: None,
            trace_parent: None,
            created_at_ms: now_ms,
            scheduled_at_ms: None,
            expires_at_ms: None,
            schema_version: 1,
            content_type: "application/json".into(),
            content_encoding: "utf-8".into(),
            partition_key: Some("tenant-1".into()),
            ordering_key: None,
            deduplication_key: Some(id.into()),
            headers: BTreeMap::new(),
        },
        kind: EventKind::Domain,
        message_type: "contract.created".into(),
        pattern: MessagingPattern::PublishSubscribe,
        delivery_guarantee: DeliveryGuarantee::AtLeastOnce,
        priority: MessagePriority::Normal,
        status: MessageStatus::Pending,
        topic: "contract.events".into(),
        routing_key: "contract.created".into(),
        reply_to: None,
        payload: json!({"id": id}),
        retry_count: 0,
        max_retries: 1,
    }
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL database"]
async fn native_worker_retries_delivers_and_preserves_transactional_inbox() {
    let pool = PgPoolOptions::new()
        .max_connections(8)
        .connect(&std::env::var("MMF_POSTGRES_TEST_URL").unwrap())
        .await
        .unwrap();
    let source = format!("mmf-worker-{}", uuid::Uuid::new_v4());
    let id = format!("{source}-message");
    let store = Arc::new(PostgresOutboxStore::new(pool.clone(), &source, 8).unwrap());
    store.migrate().await.unwrap();
    store.health().await.unwrap();
    let now = 1_800_000_000_000_u64;
    let mut tx = pool.begin().await.unwrap();
    store
        .enqueue_in_transaction(&mut tx, message(&id, now))
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    assert!(
        queries::find_global(&pool, &store.queue(), &id)
            .await
            .unwrap()
            .is_none()
    );
    let partition = store.enqueue(message(&id, now)).await.unwrap();
    assert!(store.enqueue(message(&id, now)).await.is_err());
    store.begin_inbox(&id, now).await.unwrap();
    assert!(store.begin_inbox(&id, now).await.is_err());

    let transport = Arc::new(MemoryTransport::new(MessagingConfig::default()).unwrap());
    transport.connect().await.unwrap();
    let (stop, shutdown) = watch::channel(false);
    let config = OutboxDispatcherConfig {
        batch_size: 2,
        partition: Some(partition),
        retry_base_ms: 1000,
        retry_max_ms: 1000,
        poll_interval_ms: 25,
        ..Default::default()
    };
    let worker = tokio::spawn(run_outbox_dispatcher(
        store.clone(),
        transport.clone(),
        config,
        shutdown,
    ));
    let outcome = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let record = queries::find_global(&pool, &store.queue(), &id)
                .await
                .unwrap()
                .unwrap();
            if record.status == "Failed" {
                assert_eq!(record.attempts, 1);
                assert!(record.last_result.is_some());
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        transport
            .subscribe(Subscription {
                id: "receiver".into(),
                topic: "contract.events".into(),
                consumer_group: None,
                filter: EventFilter::default(),
            })
            .await
            .unwrap();
        loop {
            let record = queries::find_global(&pool, &store.queue(), &id)
                .await
                .unwrap()
                .unwrap();
            if record.status == "Done" {
                assert_eq!(record.attempts, 2);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let delivered = transport.poll("receiver", 10, u64::MAX).await.unwrap();
        assert_eq!(delivered.len(), 1);
        assert_eq!(delivered[0].metadata.message_id, id);
    })
    .await;
    stop.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(10), worker)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    outcome.unwrap();
    assert_eq!(store.cleanup(4_102_444_800_000).await.unwrap(), (1, 1));
}

#[tokio::test]
#[ignore = "requires an isolated disposable PostgreSQL database, creates and removes the legacy table"]
async fn explicit_legacy_move_preserves_state_and_is_atomic() {
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&std::env::var("MMF_POSTGRES_TEST_URL").unwrap())
        .await
        .unwrap();
    let source = format!("mmf-move-{}", uuid::Uuid::new_v4());
    let store = PostgresOutboxStore::new(pool.clone(), &source, 8).unwrap();
    store.migrate().await.unwrap();
    sqlx::raw_sql(include_str!("fixtures/legacy_outbox.sql"))
        .execute(&pool)
        .await
        .unwrap();
    let now = 1_800_000_000_000_u64;
    let states = [
        ("pending", "pending", 0),
        ("active", "processing", 1),
        ("dead", "dead_letter", 2),
        ("done", "processed", 1),
        ("expired", "pending", 0),
    ];
    for (key, status, attempt) in states {
        let id = format!("{source}-{key}");
        let mut msg = message(&id, now);
        msg.metadata.source_service = Some(source.clone());
        if key == "expired" {
            msg.metadata.expires_at_ms = Some(1);
        }
        let expires = msg
            .metadata
            .expires_at_ms
            .map(|ms| i64::try_from(ms).unwrap());
        sqlx::query("INSERT INTO mmf_messaging.outbox_messages(message_id,source_service,partition,priority,message,status,attempt_count,max_attempts,created_at_ms,expires_at_ms,processed_at_ms) VALUES($1,$2,3,5,$3,$4,$5,2,$6,$7,$8)")
            .bind(&id).bind(&source).bind(serde_json::to_value(msg).unwrap()).bind(status).bind(attempt).bind(i64::try_from(now).unwrap()).bind(expires)
            .bind(if status=="processed"||status=="dead_letter"{Some(i64::try_from(now).unwrap())}else{None})
            .execute(&pool).await.unwrap();
    }
    assert!(store.migrate().await.is_err());
    store.begin_inbox("already-consumed", now).await.unwrap();
    // A collision must abort the entire transfer, leaving the old table intact.
    let collision = format!("{source}-pending");
    store.enqueue(message(&collision, now)).await.unwrap();
    assert!(store.migrate_legacy_outbox().await.is_err());
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM mmf_messaging.outbox_messages")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 5);
    sqlx::query("DELETE FROM apalis.jobs WHERE global_idempotency_key=$1")
        .bind(collision)
        .execute(&pool)
        .await
        .unwrap();
    store.migrate_legacy_outbox().await.unwrap();
    store.migrate_legacy_outbox().await.unwrap();
    store.migrate().await.unwrap();
    assert!(store.begin_inbox("already-consumed", now).await.is_err());
    let exists: bool =
        sqlx::query_scalar("SELECT to_regclass('mmf_messaging.outbox_messages') IS NOT NULL")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!exists);
    let jobs = queries::list_history(
        &pool,
        &store.queue(),
        Some(("message_type", "contract.created")),
        10,
    )
    .await
    .unwrap();
    assert_eq!(jobs.len(), 5);
    let active = queries::find_global(&pool, &store.queue(), &format!("{source}-active"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!((active.status.as_str(), active.attempts), ("Pending", 0));
    let dead = queries::list_exhausted(&pool, &store.queue(), 10)
        .await
        .unwrap();
    assert_eq!(dead.len(), 1);
    let done = queries::find_global(&pool, &store.queue(), &format!("{source}-done"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(done.status, "Done");
    let expired = queries::find_global(&pool, &store.queue(), &format!("{source}-expired"))
        .await
        .unwrap()
        .unwrap();
    let expired: Message = serde_json::from_slice(&expired.job).unwrap();
    assert_eq!(expired.payload, serde_json::Value::Null);
    queries::scrub_expired(&mut *pool.acquire().await.unwrap(), &store.queue(), 10)
        .await
        .unwrap();
}
