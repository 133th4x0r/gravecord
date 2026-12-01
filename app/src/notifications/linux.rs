//! Desktop notifications over the XDG notifications D-Bus interface (`org.freedesktop.Notifications`) through
//! notify-rust, as gpui's own Linux notifications are sent. Activating one opens its channel, like a clicked toast,
//! and reading the channel closes its notifications, as Windows takes a channel's toasts out of the Action Center.
//! The taskbar badge and the window's flashing go out as the `com.canonical.Unity.LauncherEntry` signal, which KDE's
//! task manager and most docks (Dash to Dock, Plank, Latte) read for gravecord.desktop: the count, and urgency while a
//! mention waits. Capture runs never construct this worker.

use super::{Command, Notice};
use crate::net::Update;
use dc_state::Id;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::UnboundedSender;

/// The action key the server sends when the notification's body is activated.
const DEFAULT_ACTION: &str = "default";
/// Notifications whose answer is still awaited, each on a thread of its own; more are shown without one.
const MAX_WAITING: usize = 20;
/// The notifications kept per channel for closing; past it the oldest are forgotten (and stay until dismissed).
const MAX_SHOWN_PER_CHANNEL: usize = 32;

/// The server's ids of the notifications shown for each channel, until the channel is read.
#[derive(Default)]
struct Shown(Mutex<HashMap<Id, Vec<u32>>>);

impl Shown {
    fn add(&self, channel: Id, id: u32) {
        let mut shown = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let ids = shown.entry(channel).or_default();
        if ids.len() == MAX_SHOWN_PER_CHANNEL {
            ids.remove(0);
        }
        ids.push(id);
    }

    fn take(&self, channel: Id) -> Vec<u32> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&channel)
            .unwrap_or_default()
    }
}

/// Closes notifications by the server's ids; one already dismissed is no error worth telling.
fn close(ids: &[u32]) {
    use std::sync::OnceLock;
    static BUS: OnceLock<Option<zbus::blocking::Connection>> = OnceLock::new();
    let Some(bus) = BUS
        .get_or_init(|| zbus::blocking::Connection::session().ok())
        .as_ref()
    else {
        return;
    };
    for id in ids {
        let _ = bus.call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "CloseNotification",
            &(*id,),
        );
    }
}

fn build(notice: &Notice, icon: Option<&std::path::Path>) -> notify_rust::Notification {
    let mut builder = notify_rust::Notification::new();
    builder
        .appname("gravecord")
        .summary(&notice.title)
        .body(&notice.body)
        .hint(notify_rust::Hint::Category("im.received".to_owned()))
        .action(DEFAULT_ACTION, DEFAULT_ACTION);
    if let Some(icon) = icon {
        builder.icon(&icon.to_string_lossy());
    }
    builder.finalize()
}

fn show(
    notice: Notice,
    icon: Option<&std::path::Path>,
    updates: &UnboundedSender<Update>,
    waiting: &Arc<AtomicUsize>,
    shown: &Arc<Shown>,
) {
    let built = build(&notice, icon);
    let channel = notice.channel;
    if waiting.load(Ordering::Acquire) >= MAX_WAITING {
        match built.show() {
            Ok(handle) => shown.add(channel, handle.id()),
            Err(error) => tracing::warn!(%error, "desktop notification failed"),
        }
        return;
    }
    let shown = shown.clone();
    let updates = updates.clone();
    let count = waiting.clone();
    count.fetch_add(1, Ordering::AcqRel);
    // `show` talks to the session bus and `wait_for_action` blocks until the notification closes.
    let spawned = std::thread::Builder::new()
        .name("gravecord-notification".to_owned())
        .spawn(move || {
            match built.show() {
                Ok(handle) => {
                    shown.add(channel, handle.id());
                    handle.wait_for_action(|action| {
                        if action == DEFAULT_ACTION {
                            let _ = updates.send(Update::NotificationClicked(channel));
                        }
                    });
                }
                Err(error) => tracing::warn!(%error, "desktop notification failed"),
            }
            count.fetch_sub(1, Ordering::AcqRel);
        });
    if spawned.is_err() {
        waiting.fetch_sub(1, Ordering::AcqRel);
    }
}

/// What the launcher entry says: the count it shows, whether it shows one, and whether the entry asks for attention.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Launcher {
    count: i64,
    urgent: bool,
}

impl Launcher {
    /// The badge's count as the taskbar takes it: a count shows, an unread dot (-1) and none (0) show nothing, as no
    /// launcher draws a dot.
    fn shown(self) -> Option<i64> {
        (self.count > 0).then_some(self.count)
    }
}

/// Sends the launcher entry's state on the session bus, made once.
fn update_launcher(launcher: Launcher) {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    use zbus::zvariant::Value;
    static BUS: OnceLock<Option<zbus::blocking::Connection>> = OnceLock::new();
    let Some(bus) = BUS
        .get_or_init(|| zbus::blocking::Connection::session().ok())
        .as_ref()
    else {
        return;
    };
    let shown = launcher.shown();
    let properties: HashMap<&str, Value> = HashMap::from([
        ("count", Value::from(shown.unwrap_or(0))),
        ("count-visible", Value::from(shown.is_some())),
        ("urgent", Value::from(launcher.urgent)),
    ]);
    let sent = bus.emit_signal(
        None::<&str>,
        "/com/canonical/unity/launcherentry/gravecord",
        "com.canonical.Unity.LauncherEntry",
        "Update",
        &("application://gravecord.desktop", properties),
    );
    if let Err(error) = sent {
        tracing::debug!(%error, "launcher entry not updated");
    }
}

pub(super) fn run(commands: Receiver<Command>, updates: UnboundedSender<Update>) {
    let waiting = Arc::new(AtomicUsize::new(0));
    let shown = Arc::new(Shown::default());
    let mut launcher = Launcher::default();
    for command in commands {
        let before = launcher;
        match command {
            Command::Show(notice, icon) => {
                show(notice, icon.as_deref(), &updates, &waiting, &shown);
            }
            Command::Clear(channel) => close(&shown.take(channel)),
            Command::Badge(count, _) => launcher.count = count,
            Command::Flash(enabled) => launcher.urgent = enabled,
            Command::Window(_) | Command::TaskbarReady => {}
        }
        if launcher != before {
            update_launcher(launcher);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_channel_s_notifications_are_taken_once_and_bounded() {
        let shown = Shown::default();
        for id in 0..40 {
            shown.add(7, id);
        }
        shown.add(8, 100);
        let taken = shown.take(7);
        assert_eq!(taken.len(), MAX_SHOWN_PER_CHANNEL);
        assert_eq!(taken.first(), Some(&8), "the oldest are forgotten");
        assert!(shown.take(7).is_empty());
        assert_eq!(shown.take(8), [100]);
    }

    #[test]
    fn only_a_count_shows_on_the_launcher() {
        let shown = |count| {
            Launcher {
                count,
                urgent: false,
            }
            .shown()
        };
        assert_eq!(shown(3), Some(3));
        assert_eq!(shown(0), None);
        assert_eq!(shown(-1), None, "an unread dot has no launcher form");
    }
}
