use apalis_core::task::{builder::TaskBuilder, metadata::MetadataStore};
use apalis_postgres::{
    DeliveryOptions, GlobalIdempotencyKey, PostgresStorage, RunAtMillis, queries,
};
use sqlx::{PgPool, Postgres, Transaction};

use crate::{Message, MessageStatus, MessagingError, stable_partition};

const MIGRATION_LOCK_ID: i64 = 7_141_925_003_001;

/// Transactional Marty-message adapter to the native Apalis `PostgreSQL` queue.
/// The inbox is independent of queue execution and remains MMF-owned.
#[derive(Clone, Debug)]
pub struct PostgresOutboxStore {
    pool: PgPool,
    source_service: String,
    partition_count: u32,
}

impl PostgresOutboxStore {
    pub fn new(
        pool: PgPool,
        source_service: impl Into<String>,
        partition_count: u32,
    ) -> Result<Self, MessagingError> {
        let source_service = source_service.into();
        if source_service.trim().is_empty() || partition_count == 0 {
            return Err(MessagingError::InvalidConfiguration(
                "outbox source and positive partition count required".into(),
            ));
        }
        Ok(Self {
            pool,
            source_service,
            partition_count,
        })
    }

    #[must_use]
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    #[must_use]
    pub fn queue(&self) -> String {
        format!("mmf.outbox/{}", self.source_service)
    }

    async fn schema_transaction(&self) -> Result<Transaction<'_, Postgres>, MessagingError> {
        PostgresStorage::<()>::setup(&self.pool)
            .await
            .map_err(storage)?;
        let mut tx = self.pool.begin().await.map_err(storage)?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(MIGRATION_LOCK_ID)
            .execute(&mut *tx)
            .await
            .map_err(storage)?;
        sqlx::raw_sql(include_str!("../migrations/0001_postgres_inbox.sql"))
            .execute(&mut *tx)
            .await
            .map_err(storage)?;
        Ok(tx)
    }

    async fn legacy_exists(tx: &mut Transaction<'_, Postgres>) -> Result<bool, MessagingError> {
        sqlx::query_scalar("SELECT to_regclass('mmf_messaging.outbox_messages') IS NOT NULL")
            .fetch_one(&mut **tx)
            .await
            .map_err(storage)
    }

    /// Fresh native schema. Refuses to start against an unmigrated legacy queue.
    pub async fn migrate(&self) -> Result<(), MessagingError> {
        let mut tx = self.schema_transaction().await?;
        if Self::legacy_exists(&mut tx).await? {
            return Err(MessagingError::InvalidConfiguration("legacy outbox exists: stop all old producers/workers and invoke migrate_legacy_outbox before starting the native worker".into()));
        }
        tx.commit().await.map_err(storage)
    }

    /// Explicit, database-wide cutover. Operator must stop ALL legacy writers
    /// and workers first and take a backup. The old table is removed atomically
    /// after moving every row; inbox records are untouched. Repeat is a no-op.
    pub async fn migrate_legacy_outbox(&self) -> Result<(), MessagingError> {
        let mut tx = self.schema_transaction().await?;
        if Self::legacy_exists(&mut tx).await? {
            sqlx::raw_sql(include_str!("../migrations/0002_move_legacy_outbox.sql"))
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
        }
        tx.commit().await.map_err(storage)
    }

    pub async fn enqueue(&self, message: Message) -> Result<u32, MessagingError> {
        let mut tx = self.pool.begin().await.map_err(storage)?;
        let partition = self.enqueue_in_transaction(&mut tx, message).await?;
        tx.commit().await.map_err(storage)?;
        Ok(partition)
    }

    pub async fn enqueue_in_transaction(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        mut message: Message,
    ) -> Result<u32, MessagingError> {
        match message.metadata.source_service.as_deref() {
            Some(source) if source != self.source_service => {
                return Err(MessagingError::InvalidConfiguration(
                    "message source does not match outbox".into(),
                ));
            }
            None => message.metadata.source_service = Some(self.source_service.clone()),
            _ => {}
        }
        message.validate(message.metadata.created_at_ms)?;
        let id = message.metadata.message_id.clone();
        let partition = stable_partition(
            message
                .metadata
                .partition_key
                .as_deref()
                .or(message.metadata.ordering_key.as_deref())
                .unwrap_or(&id),
            self.partition_count,
        );
        let attempts = message
            .max_retries
            .checked_add(1)
            .filter(|&v| i32::try_from(v).is_ok())
            .ok_or_else(|| {
                MessagingError::InvalidConfiguration("retry count exceeds PostgreSQL range".into())
            })?;
        let mut labels = MetadataStore::new();
        labels
            .insert("message_type", &message.message_type)
            .map_err(storage)?;
        if let Some(tenant_id) = &message.metadata.tenant_id {
            labels.insert("tenant_id", tenant_id).map_err(storage)?;
        }
        let payload = serde_json::to_vec(&message)
            .map_err(|e| MessagingError::Serialization(e.to_string()))?;
        let expiry = message.metadata.expires_at_ms;
        let expired_payload = if expiry.is_some() {
            message.payload = serde_json::Value::Null;
            message.routing_key.clear();
            message.reply_to = None;
            message.status = MessageStatus::Skipped;
            Some(
                serde_json::to_vec(&message)
                    .map_err(|e| MessagingError::Serialization(e.to_string()))?,
            )
        } else {
            None
        };
        let task = TaskBuilder::new(payload)
            .data(GlobalIdempotencyKey(id.clone()))
            .data(RunAtMillis(message.metadata.scheduled_at_ms.unwrap_or(0)))
            .data(DeliveryOptions {
                partition: Some(partition.to_string()),
                order_key: Some(format!("{:020}:{id}", message.metadata.created_at_ms)),
                expires_at_ms: expiry,
                expired_payload,
            })
            .with_metadata(labels)
            .priority(usize::from(message.priority.value()))
            .max_attempts(attempts as usize)
            .build();
        match queries::push_tasks(&mut **tx, &self.queue(), vec![task]).await {
            Ok(()) => Ok(partition),
            Err(apalis_postgres::Error::Database(err)) if duplicate(&err) => {
                Err(MessagingError::Duplicate(id))
            }
            Err(err) => Err(storage(err)),
        }
    }

    pub async fn begin_inbox(&self, message_id: &str, now_ms: u64) -> Result<(), MessagingError> {
        let mut tx = self.pool.begin().await.map_err(storage)?;
        self.begin_inbox_in_transaction(&mut tx, message_id, now_ms)
            .await?;
        tx.commit().await.map_err(storage)
    }

    pub async fn begin_inbox_in_transaction(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        message_id: &str,
        now_ms: u64,
    ) -> Result<(), MessagingError> {
        if message_id.trim().is_empty() {
            return Err(MessagingError::InvalidConfiguration(
                "inbox message ID is required".into(),
            ));
        }
        let result = sqlx::query("INSERT INTO mmf_messaging.inbox_messages(source_service,message_id,processed_at_ms) VALUES ($1,$2,$3)")
            .bind(&self.source_service).bind(message_id).bind(timestamp(now_ms)?)
            .execute(&mut **tx).await;
        match result {
            Ok(_) => Ok(()),
            Err(err) if duplicate(&err) => Err(MessagingError::Duplicate(message_id.into())),
            Err(err) => Err(storage(err)),
        }
    }

    /// Retention for native terminal jobs and the independent durable inbox.
    pub async fn cleanup(&self, before_ms: u64) -> Result<(u64, u64), MessagingError> {
        let mut tx = self.pool.begin().await.map_err(storage)?;
        let before = timestamp(before_ms)?;
        let outbox = queries::cleanup_terminal(&mut *tx, &self.queue(), before)
            .await
            .map_err(storage)?;
        let inbox = sqlx::query("DELETE FROM mmf_messaging.inbox_messages WHERE source_service=$1 AND processed_at_ms<$2")
            .bind(&self.source_service).bind(before).execute(&mut *tx).await.map_err(storage)?.rows_affected();
        tx.commit().await.map_err(storage)?;
        Ok((outbox, inbox))
    }

    pub async fn health(&self) -> Result<(), MessagingError> {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM apalis.jobs WHERE false")
            .fetch_one(&self.pool)
            .await
            .map_err(|e| MessagingError::BackendUnavailable(e.to_string()))?;
        Ok(())
    }
}

fn timestamp(ms: u64) -> Result<i64, MessagingError> {
    i64::try_from(ms).map_err(|_| {
        MessagingError::InvalidConfiguration("timestamp exceeds PostgreSQL range".into())
    })
}
fn duplicate(error: &sqlx::Error) -> bool {
    error
        .as_database_error()
        .and_then(sqlx::error::DatabaseError::code)
        .as_deref()
        == Some("23505")
}
fn storage(error: impl std::fmt::Display) -> MessagingError {
    MessagingError::Storage(error.to_string())
}
