-- Execute ONLY while every old producer/worker is stopped, inside the
-- caller's transaction. A duplicate or invalid row aborts the whole move.
LOCK TABLE mmf_messaging.outbox_messages IN ACCESS EXCLUSIVE MODE;
INSERT INTO apalis.jobs (
    id, job_type, job, status, attempts, max_attempts, run_at, priority,
    metadata, global_idempotency_key, partition_key, order_key, expires_at,
    expired_payload, done_at, last_result
)
SELECT apalis.generate_ulid(), 'mmf.outbox/' || source_service,
    convert_to(message::text, 'UTF8'),
    CASE status WHEN 'processed' THEN 'Done' WHEN 'skipped' THEN 'Killed'
        WHEN 'dead_letter' THEN 'Failed'
        WHEN 'failed' THEN 'Failed'
        WHEN 'processing' THEN 'Pending'
        ELSE CASE WHEN attempt_count >= max_attempts THEN 'Failed' ELSE 'Pending' END END,
    CASE WHEN status='dead_letter' THEN GREATEST(attempt_count,max_attempts)
        WHEN status='processing' THEN LEAST(GREATEST(attempt_count-1,0),max_attempts-1)
        ELSE attempt_count END,
    max_attempts,
    to_timestamp(GREATEST(COALESCE(scheduled_at_ms,0),COALESCE(next_attempt_at_ms,0))::double precision/1000),
    priority, jsonb_strip_nulls(jsonb_build_object('message_type',message->>'message_type','tenant_id',tenant_id)), message_id,
    partition::text, lpad(created_at_ms::text,20,'0') || ':' || message_id,
    to_timestamp(expires_at_ms::double precision/1000),
    CASE WHEN expires_at_ms IS NOT NULL THEN convert_to(
      (message || '{"payload":null,"routing_key":"","reply_to":null,"status":"skipped"}'::jsonb)::text,'UTF8') END,
    to_timestamp(processed_at_ms::double precision/1000),
    CASE WHEN last_error IS NOT NULL THEN jsonb_build_object('Err',last_error) END
FROM mmf_messaging.outbox_messages;
-- In-flight old binaries cannot access this table again. Do not restart an
-- old binary: its legacy startup migration could recreate an empty table.
DROP TABLE mmf_messaging.outbox_messages;
