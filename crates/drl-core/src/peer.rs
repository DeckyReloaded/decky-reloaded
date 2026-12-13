//! Who is on the other end of a connection. The token gives root, so only this device's root, the loader's own user and
//! the Steam user get it: not the network (a loader run with `SERVER_HOST=0.0.0.0`), other users or system services.
//! Every process of the Steam user still does, as in Decky (docs/security.md).

use std::net::SocketAddr;

/// Whether the program at `peer`, connected to the loader's `port`, may have the token.
pub(crate) fn may_have_token(peer: SocketAddr, port: u16) -> bool {
    if !peer.ip().to_canonical().is_loopback() {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        let tables = ["/proc/net/tcp", "/proc/net/tcp6"].map(std::fs::read_to_string);
        // shortcut: let in when the kernel's tables cannot be read or the program is already gone, rather than lock
        // Steam out; tighten if a system without /proc/net ever runs the loader
        let found = tables
            .iter()
            .flatten()
            .find_map(|table| owner(table, peer.port(), port));
        found.is_none_or(allowed)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = port;
        true
    }
}

#[cfg(target_os = "linux")]
fn allowed(uid: u32) -> bool {
    uid == 0
        || uid == nix::unistd::geteuid().as_raw()
        || crate::host_user::ids().is_some_and(|(steam, _)| steam == uid)
}

/// The user owning the socket from `from` to `to` in a table of /proc/net/tcp's format:
/// `sl local_address rem_address st … uid …`, addresses as `HEXADDR:HEXPORT`.
#[cfg(any(target_os = "linux", test))]
fn owner(table: &str, from: u16, to: u16) -> Option<u32> {
    let port = |address: &str| u16::from_str_radix(address.rsplit_once(':')?.1, 16).ok();
    table.lines().skip(1).find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let ours = port(fields.get(1)?)? == from && port(fields.get(2)?)? == to;
        ours.then(|| fields.get(7)?.parse().ok()).flatten()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:0539 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 1 1 0 100 0 0 10 0
   1: 0100007F:0539 0100007F:A1B2 01 00000000:00000000 00:00000000 00000000     0        0 2 1 0 20 4 30 10 -1
   2: 0100007F:A1B2 0100007F:0539 01 00000000:00000000 00:00000000 00000000  1000        0 3 1 0 20 4 30 10 -1
";

    #[test]
    fn the_owner_is_the_clients_socket_not_the_loaders() {
        assert_eq!(owner(TABLE, 0xA1B2, 1337), Some(1000));
        assert_eq!(owner(TABLE, 0xA1B3, 1337), None);
        assert_eq!(owner("", 1, 2), None);
    }

    #[test]
    fn the_network_never_gets_it() {
        assert!(!may_have_token("192.168.1.5:40000".parse().unwrap(), 1337));
        assert!(!may_have_token(
            "[::ffff:192.168.1.5]:40000".parse().unwrap(),
            1337
        ));
    }
}
