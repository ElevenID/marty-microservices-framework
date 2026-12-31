use crate::MessagingError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutboxDispatcherConfig {
    pub batch_size: usize,
    pub lease_duration_ms: u64,
    pub poll_interval_ms: u64,
    pub retry_base_ms: u64,
    pub retry_max_ms: u64,
    pub partition: Option<u32>,
}

impl Default for OutboxDispatcherConfig {
    fn default() -> Self {
        Self {
            batch_size: 100,
            lease_duration_ms: 30_000,
            poll_interval_ms: 250,
            retry_base_ms: 1_000,
            retry_max_ms: 60_000,
            partition: None,
        }
    }
}

impl OutboxDispatcherConfig {
    pub fn validate(&self) -> Result<(), MessagingError> {
        if self.batch_size == 0
            || i32::try_from(self.batch_size).is_err()
            || self.lease_duration_ms == 0
            || self.lease_duration_ms > i32::MAX as u64 * 1000
            || self.poll_interval_ms == 0
            || self.retry_base_ms == 0
            || self.retry_max_ms < self.retry_base_ms
            || self.retry_max_ms > i32::MAX as u64 * 1000
        {
            return Err(MessagingError::InvalidConfiguration(
                "outbox dispatcher requires a positive batch, lease, poll interval, and valid retry range"
                    .into(),
            ));
        }
        Ok(())
    }

    #[must_use]
    pub fn retry_delay_ms(&self, attempt_count: u32) -> u64 {
        let exponent = attempt_count.saturating_sub(1).min(63);
        self.retry_base_ms
            .saturating_mul(1_u64 << exponent)
            .min(self.retry_max_ms)
    }
}

/// Native Apalis worker. No MMF polling, claim, acknowledgement or recovery loop.
#[cfg(feature = "postgres")]
pub async fn run_outbox_dispatcher(
    store: std::sync::Arc<crate::PostgresOutboxStore>,
    transport: std::sync::Arc<dyn crate::MessageTransport>,
    config: OutboxDispatcherConfig,
    shutdown: tokio::sync::watch::Receiver<bool>,
) -> Result<(), MessagingError> {
    use apalis_core::{
        backend::{ext::BackendExt, persistence::ClaimToken},
        error::{BoxDynError, RetryAfterError},
        task::{attempt::Attempt, data::Data, task_id::TaskId},
        worker::{builder::WorkerBuilder, context::WorkerContext},
    };
    use apalis_postgres::{Config, PostgresStorage};
    use std::time::Duration;

    #[derive(Clone)]
    struct WorkerState {
        transport: std::sync::Arc<dyn crate::MessageTransport>,
        config: OutboxDispatcherConfig,
        store: std::sync::Arc<crate::PostgresOutboxStore>,
    }

    async fn deliver(
        mut message: crate::Message,
        attempt: Attempt,
        state: Data<WorkerState>,
        task_id: TaskId,
        token: Data<ClaimToken>,
        worker: WorkerContext,
    ) -> Result<(), BoxDynError> {
        let result = async {
            state.transport.connect().await?;
            let claim = apalis_postgres::queries::ClaimedTask {
                task_id,
                claim_token: token.0,
            };
            if !apalis_postgres::queries::claim_is_current(
                state.store.pool(),
                &state.store.queue(),
                worker.name(),
                &claim,
            )
            .await
            .map_err(|e| MessagingError::Storage(e.to_string()))?
            {
                return Err(MessagingError::LeaseConflict(
                    message.metadata.message_id.clone(),
                ));
            }
            message.status = crate::MessageStatus::Processing;
            state.transport.publish(message).await
        }
        .await;
        result.map_err(|error| {
            RetryAfterError::new(
                error,
                Duration::from_millis(
                    state
                        .config
                        .retry_delay_ms(u32::try_from(attempt.current()).unwrap_or(u32::MAX)),
                ),
            )
            .into()
        })
    }

    config.validate()?;
    store.migrate().await?;
    if *shutdown.borrow() {
        return Ok(());
    }
    let native = Config::default()
        .queue(store.queue())
        .batch_size(config.batch_size)
        .claim_timeout(Duration::from_millis(config.lease_duration_ms));
    let native = if let Some(partition) = config.partition {
        native.partition(partition.to_string())
    } else {
        native
    };
    let backend = PostgresStorage::<crate::Message>::new(store.pool())
        .with_config(native)
        .poll_with_interval(Duration::from_millis(config.poll_interval_ms));
    let worker = WorkerBuilder::new(format!("mmf-outbox-{}", uuid::Uuid::new_v4()))
        .backend(backend)
        .layer(tower::limit::ConcurrencyLimitLayer::new(1))
        .data(WorkerState {
            transport: transport.clone(),
            store,
            config,
        })
        .build(deliver);
    let result = worker
        .run_with_ctx(move |ctx| {
            let mut shutdown = shutdown.clone();
            async move {
                let _ = shutdown.wait_for(|stop| *stop).await;
                ctx.stop()
            }
        })
        .await
        .map_err(|e| MessagingError::Storage(e.to_string()));
    let disconnect = transport.disconnect().await;
    result.and(disconnect)
}
