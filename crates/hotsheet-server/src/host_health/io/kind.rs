//! Best-guess network interface types for the sidebar's Network I/O rows (HS2-R5W6CP).
//!
//! The guess prefers the system's own hardware-port type. A physical controller is otherwise
//! wired Ethernet (Wi-Fi by its link type). Other interfaces follow well-known BSD name
//! prefixes, then the link-layer type; anything else stays `other` rather than a guess.
#![cfg_attr(not(any(target_os = "macos", target_os = "linux")), allow(dead_code))] // HS2-R5W6CP, HS2-257Y7D: only the macOS and Linux samplers classify; the pure classifier is tested on every host.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum InterfaceKind {
    Ethernet,
    Wifi,
    Cellular,
    Vpn,
    Virtual,
    Other,
}

// Link-layer types from <net/if_types.h>.
const IFT_PPP: u8 = 0x17;
const IFT_GIF: u8 = 0x37;
const IFT_STF: u8 = 0x39;
const IFT_IEEE80211: u8 = 0x47;
const IFT_L2VLAN: u8 = 0x87;
const IFT_BRIDGE: u8 = 0xd1;
const IFT_CELLULAR: u8 = 0xff;

const VPN_PREFIXES: &[&str] = &["utun", "ipsec", "ppp", "tun", "tap", "wg", "zt"];
const VIRTUAL_PREFIXES: &[&str] = &[
    "bridge", "vmenet", "vnic", "awdl", "llw", "nan", "anpi", "ap", "gif", "stf", "vlan", "bond",
    "feth", "docker", "veth", "virbr", "br-", "lo",
];
const CELLULAR_PREFIXES: &[&str] = &["pdp_ip", "wwan", "rmnet"];

/// One interface's evidence: its BSD name, its link-layer type, the system's hardware-port
/// type when it lists the interface (macOS `SCNetworkInterfaceGetInterfaceType`), and
/// whether a physical network controller backs it.
pub(crate) fn classify(
    name: &str,
    link_type: Option<u8>,
    port_type: Option<&str>,
    physical: bool,
) -> InterfaceKind {
    match port_type {
        Some("IEEE80211") => return InterfaceKind::Wifi,
        Some("WWAN") => return InterfaceKind::Cellular,
        Some("PPP" | "IPSec" | "L2TP" | "PPTP") => return InterfaceKind::Vpn,
        Some("Bridge" | "Bond" | "VLAN" | "6to4") => return InterfaceKind::Virtual,
        Some("Ethernet") if physical => return InterfaceKind::Ethernet,
        _ => {}
    }
    // A physical controller is a network card even under a name that is usually virtual (Apple's
    // `anpi` peripheral links are IOKit Ethernet controllers), so a row the total counts never
    // shows a virtual icon.
    if physical {
        return match link_type {
            Some(IFT_IEEE80211) => InterfaceKind::Wifi,
            _ => InterfaceKind::Ethernet,
        };
    }
    let prefixed = |prefixes: &[&str]| {
        prefixes.iter().any(|prefix| {
            name.strip_prefix(prefix).is_some_and(|rest| {
                prefix.ends_with('-') || rest.is_empty() || rest.bytes().all(|b| b.is_ascii_digit())
            })
        })
    };
    if prefixed(VPN_PREFIXES) {
        return InterfaceKind::Vpn;
    }
    if prefixed(CELLULAR_PREFIXES) {
        return InterfaceKind::Cellular;
    }
    if prefixed(VIRTUAL_PREFIXES) {
        return InterfaceKind::Virtual;
    }
    match link_type {
        Some(IFT_IEEE80211) => InterfaceKind::Wifi,
        Some(IFT_CELLULAR) => InterfaceKind::Cellular,
        Some(IFT_PPP) => InterfaceKind::Vpn,
        Some(IFT_GIF | IFT_STF | IFT_L2VLAN | IFT_BRIDGE) => InterfaceKind::Virtual,
        _ => InterfaceKind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::{InterfaceKind::*, *};

    const IFT_ETHER: u8 = 0x06;

    #[test]
    fn hs2_r5w6cp_hardware_port_type_wins() {
        assert_eq!(
            classify("en0", Some(IFT_ETHER), Some("IEEE80211"), true),
            Wifi
        );
        assert_eq!(
            classify("en1", Some(IFT_ETHER), Some("Ethernet"), true),
            Ethernet
        );
        assert_eq!(
            classify("bridge0", Some(IFT_BRIDGE), Some("Bridge"), false),
            Virtual
        );
        assert_eq!(classify("ppp0", Some(IFT_PPP), Some("PPP"), false), Vpn);
        assert_eq!(
            classify("en9", Some(IFT_ETHER), Some("WWAN"), true),
            Cellular
        );
        // A non-physical "Ethernet" port (for example a USB tether) falls through to the name.
        assert_eq!(
            classify("en9", Some(IFT_ETHER), Some("Ethernet"), false),
            Other
        );
    }

    #[test]
    fn hs2_r5w6cp_name_prefixes_guess_tunnels_and_virtual_links() {
        for name in ["utun0", "utun8", "ipsec3", "tun0", "tap1", "wg0", "zt0"] {
            assert_eq!(classify(name, Some(0x01), None, false), Vpn, "{name}");
        }
        for name in [
            "bridge100",
            "vmenet0",
            "awdl0",
            "llw0",
            "anpi1",
            "nan0",
            "ap1",
            "gif0",
            "stf0",
            "veth9",
            "br-1a2b",
        ] {
            assert_eq!(
                classify(name, Some(IFT_ETHER), None, false),
                Virtual,
                "{name}"
            );
        }
        assert_eq!(
            classify("pdp_ip0", Some(IFT_CELLULAR), None, false),
            Cellular
        );
        // A prefix must be followed by a unit number: "apple0" is not an access point.
        assert_eq!(classify("apple0", Some(IFT_ETHER), None, false), Other);
        assert_eq!(classify("tunnel", None, None, false), Other);
    }

    #[test]
    fn hs2_r5w6cp_a_physical_controller_is_never_virtual() {
        // Seen on an Apple silicon Mac: `anpi*` links are IOKit Ethernet controllers the total counts.
        assert_eq!(classify("anpi0", Some(IFT_ETHER), None, true), Ethernet);
        assert_eq!(classify("en3", Some(IFT_ETHER), None, true), Ethernet);
        assert_eq!(classify("en1", Some(IFT_IEEE80211), None, true), Wifi);
        // The hardware-port type still decides first.
        assert_eq!(
            classify("en1", Some(IFT_ETHER), Some("IEEE80211"), true),
            Wifi
        );
    }

    #[test]
    fn hs2_r5w6cp_link_type_and_physical_controller_fill_the_rest() {
        assert_eq!(classify("wl0", Some(IFT_IEEE80211), None, false), Wifi);
        assert_eq!(classify("x0", Some(IFT_L2VLAN), None, false), Virtual);
        assert_eq!(classify("x1", Some(IFT_PPP), None, false), Vpn);
        assert_eq!(classify("en4", Some(IFT_ETHER), None, true), Ethernet);
        assert_eq!(classify("en4", None, None, true), Ethernet);
        assert_eq!(classify("en4", Some(IFT_ETHER), None, false), Other);
        assert_eq!(classify("en4", Some(0x01), None, true), Ethernet);
    }
}
