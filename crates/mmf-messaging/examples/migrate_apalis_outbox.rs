//! One-time operator command. Do not run while any legacy service is alive.
use mmf_messaging::PostgresOutboxStore;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().nth(1).as_deref() != Some("--confirm-all-legacy-workers-stopped") {
        return Err("stop every old producer/worker and take a database backup; explicit confirmation required".into());
    }
    let url = std::env::var("MMF_MIGRATION_DATABASE_URL")?;
    let pool = sqlx::PgPool::connect(&url).await?;
    // The migration is database-wide; source and partition count are only used by producers.
    PostgresOutboxStore::new(pool, "migration", 1)?
        .migrate_legacy_outbox()
        .await?;
    println!("Native Apalis outbox migration committed");
    Ok(())
}
