use agentd_test_support::{FakeOptions, serve_unix};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).unwrap_or_else(|| "/tmp/duck.sock".to_owned());

    let _control = serve_unix(&path, FakeOptions::default()).await?;
    println!("fake duck listening on {path}  (ctrl-c to stop)");

    tokio::signal::ctrl_c().await?;
    let _ = std::fs::remove_file(&path);
    Ok(())
}
