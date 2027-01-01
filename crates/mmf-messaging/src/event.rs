use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{EventKind, Message, MessagePriority};

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct EventFilter {
    #[serde(default)]
    pub message_types: BTreeSet<String>,
    #[serde(default)]
    pub kinds: BTreeSet<EventKind>,
    pub source_service: Option<String>,
    pub tenant_id: Option<String>,
    pub minimum_priority: Option<MessagePriority>,
    #[serde(default)]
    pub required_headers: BTreeMap<String, String>,
}

impl EventFilter {
    #[must_use]
    pub fn matches(&self, message: &Message) -> bool {
        (self.message_types.is_empty() || self.message_types.contains(&message.message_type))
            && (self.kinds.is_empty() || self.kinds.contains(&message.kind))
            && self
                .source_service
                .as_ref()
                .is_none_or(|source| message.metadata.source_service.as_ref() == Some(source))
            && self
                .tenant_id
                .as_ref()
                .is_none_or(|tenant| message.metadata.tenant_id.as_ref() == Some(tenant))
            && self
                .minimum_priority
                .is_none_or(|priority| message.priority >= priority)
            && self
                .required_headers
                .iter()
                .all(|(key, value)| message.metadata.headers.get(key) == Some(value))
    }
}
