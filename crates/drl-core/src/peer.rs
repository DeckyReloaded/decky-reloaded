//! Who is on the other end of a connection. The token gives root, so only this device's root, the loader's own user and
//! the Steam user get it: not the network (a loader run with `SERVER_HOST=0.0.0.0`), other users or system services.
//! Every process of the Steam user still does, as in Decky (docs/security.md).

#[cfg(any(target_os = "linux", test))]
use std::net::IpAddr;
use std::net::SocketAddr;

/// Whether the program at `peer`, connected to the loader's `port`, may have the token.
pub(crate) fn may_have_token(peer: SocketAddr, port: u16) -> bool {
    if !peer.ip().to_canonical().is_loopback() {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        let read = || ["/proc/net/tcp", "/proc/net/tcp6"].map(std::fs::read_to_string);
        // twice, as a table that changes while it is read can miss a line
        (0..2)
            .find_map(|_| judge(&read(), peer, port))
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = port;
        true
    }
}

/// `None`: the tables do not have the connection.
#[cfg(target_os = "linux")]
fn judge(tables: &[std::io::Result<String>], peer: SocketAddr, port: u16) -> Option<bool> {
    // shortcut: let in when the kernel has no such tables, rather than lock Steam out; tighten if a system without
    // /proc/net ever runs the loader. Not on other errors: any user can use up the files the loader may open
    let missing = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    if tables.iter().all(|t| t.as_ref().is_err_and(missing)) {
        return Some(true);
    }
    let mut tables = tables.iter().flatten();
    tables
        .find_map(|table| owner(table, peer, port))
        .map(allowed)
}

#[cfg(target_os = "linux")]
fn allowed(uid: u32) -> bool {
    uid == 0
        || uid == nix::unistd::geteuid().as_raw()
        || crate::host_user::ids().is_some_and(|(steam, _)| steam == uid)
}

/// The user owning the open connection (state 01) from `from` to the port `to` in a table of /proc/net/tcp's format:
/// `sl local_address rem_address st … uid …`. The address counts too: another user can take Steam's port on 127.0.0.2.
/// A closed one does not count: the kernel shows what is left of it as root's, whoever opened it.
#[cfg(any(target_os = "linux", test))]
fn owner(table: &str, from: SocketAddr, to: u16) -> Option<u32> {
    let from = (from.ip().to_canonical(), from.port());
    table.lines().skip(1).find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let ours = address(fields.get(1)?)? == from
            && address(fields.get(2)?)?.1 == to
            && *fields.get(3)? == "01";
        ours.then(|| fields.get(7)?.parse().ok()).flatten()
    })
}

/// `HEXADDR:HEXPORT`; the address is one word of four bytes (IPv6: four words) as they are in the kernel's memory.
#[cfg(any(target_os = "linux", test))]
fn address(text: &str) -> Option<(IpAddr, u16)> {
    let (address, port) = text.split_once(':')?;
    let word = |at: usize| u32::from_str_radix(address.get(at..at + 8)?, 16).ok();
    let ip = match address.len() {
        8 => IpAddr::from(word(0)?.to_ne_bytes()),
        32 => {
            let mut bytes = [0; 16];
            for (i, part) in bytes.as_chunks_mut().0.iter_mut().enumerate() {
                *part = word(i * 8)?.to_ne_bytes();
            }
            IpAddr::from(bytes)
        }
        _ => return None,
    };
    Some((ip.to_canonical(), u16::from_str_radix(port, 16).ok()?))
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
        let owner = |table, from: &str| owner(table, from.parse().unwrap(), 1337);
        assert_eq!(owner(TABLE, "127.0.0.1:41394"), Some(1000));
        assert_eq!(owner(TABLE, "127.0.0.1:41395"), None);
        assert_eq!(owner("", "127.0.0.1:41394"), None);
        // another user with the same port on another address of this device
        assert_eq!(owner(TABLE, "127.0.0.2:41394"), None);
        let other =
            "   3: 0200007F:A1B2 0100007F:0539 01 00000000:00000000 00:00000000 00000000  1001 0 4";
        let both = format!("{TABLE}{other}\n");
        assert_eq!(owner(&both, "127.0.0.2:41394"), Some(1001));
        assert_eq!(owner(&both, "127.0.0.1:41394"), Some(1000));
        assert_eq!(owner(&both, "[::ffff:127.0.0.2]:41394"), Some(1001));
        // closed by its program: the kernel shows root
        let closed = TABLE.replace(
            "0100007F:0539 01 00000000:00000000 00:00000000 00000000  1000",
            "0100007F:0539 05 00000000:00000000 00:00000000 00000000     0",
        );
        assert_ne!(closed, TABLE);
        assert_eq!(owner(&closed, "127.0.0.1:41394"), None);
    }

    #[test]
    fn owners_in_the_table_of_ipv6() {
        let table = "\
  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid
   0: 0000000000000000FFFF00000100007F:A1B2 0000000000000000FFFF00000100007F:0539 01 00000000:00000000 00:00000000 00000000  1000 0 3
   1: 00000000000000000000000001000000:A1B2 00000000000000000000000001000000:0539 01 00000000:00000000 00:00000000 00000000  1001 0 4
";
        let owner = |from: &str| owner(table, from.parse().unwrap(), 1337);
        assert_eq!(owner("127.0.0.1:41394"), Some(1000));
        assert_eq!(owner("[::1]:41394"), Some(1001));
    }

    /// The real table, whatever the byte order of this CPU is.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_kernels_table_is_read() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let to = listener.local_addr().unwrap();
        let client = std::net::TcpStream::connect(to).unwrap();
        let table = std::fs::read_to_string("/proc/net/tcp").unwrap();
        let found = owner(&table, client.local_addr().unwrap(), to.port());
        assert_eq!(found, Some(nix::unistd::geteuid().as_raw()));

        let (_server, peer) = listener.accept().unwrap();
        assert!(may_have_token(peer, to.port()));
        drop(client);
        assert!(!may_have_token(peer, to.port()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn tables_that_cannot_be_read_let_nobody_in() {
        use std::io::{Error, ErrorKind};
        let judge =
            |tables: [Error; 2]| judge(&tables.map(Err), "127.0.0.1:41394".parse().unwrap(), 1337);
        let missing = || Error::from(ErrorKind::NotFound);
        let too_many_files = || Error::from_raw_os_error(24);
        assert_eq!(judge([too_many_files(), too_many_files()]), None);
        assert_eq!(judge([too_many_files(), missing()]), None);
        assert_eq!(judge([missing(), missing()]), Some(true)); // a kernel without them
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
