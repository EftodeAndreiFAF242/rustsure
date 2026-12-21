use sqlx::SqlitePool;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let db = SqlitePool::connect("sqlite://booking.db?mode=rwc").await?;
    sqlx::migrate!().run(&db).await?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:3000").await?;
    axum::serve(listener, booking::app(db)).await?;
    Ok(())
}
