use clap::Parser;
use lmdepot_lib::core::scanner::scan_and_persist;
use lmdepot_lib::db::Database;
use lmdepot_lib::{build_router, AppState};
use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(name = "lmdepot", about = "LMDepot — self-hosted AI model backup & discovery server")]
struct Cli {
    /// Interface to bind (use 0.0.0.0 for LAN / Docker access)
    #[arg(long, env = "LMDEPOT_HOST", default_value = "127.0.0.1")]
    host: String,

    /// Port to listen on
    #[arg(short, long, env = "LMDEPOT_PORT", default_value_t = 7842)]
    port: u16,

    /// Directory where lmdepot.db is stored
    #[arg(long, env = "LMDEPOT_DATA_DIR")]
    data_dir: Option<PathBuf>,

    /// Optional Bearer token required for /api/* requests (recommended when exposed on LAN)
    #[arg(long, env = "LMDEPOT_TOKEN")]
    token: Option<String>,
}

fn default_data_dir() -> PathBuf {
    if let Some(dir) = dirs::data_local_dir() {
        return dir.join("lmdepot");
    }
    if let Some(home) = dirs::home_dir() {
        return home.join(".lmdepot");
    }
    PathBuf::from("./data")
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();
    let data_dir = cli.data_dir.unwrap_or_else(default_data_dir);
    let db = Database::open(&data_dir)?;

    let stale = db.fail_stale_running_jobs(
        "Interrupted — server was stopped or the job was orphaned",
    )?;
    if stale > 0 {
        tracing::info!("Marked {stale} stale running job(s) as failed on startup");
    }

    let state = AppState::new(db, cli.token);

    // Kick off an initial background scan of local model directories.
    let scan_db = state.db.clone();
    std::thread::spawn(move || {
        if let Err(e) = scan_and_persist(&scan_db) {
            tracing::warn!("Initial model scan failed: {}", e);
        }
    });

    let app = build_router(state);
    let addr: SocketAddr = format!("{}:{}", cli.host, cli.port).parse()?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!("LMDepot listening on http://{}", addr);

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("Shutting down LMDepot...");
}
