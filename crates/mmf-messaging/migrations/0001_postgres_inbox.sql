CREATE SCHEMA IF NOT EXISTS mmf_messaging;
CREATE TABLE IF NOT EXISTS mmf_messaging.inbox_messages (
    source_service TEXT NOT NULL,
    message_id TEXT NOT NULL,
    processed_at_ms BIGINT NOT NULL,
    PRIMARY KEY (source_service, message_id)
);
CREATE INDEX IF NOT EXISTS ix_mmf_inbox_retention
    ON mmf_messaging.inbox_messages (source_service, processed_at_ms);
