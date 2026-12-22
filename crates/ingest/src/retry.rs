//! Waiting for something that is away.

use std::fmt::Display;
use std::time::Duration;

use crate::metrics::COUNTERS;

/// Doubles from one attempt to the next.
#[derive(Debug, Clone)]
pub struct Backoff {
    next: Duration,
    most: Duration,
}

impl Backoff {
    pub fn new(first: Duration, most: Duration) -> Self {
        Self { next: first, most }
    }

    /// Between half of the time and all of it, so that not all come back at once.
    pub fn delay(&mut self) -> Duration {
        let delay = self.next.mul_f64(rand::random_range(0.5..=1.0));
        self.next = (self.next * 2).min(self.most);
        delay
    }
}

/// Does it until it works. The attempt gets its number, from 0. Errors here are
/// temporary: giving up would lose data.
pub async fn until_done<T, E: Display>(
    step: &'static str,
    most: Duration,
    mut attempt: impl AsyncFnMut(u32) -> Result<T, E>,
) -> T {
    let mut backoff = Backoff::new((most / 100).min(Duration::from_millis(500)), most);
    let mut number = 0;
    loop {
        match attempt(number).await {
            Ok(value) => return value,
            Err(error) => {
                COUNTERS.error(step);
                let delay = backoff.delay();
                tracing::warn!(step, %error, attempt = number, ?delay, "trying again");
                tokio::time::sleep(delay).await;
                number = number.saturating_add(1);
            }
        }
    }
}
