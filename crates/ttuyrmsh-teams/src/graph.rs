//! What goes to the user's mailbox through Graph (mail, calendar) goes
//! through here: Graph lets an app have only a few requests at once on one
//! mailbox (MailboxConcurrency, 4), and answers the rest 429. So at most
//! three at once, and one turned away waits as Graph asks (Retry-After)
//! and goes again.

use std::time::Duration;

use reqwest::{RequestBuilder, Response, StatusCode};
use tokio::sync::Semaphore;

static GATE: Semaphore = Semaphore::const_new(3);

/// `req`, sent when the gate lets it; again (up to four times) while Graph
/// says too many.
pub async fn send(req: RequestBuilder) -> reqwest::Result<Response> {
    let mut req = req;
    let mut attempt = 0u32;
    loop {
        let again = req.try_clone();
        let resp = {
            let _turn = GATE.acquire().await.expect("the gate is never closed");
            req.send().await?
        };
        let (Some(next), true) = (again, resp.status() == StatusCode::TOO_MANY_REQUESTS && attempt < 4) else {
            return Ok(resp);
        };
        let wait = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok()).unwrap_or(1 + attempt as u64).min(10);
        tokio::time::sleep(Duration::from_secs(wait)).await;
        attempt += 1;
        req = next;
    }
}
