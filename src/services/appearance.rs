//! Session appearance consumer for `org.meniscus.Appearance1`.
//! Only the background task touches the bus.
use std::time::Duration;

use async_channel::{Receiver, Sender};
use async_io::Timer;
use futures_lite::StreamExt;
use log::{debug, warn};
use meniscus_core::appearance::{
    APPEARANCE_INTERFACE, APPEARANCE_PATH, AppearanceSnapshot, AppearanceState,
};
use zbus::{Connection, MatchRule, MessageStream};

/// Handle for the background `org.meniscus.Appearance1` subscriber.
pub struct Subscriber {
    rx: Receiver<AppearanceSnapshot>,
}

impl Subscriber {
    fn channel() -> (Sender<AppearanceSnapshot>, Self) {
        // A snapshot replaces the complete appearance state. Keep only the
        // latest pending snapshot while the shell is busy.
        let (tx, rx) = async_channel::bounded(1);
        (tx, Self { rx })
    }

    pub fn start(executor: &gpui::BackgroundExecutor) -> Self {
        let (tx, subscriber) = Self::channel();
        executor.spawn(run(tx)).detach();
        subscriber
    }

    pub fn next(&self) -> impl std::future::Future<Output = Option<AppearanceSnapshot>> + '_ {
        async move { self.rx.recv().await.ok() }
    }
}

async fn run(tx: Sender<AppearanceSnapshot>) {
    let initial = Duration::from_millis(250);
    let mut delay = initial;
    let mut state = AppearanceState::default();
    while !tx.is_closed() {
        if let Err(error) = listen(&tx, &mut state, &mut delay).await {
            state.mark_disconnected();
            debug!("Meniscus appearance bus unavailable: {error}");
        }
        Timer::after(delay).await;
        delay = (delay * 2).min(Duration::from_secs(30));
    }
}

async fn listen(
    tx: &Sender<AppearanceSnapshot>,
    state: &mut AppearanceState,
    delay: &mut Duration,
) -> zbus::Result<()> {
    let bus = Connection::session().await?;
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(APPEARANCE_INTERFACE)?
        .path(APPEARANCE_PATH)?
        .member("Changed")?
        .build();
    let mut stream = MessageStream::for_match_rule(rule, &bus, None).await?;

    // Fetch the current snapshot after subscribing so no update is missed.
    if let Ok(reply) = bus
        .call_method(
            Some(APPEARANCE_INTERFACE),
            APPEARANCE_PATH,
            Some(APPEARANCE_INTERFACE),
            "GetSnapshot",
            &(),
        )
        .await
        && let Ok(raw) = reply.body().deserialize::<String>()
    {
        apply_json(raw.as_str(), state, tx);
    }

    *delay = Duration::from_millis(250);
    while let Some(msg) = stream.next().await {
        let Ok(msg) = msg else {
            break;
        };
        if let Ok(raw) = msg.body().deserialize::<String>() {
            apply_json(raw.as_str(), state, tx);
        }
    }
    Ok(())
}

fn apply_json(raw: &str, state: &mut AppearanceState, tx: &Sender<AppearanceSnapshot>) {
    let snapshot = match serde_json::from_str::<AppearanceSnapshot>(raw) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            warn!("Ignored invalid {APPEARANCE_INTERFACE} snapshot: {error}");
            return;
        }
    };
    if state.apply(snapshot) && tx.force_send(snapshot).is_err() {
        debug!("Appearance subscriber dropped");
    }
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    use super::*;

    type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

    #[test]
    fn test_services_appearance_apply_json_tracks_generation() -> Result<()> {
        // -- Setup & Fixtures
        let (tx, subscriber) = Subscriber::channel();
        let mut state = AppearanceState::default();
        let first = r#"{"version":1,"generation":1,"reducedMotion":true,"highContrast":false,"reducedTransparency":false,"powerSaver":false}"#;
        let stale = r#"{"version":1,"generation":1,"reducedMotion":false,"highContrast":true,"reducedTransparency":false,"powerSaver":false}"#;
        let next = r#"{"version":1,"generation":2,"reducedMotion":false,"highContrast":true,"reducedTransparency":false,"powerSaver":true}"#;

        // -- Exec & Check
        apply_json(first, &mut state, &tx);
        let received = subscriber.rx.try_recv()?;
        assert_eq!(received.generation, 1);
        assert!(received.reduced_motion);

        apply_json(stale, &mut state, &tx);
        assert!(subscriber.rx.try_recv().is_err());

        apply_json(next, &mut state, &tx);
        let received = subscriber.rx.try_recv()?;
        assert_eq!(received.generation, 2);
        assert!(received.high_contrast);
        assert!(received.power_saver);
        Ok(())
    }

    #[test]
    fn test_services_appearance_apply_json_ignores_invalid_payload() -> Result<()> {
        // -- Setup & Fixtures
        let (tx, subscriber) = Subscriber::channel();
        let mut state = AppearanceState::default();

        // -- Exec & Check
        apply_json("not json", &mut state, &tx);
        assert!(!state.is_connected());
        assert!(subscriber.rx.try_recv().is_err());
        Ok(())
    }
}

// endregion: --- Tests
