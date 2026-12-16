//! The network phase: the networks found, the passphrase of one and the
//! connection to it.

use services::network::{Security, WirelessNetwork};

use super::{Screen, ScreenContent};
use crate::{BusyKind, NetworkItem, SecurityKind, ViewKind};

/// The networks found, or a new search when none was.
pub fn networks_screen(networks: &[WirelessNetwork]) -> Screen {
    Screen {
        kind: ViewKind::Networks,
        choice_count: networks.len(),
        content: ScreenContent::Networks(
            networks.iter().map(network_item).collect(),
        ),
    }
}

pub fn passphrase_screen(network_name: &str) -> Screen {
    Screen {
        kind: ViewKind::Passphrase,
        choice_count: 0,
        content: ScreenContent::Passphrase {
            network_name: network_name.into(),
        },
    }
}

pub fn connecting_screen(network_name: &str) -> Screen {
    Screen {
        kind: ViewKind::Busy,
        choice_count: 0,
        content: ScreenContent::Busy {
            busy: BusyKind::Connecting,
            network_name: network_name.into(),
        },
    }
}

fn network_item(network: &WirelessNetwork) -> NetworkItem {
    let security = match network.security {
        Security::Open => SecurityKind::Open,
        Security::Personal => SecurityKind::Personal,
        Security::Enterprise => SecurityKind::Enterprise,
    };
    NetworkItem {
        name: network.name.as_str().into(),
        signal: network.signal.into(),
        security,
    }
}

#[cfg(test)]
mod tests {
    use flow::View;

    use super::super::{Choice, choice_at, screen_of_view};
    use super::*;

    fn wireless_network(name: &str, security: Security) -> WirelessNetwork {
        WirelessNetwork {
            name: name.into(),
            access_point_address: "AA:BB:CC:DD:EE:FF".into(),
            signal: 70,
            security,
        }
    }

    #[test]
    fn a_scan_in_progress_shows_as_busy_and_takes_no_choice() {
        let view = View::Networks { networks: Vec::new(), scanning: true };
        let shown_screen = screen_of_view(&view, None);
        assert_eq!(shown_screen.kind, ViewKind::Busy);
        let content = ScreenContent::Busy {
            busy: BusyKind::Scanning,
            network_name: String::new(),
        };
        assert_eq!(shown_screen.content, content);
        assert_eq!(choice_at(&view, 0), None);
    }

    #[test]
    fn listed_networks_show_their_security_and_are_chosen_by_place() {
        let view = View::Networks {
            networks: vec![
                wireless_network("School", Security::Personal),
                wireless_network("Guests", Security::Open),
            ],
            scanning: false,
        };
        let shown_screen = screen_of_view(&view, None);
        assert_eq!(shown_screen.choice_count, 2);
        let ScreenContent::Networks(items) = shown_screen.content else {
            panic!("no networks");
        };
        assert_eq!(items[0].security, SecurityKind::Personal);
        assert_eq!(items[1].security, SecurityKind::Open);
        assert_eq!(choice_at(&view, 1), Some(Choice::Network(1)));
    }

    #[test]
    fn the_passphrase_view_shows_the_network() {
        let network = wireless_network("School", Security::Personal);
        let view = View::Passphrase { network };
        let shown_screen = screen_of_view(&view, None);
        assert_eq!(shown_screen.kind, ViewKind::Passphrase);
        let content =
            ScreenContent::Passphrase { network_name: "School".into() };
        assert_eq!(shown_screen.content, content);
        assert_eq!(choice_at(&view, 0), None);
    }

    #[test]
    fn connecting_shows_the_network() {
        let view = View::Connecting { network_name: "School".into() };
        let shown_screen = screen_of_view(&view, None);
        assert_eq!(shown_screen.kind, ViewKind::Busy);
        let content = ScreenContent::Busy {
            busy: BusyKind::Connecting,
            network_name: "School".into(),
        };
        assert_eq!(shown_screen.content, content);
    }
}
