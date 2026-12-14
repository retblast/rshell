//! Session accent publication. Only the background task touches the bus.
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use async_channel::{Receiver, Sender};
use async_io::Timer;
use futures_lite::future;
use log::{debug, error};
use zbus::{connection::Builder, fdo::RequestNameFlags, interface, object_server::SignalEmitter};

use super::appearance_portal;
use crate::theme::Tokens;

const NAME: &str = "org.rshell.Appearance1";
const PATH: &str = "/org/rshell/Appearance1";
type Accent = (u32, &'static str);

struct Snapshot {
    generation: u64,
    accent: Accent,
}

impl Snapshot {
    fn update(&mut self, accent: Accent) -> bool {
        if self.accent == accent {
            return false;
        }
        self.accent = accent;
        self.generation += 1;
        true
    }
}

#[interface(name = "org.rshell.Appearance1")]
impl Snapshot {
    #[zbus(out_args("generation", "accent_rgb", "source"))]
    fn get_snapshot(&self) -> (u64, u32, &str) {
        (self.generation, self.accent.0, self.accent.1)
    }

    #[zbus(signal)]
    async fn changed(
        emitter: &SignalEmitter<'_>,
        generation: u64,
        accent_rgb: u32,
        source: &str,
    ) -> zbus::Result<()>;
}

pub struct Publisher(Sender<Accent>);

impl Publisher {
    fn channel() -> (Self, Receiver<Accent>) {
        // A snapshot replaces the complete accent. Keep only the latest
        // pending value while a bus operation or reconnect is in progress.
        let (tx, rx) = async_channel::bounded(1);
        (Self(tx), rx)
    }

    pub fn start(tokens: &Tokens, executor: &gpui_kit::BackgroundExecutor) -> Self {
        let (publisher, rx) = Self::channel();
        executor.spawn(run(tokens.session_accent(), rx)).detach();
        publisher
    }

    pub fn publish(&self, tokens: &Tokens) {
        if self.0.force_send(tokens.session_accent()).is_err() {
            error!("Appearance publisher stopped");
        }
    }
}

async fn run(mut current: Accent, rx: Receiver<Accent>) {
    let initial = Duration::from_millis(250);
    let mut delay = initial;
    while !rx.is_closed() {
        while let Ok(next) = rx.try_recv() {
            current = next;
        }
        if let Err(error) = serve(&mut current, &rx, &mut delay).await {
            debug!("Appearance bus unavailable: {error}");
        }
        Timer::after(delay).await;
        delay = (delay * 2).min(Duration::from_secs(30));
    }
}

async fn serve(
    current: &mut Accent,
    rx: &Receiver<Accent>,
    delay: &mut Duration,
) -> zbus::Result<()> {
    let rgb = Arc::new(AtomicU32::new(current.0));
    let read = rgb.clone();
    let settings = appearance_portal::Settings(Box::new(move || read.load(Ordering::Relaxed)));
    let bus = Builder::session()?
        .serve_at(
            PATH,
            Snapshot {
                generation: 1,
                accent: *current,
            },
        )?
        .serve_at(appearance_portal::PATH, settings)?
        .build()
        .await?;
    let object = bus.object_server().interface::<_, Snapshot>(PATH).await?;
    // zbus converts an occupied name to Error::NameTaken with DoNotQueue.
    bus.request_name_with_flags(NAME, RequestNameFlags::DoNotQueue.into())
        .await?;
    *delay = Duration::from_millis(250);
    appearance_portal::changed(&bus, current.0).await?;
    while let Some(next) = future::race(async { rx.recv().await.ok() }, async {
        bus.closed().await;
        None
    })
    .await
    {
        let old = *current;
        *current = next;
        let generation = {
            let mut snapshot = object.get_mut().await;
            // Reacquire the name before the counter can wrap to zero.
            if snapshot.generation == u64::MAX && next != old {
                return Ok(());
            }
            if !snapshot.update(next) {
                continue;
            }
            rgb.store(next.0, Ordering::Relaxed);
            snapshot.generation
        };
        Snapshot::changed(object.signal_emitter(), generation, next.0, next.1).await?;
        if next.0 != old.0 {
            appearance_portal::changed(&bus, next.0).await?;
        }
    }
    Ok(())
}

// region:    --- Tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{Color, Preferences};

    type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

    #[test]
    fn test_services_appearance_publish_keeps_latest_while_stalled() -> Result<()> {
        // -- Setup & Fixtures
        let (publisher, rx) = Publisher::channel();
        let mut tokens = Tokens::new(
            Default::default(),
            Preferences {
                accent: Some(Color::black()),
                ..Preferences::default()
            },
        );

        // -- Exec
        publisher.publish(&tokens);
        for red in 0..=255 {
            tokens.set_wallpaper_accent(Some(Color::from_rgb(red, 0, 0)));
            publisher.publish(&tokens);
        }

        // -- Check
        assert_eq!(rx.try_recv()?, (0xff0000, "wallpaper"));
        assert!(rx.is_empty());
        tokens.set_wallpaper_accent(None);
        publisher.publish(&tokens);
        assert_eq!(rx.try_recv()?, (0, "manual"));
        Ok(())
    }

    #[test]
    fn test_services_appearance_update_tracks_committed_source_and_rgb() -> Result<()> {
        // -- Setup & Fixtures
        let mut tokens = Tokens::new(Default::default(), Preferences::default());
        let mut state = Snapshot {
            generation: 1,
            accent: tokens.session_accent(),
        };
        assert_eq!(state.get_snapshot().2, "theme");

        // -- Exec & Check
        tokens.set_preferences(Preferences {
            accent: Some(Color::black()),
            ..Preferences::default()
        });
        assert!(state.update(tokens.session_accent()));
        assert_eq!(state.get_snapshot(), (2, 0, "manual"));
        tokens.set_wallpaper_accent(Some(Color::black()));
        assert!(state.update(tokens.session_accent()));
        assert!(!state.update(tokens.session_accent()));
        assert_eq!(state.get_snapshot(), (3, 0, "wallpaper"));
        tokens.set_wallpaper_accent(Some(Color::from_rgb(1, 2, 3)));
        assert!(state.update(tokens.session_accent()));
        assert_eq!(state.get_snapshot(), (4, 0x010203, "wallpaper"));
        tokens.set_wallpaper_accent(None);
        assert!(state.update(tokens.session_accent()));
        assert_eq!(state.get_snapshot(), (5, 0, "manual"));
        Ok(())
    }
}

// endregion: --- Tests
