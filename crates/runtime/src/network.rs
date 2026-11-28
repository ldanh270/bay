use std::{fs, io, net::Ipv4Addr};

/// Return host-configured IPv4 resolvers that a private IPv4 namespace can route to.
pub fn resolver_ipv4() -> io::Result<Vec<Ipv4Addr>> {
    for source in ["/etc/resolv.conf", "/run/systemd/resolve/resolv.conf"] {
        match fs::read_to_string(source) {
            Ok(config) => {
                let servers = parse_resolvers(&config);
                if !servers.is_empty() {
                    return Ok(servers);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(Vec::new())
}

fn parse_resolvers(config: &str) -> Vec<Ipv4Addr> {
    let mut servers = Vec::new();
    for line in config.lines() {
        let mut fields = line
            .split(['#', ';'])
            .next()
            .unwrap_or_default()
            .split_whitespace();
        if fields.next() != Some("nameserver") {
            continue;
        }
        let Some(server) = fields
            .next()
            .and_then(|field| field.parse::<Ipv4Addr>().ok())
        else {
            continue;
        };
        if !(server.is_loopback()
            || server.is_unspecified()
            || server.is_broadcast()
            || server.is_multicast()
            || server.is_link_local()
            || server.octets().starts_with(&[10, 0, 2]))
            && !servers.contains(&server)
        {
            servers.push(server);
        }
    }
    servers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omits_host_loopback_and_slirp_local_nameservers() {
        let servers = parse_resolvers(
            "nameserver 127.0.0.53\nnameserver 10.0.2.3\nnameserver ::1\n\
             nameserver 10.1.0.53 # upstream\nnameserver 10.1.0.53\n",
        );
        assert_eq!(servers, [Ipv4Addr::new(10, 1, 0, 53)]);
    }
}
