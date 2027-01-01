use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::{EventFilter, Message, MessagingError};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Subscription {
    pub id: String,
    pub topic: String,
    pub consumer_group: Option<String>,
    pub filter: EventFilter,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct MessagingHealth {
    pub connected: bool,
    pub backend: String,
    pub subscriptions: usize,
    pub pending_messages: usize,
    pub pending_outbox: usize,
    pub dead_letters: usize,
    pub details: Vec<String>,
}

#[async_trait]
pub trait MessageTransport: Send + Sync {
    async fn connect(&self) -> Result<(), MessagingError>;
    async fn disconnect(&self) -> Result<(), MessagingError>;
    async fn publish(&self, message: Message) -> Result<(), MessagingError>;
    async fn publish_batch(&self, messages: Vec<Message>) -> Vec<Result<(), MessagingError>> {
        let mut results = Vec::with_capacity(messages.len());
        for message in messages {
            results.push(self.publish(message).await);
        }
        results
    }
    async fn health(&self) -> Result<MessagingHealth, MessagingError>;
}

#[async_trait]
pub trait MessageConsumer: Send + Sync {
    async fn subscribe(&self, subscription: Subscription) -> Result<(), MessagingError>;
    async fn unsubscribe(&self, subscription_id: &str) -> Result<bool, MessagingError>;
    async fn poll(
        &self,
        subscription_id: &str,
        limit: usize,
        now_ms: u64,
    ) -> Result<Vec<Message>, MessagingError>;
    async fn acknowledge(
        &self,
        subscription_id: &str,
        message_id: &str,
    ) -> Result<(), MessagingError>;
    async fn reject(
        &self,
        subscription_id: &str,
        message: Message,
        requeue: bool,
        reason: &str,
        now_ms: u64,
    ) -> Result<(), MessagingError>;
}
