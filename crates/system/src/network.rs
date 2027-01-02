//! Whether the network costs money at the moment, as far as the system knows it. Nothing if it does not say it.

use std::sync::LazyLock;

use tokio::sync::watch;

pub fn costly() -> Option<watch::Receiver<bool>> {
    static COSTLY: LazyLock<Option<watch::Receiver<bool>>> = LazyLock::new(ask);
    COSTLY.clone()
}

fn tell(costly: &watch::Sender<bool>, now: bool) {
    costly.send_if_modified(|costly| std::mem::replace(costly, now) != now);
}

/// A person decides it in the settings of Windows, as "Metered connection". For mobile data it is switched on already.
#[cfg(windows)]
fn ask() -> Option<watch::Receiver<bool>> {
    use windows::Networking::Connectivity::{
        NetworkCostType, NetworkInformation, NetworkStatusChangedEventHandler as Handler,
    };

    fn now() -> windows::core::Result<bool> {
        let cost = NetworkInformation::GetInternetConnectionProfile()?.GetConnectionCost()?.NetworkCostType()?;
        Ok(cost == NetworkCostType::Fixed || cost == NetworkCostType::Variable)
    }

    // Without a network this is an error, and then there is nothing to save either.
    let (sender, costly) = watch::channel(now().unwrap_or_default());
    let handler = Handler::new(move |_| {
        if let Ok(now) = now() {
            tell(&sender, now);
        }
        Ok(())
    });
    NetworkInformation::NetworkStatusChanged(&handler).ok()?;
    Some(costly)
}

/// NetworkManager knows it, which most desktops have.
#[cfg(target_os = "linux")]
fn ask() -> Option<watch::Receiver<bool>> {
    use std::{sync::mpsc, thread, time::Duration};

    use zbus::blocking::{Connection, Proxy};

    const MANAGER: &str = "org.freedesktop.NetworkManager";

    /// 1 is a yes, and 3 is what NetworkManager guesses, for example behind the hotspot of a phone.
    fn follow(first: &mpsc::Sender<watch::Receiver<bool>>) -> zbus::Result<()> {
        let costs = |metered: u32| matches!(metered, 1 | 3);
        let system = Connection::system()?;
        let manager = Proxy::new(&system, MANAGER, "/org/freedesktop/NetworkManager", MANAGER)?;
        let (sender, costly) = watch::channel(costs(manager.get_property("Metered")?));
        let _ = first.send(costly);
        for change in manager.receive_property_changed::<u32>("Metered") {
            tell(&sender, costs(change.get()?));
        }
        Ok(())
    }

    let (first, answer) = mpsc::channel();
    thread::spawn(move || {
        if let Err(error) = follow(&first) {
            tracing::info!("this system does not say whether the network costs money: {error}");
        }
    });
    answer.recv_timeout(Duration::from_secs(2)).ok()
}
