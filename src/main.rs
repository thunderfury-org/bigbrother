#[tokio::main]
async fn main() {
    if let Err(err) = bigbrother::run().await {
        eprintln!("{err}");
        std::process::exit(1);
    }
}
