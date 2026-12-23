use std::time::{Duration, Instant};

use async_trait::async_trait;

/// Time for limits and for answers that are held back. With their own, tests do not
/// depend on how fast the machine is.
#[async_trait]
pub trait Clock: Send + Sync {
    /// Since any fixed point.
    fn now(&self) -> Duration;
    async fn sleep(&self, time: Duration);
}

pub struct RealClock(pub Instant);

#[async_trait]
impl Clock for RealClock {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }

    async fn sleep(&self, time: Duration) {
        tokio::time::sleep(time).await;
    }
}
