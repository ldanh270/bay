use std::{
    env,
    ffi::OsString,
    fs,
    io::{self, Write},
    net::{Ipv4Addr, SocketAddrV4},
    os::{fd::OwnedFd, unix::net::UnixStream},
    process::{Command as StdCommand, Stdio},
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    net::UdpSocket,
    process::{Child, Command},
};

use super::checked;

const TAP: &str = "rdtap0";
const SUBNET: &str = "10.89.0.0/24";

fn executable() -> Option<OsString> {
    env::var_os("RDOCKER_SLIRP4NETNS").filter(|path| !path.is_empty())
}

pub(super) struct Bootstrap {
    executable: OsString,
    lifetime: UnixStream,
}

impl Bootstrap {
    pub(super) fn configure(command: &mut Command) -> io::Result<Option<Self>> {
        let Some(executable) = executable() else {
            return Ok(None);
        };
        let (lifetime, gateway) = UnixStream::pair()?;
        command
            .stdin(Stdio::from(OwnedFd::from(gateway)))
            .stdout(Stdio::piped());
        Ok(Some(Self {
            executable,
            lifetime,
        }))
    }

    pub(super) async fn start(self, gateway: &mut Child) -> io::Result<()> {
        let mut ready = gateway.stdout.take().expect("piped gateway stdout");
        let mut signal = [0];
        if ready.read(&mut signal).await? == 0 {
            // Another monitor won startup and will initialize this bridge.
            return Ok(());
        }
        let pid = gateway
            .id()
            .ok_or_else(|| io::Error::other("network gateway closed during initialization"))?;
        if signal != [1] {
            return Err(io::Error::other(
                "unexpected network gateway startup signal",
            ));
        }
        let mut helper = Command::new(self.executable)
            .args([
                "--configure",
                "--disable-host-loopback",
                "--disable-dns",
                "--enable-sandbox",
                "--enable-seccomp",
                "--exit-fd=0",
                "--mtu=1500",
                &pid.to_string(),
                TAP,
            ])
            // Closing the gateway's end of this socket tells Slirp to exit.
            .stdin(Stdio::from(OwnedFd::from(self.lifetime)))
            .stdout(Stdio::null())
            .spawn()
            .map_err(|error| io::Error::other(format!("unable to start slirp4netns: {error}")))?;
        tokio::spawn(async move {
            let _ = helper.wait().await;
        });
        Ok(())
    }
}

pub(super) async fn initialize() -> io::Result<Vec<Ipv4Addr>> {
    if executable().is_none() {
        return Ok(Vec::new());
    }
    let nameservers = rdocker_runtime::network::resolver_ipv4()?;
    {
        let mut ready = io::stdout().lock();
        ready.write_all(&[1])?;
        ready.flush()?;
    }
    tokio::time::timeout(Duration::from_secs(4), async {
        while !configured()? {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        Ok::<_, io::Error>(())
    })
    .await
    .map_err(|_| io::Error::other("slirp4netns did not configure the bridge uplink"))??;

    // This process is already inside the project's network namespace.
    fs::write("/proc/sys/net/ipv4/ip_forward", "1\n")?;
    checked(StdCommand::new("iptables").args(["-P", "FORWARD", "DROP"]))?;
    checked(StdCommand::new("iptables").args([
        "-A", "FORWARD", "-i", "rdbr0", "-o", "rdbr0", "-s", SUBNET, "-d", SUBNET, "-j", "ACCEPT",
    ]))?;
    checked(StdCommand::new("iptables").args([
        "-A", "FORWARD", "-i", "rdbr0", "-o", TAP, "-s", SUBNET, "-j", "ACCEPT",
    ]))?;
    checked(StdCommand::new("iptables").args([
        "-A",
        "FORWARD",
        "-i",
        TAP,
        "-o",
        "rdbr0",
        "-d",
        SUBNET,
        "-m",
        "conntrack",
        "--ctstate",
        "ESTABLISHED,RELATED",
        "-j",
        "ACCEPT",
    ]))?;
    checked(StdCommand::new("iptables").args([
        "-t",
        "nat",
        "-A",
        "POSTROUTING",
        "-s",
        SUBNET,
        "-o",
        TAP,
        "-j",
        "MASQUERADE",
    ]))?;
    Ok(nameservers)
}

pub(super) fn configured() -> io::Result<bool> {
    let output = StdCommand::new("ip")
        .args(["-4", "route", "show", "default", "dev", TAP])
        .output()?;
    Ok(output.status.success() && output.stdout.starts_with(b"default "))
}

pub(super) async fn lookup(nameservers: &[Ipv4Addr], query: &[u8]) -> io::Result<Vec<u8>> {
    for &nameserver in nameservers {
        if let Ok(Ok(response)) = tokio::time::timeout(
            Duration::from_secs(1),
            send_query(SocketAddrV4::new(nameserver, 53), query),
        )
        .await
        {
            return Ok(response);
        }
    }
    Err(io::Error::other("upstream DNS query failed"))
}

async fn send_query(nameserver: SocketAddrV4, query: &[u8]) -> io::Result<Vec<u8>> {
    let upstream = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
    upstream.connect(nameserver).await?;
    upstream.send(query).await?;
    let mut response = vec![0; 4096];
    let count = upstream.recv(&mut response).await?;
    if count < 12 || response[..2] != query[..2] || response[2] & 0x80 == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid upstream DNS reply",
        ));
    }
    response.truncate(count);
    Ok(response)
}
