//! Places where the crash tests stop the process. Does nothing in the product.

#[cfg(not(test))]
pub async fn reached(_step: &'static str) {}

/// If `REPLAY_STOP_AT` names this step, says so and waits to be killed.
#[cfg(test)]
pub async fn reached(step: &'static str) {
    let wanted = std::env::var("REPLAY_STOP_AT");
    if wanted.is_ok_and(|wanted| wanted == step) {
        println!("\nstopped at {step}");
        std::future::pending::<()>().await;
    }
    // Lets the test that drops the work stop here too.
    tokio::task::yield_now().await;
}
