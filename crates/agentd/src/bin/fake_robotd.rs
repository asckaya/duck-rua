use agentd_test_support::{FakeOptions, serve_unix};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path =
        std::env::args().skip(1).find(|arg| !arg.starts_with("--")).unwrap_or_else(|| "/tmp/robotd.sock".to_owned());

    let _control = serve_unix(&path, FakeOptions::default()).await?;
    eprintln!("fake robotd listening on {path}");

    tokio::signal::ctrl_c().await?;
    let _ = std::fs::remove_file(&path);
    Ok(())
}
