mod egress;

use rdocker_state::{EndpointRecord, Store};
use serde::Deserialize;
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    os::fd::AsRawFd,
    os::unix::fs::FileTypeExt,
    path::{Path, PathBuf},
    process::{Command as StdCommand, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional},
    net::{
        TcpListener, TcpSocket, TcpStream, UdpSocket, UnixListener, UnixStream,
        unix::{OwnedReadHalf, OwnedWriteHalf},
    },
    process::Command,
    sync::mpsc::{self, error::TrySendError},
    task::JoinSet,
};

use super::{GATEWAY, Port, Protocol, address};

const CONTROL_TIMEOUT: Duration = Duration::from_secs(5);
const GATEWAY_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_CONNECTIONS: usize = 256;
const MAX_DNS_REQUESTS: usize = 64;
const PROTO_TCP: u8 = 6;
const PROTO_UDP: u8 = 17;
const UDP_IDLE_POLL: Duration = Duration::from_secs(5);
const UDP_IDLE_TICKS: u8 = 6;
const MAX_UDP_DATAGRAM: usize = 65507;

fn socket(root: &Path, network_id: &str) -> PathBuf {
    root.join("networks")
        .join(format!("{}.sock", &network_id[..24]))
}

pub(in crate::containers) async fn connect_runtime(
    root: &Path,
    daemon: &Path,
    store: &Store,
    endpoint: &EndpointRecord,
) -> io::Result<Command> {
    let path = socket(root, &endpoint.network_id);
    let peer = match UnixStream::connect(&path).await {
        Ok(peer) => peer,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            // A dead gateway cannot be replaced while endpoints still use its
            // namespace. A replacement would put new endpoints on a second bridge.
            if !store
                .network_names(&endpoint.network_id)
                .map_err(io::Error::other)?
                .is_empty()
            {
                return Err(io::Error::other(
                    "network gateway is unavailable while containers are running",
                ));
            }
            let mut command = Command::new("unshare");
            if rdocker_runtime::bundle::current_uid_gid_bounds().is_some() {
                command.args(["--net", "--"]);
            } else {
                command.args(["--user", "--map-root-user", "--net", "--"]);
            }
            command
                .arg(daemon)
                .args(["--network-gateway", &endpoint.network_id, "--data-root"])
                .arg(root)
                .stdin(Stdio::null())
                .stdout(Stdio::null());
            let bootstrap = egress::Bootstrap::configure(&mut command)?;
            let mut child = command
                .spawn()
                .map_err(|error| io::Error::other(format!("unable to launch unshare: {error}")))?;
            let peer = tokio::time::timeout(GATEWAY_TIMEOUT, async {
                if let Some(bootstrap) = bootstrap {
                    bootstrap.start(&mut child).await?;
                }
                loop {
                    if let Ok(peer) = UnixStream::connect(&path).await {
                        return Ok(peer);
                    }
                    if let Some(status) = child.try_wait()?
                        && !status.success()
                    {
                        return Err(io::Error::other(format!(
                            "network gateway failed ({status})"
                        )));
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            })
            .await
            .map_err(|_| io::Error::other("network gateway did not initialize"))
            .and_then(|result| result);
            let peer = match peer {
                Ok(peer) => peer,
                Err(error) => {
                    let _ = child.kill().await;
                    return Err(error);
                }
            };
            tokio::spawn(async move {
                let _ = child.wait().await;
            });
            peer
        }
        Err(error) => return Err(error),
    };
    namespace_command(&peer)
}

pub(in crate::containers) async fn join_runtime(
    root: &Path,
    endpoint: &EndpointRecord,
) -> io::Result<Command> {
    namespace_command(&UnixStream::connect(socket(root, &endpoint.network_id)).await?)
}

fn namespace_command(peer: &UnixStream) -> io::Result<Command> {
    let pid = peer
        .peer_cred()?
        .pid()
        .ok_or_else(|| io::Error::other("network gateway has no process ID"))?;
    let mut command = Command::new("nsenter");
    if rdocker_runtime::bundle::current_uid_gid_bounds().is_some() {
        command.args(["--target", &pid.to_string(), "--net", "--"]);
    } else {
        command.args([
            "--target",
            &pid.to_string(),
            "--user",
            "--net",
            "--preserve-credentials",
            "--",
        ]);
    }
    Ok(command)
}

enum BoundSocket {
    Tcp(TcpListener, u16),
    Udp(Arc<UdpSocket>, u16),
}

pub(in crate::containers) fn publish(
    root: &Path,
    endpoint: &EndpointRecord,
    ports: &[Port],
) -> io::Result<JoinSet<()>> {
    let mut bound = Vec::with_capacity(ports.len());
    for port in ports {
        let bind_address = SocketAddrV4::new(port.host_ip, port.host);
        // Only a running monitor holds the host socket. Binding all sockets before
        // starting Youki also releases earlier bindings if any of them conflict.
        match port.protocol {
            Protocol::Tcp => {
                let socket = TcpSocket::new_v4()?;
                socket.set_reuseaddr(true)?;
                socket.bind(bind_address.into()).map_err(|error| {
                    io::Error::new(
                        error.kind(),
                        format!("cannot publish TCP port {bind_address}: {error}"),
                    )
                })?;
                bound.push(BoundSocket::Tcp(socket.listen(128)?, port.container));
            }
            Protocol::Udp => {
                // Do not set SO_REUSEADDR on UDP so conflicting host ports fail immediately.
                let socket = std::net::UdpSocket::bind(bind_address).map_err(|error| {
                    io::Error::new(
                        error.kind(),
                        format!("cannot publish UDP port {bind_address}: {error}"),
                    )
                })?;
                socket.set_nonblocking(true)?;
                bound.push(BoundSocket::Udp(
                    Arc::new(UdpSocket::from_std(socket)?),
                    port.container,
                ));
            }
        }
    }
    let path = socket(root, &endpoint.network_id);
    let mut relays = JoinSet::new();
    for socket in bound {
        let path = path.clone();
        match socket {
            BoundSocket::Tcp(listener, port) => {
                let [high, low] = port.to_be_bytes();
                let target = [PROTO_TCP, endpoint.address, high, low];
                relays.spawn(async move {
                    let mut connections = JoinSet::new();
                    loop {
                        tokio::select! {
                            _ = connections.join_next(), if !connections.is_empty() => {}
                            accepted = listener.accept(), if connections.len() < MAX_CONNECTIONS => {
                                let Ok((mut client, _)) = accepted else { break };
                                let path = path.clone();
                                connections.spawn(async move {
                                    if let Ok(mut relay) = UnixStream::connect(path).await
                                        && relay.write_all(&target).await.is_ok()
                                    {
                                        let _ = copy_bidirectional(&mut client, &mut relay).await;
                                    }
                                });
                            }
                        }
                    }
                });
            }
            BoundSocket::Udp(host_udp, port) => {
                let [high, low] = port.to_be_bytes();
                let target = [PROTO_UDP, endpoint.address, high, low];
                relays.spawn(async move {
                    let mut sessions: HashMap<SocketAddr, mpsc::Sender<Vec<u8>>> = HashMap::new();
                    let mut session_tasks = JoinSet::new();
                    let mut buf = vec![0u8; MAX_UDP_DATAGRAM];
                    loop {
                        tokio::select! {
                            _ = session_tasks.join_next(), if !session_tasks.is_empty() => {}
                            received = host_udp.recv_from(&mut buf) => {
                                let Ok((len, peer)) = received else { break };
                                let mut datagram = buf[..len].to_vec();
                                if let Some(tx) = sessions.get(&peer) {
                                    match tx.try_send(datagram) {
                                        Ok(()) | Err(TrySendError::Full(_)) => continue,
                                        Err(TrySendError::Closed(returned)) => {
                                            sessions.remove(&peer);
                                            datagram = returned;
                                        }
                                    }
                                }
                                sessions.retain(|_, tx| !tx.is_closed());
                                if sessions.len() >= MAX_CONNECTIONS {
                                    continue;
                                }
                                let (tx, rx) = mpsc::channel(64);
                                let _ = tx.try_send(datagram);
                                sessions.insert(peer, tx);
                                session_tasks.spawn(relay_host_udp_session(
                                    path.clone(),
                                    target,
                                    Arc::clone(&host_udp),
                                    peer,
                                    rx,
                                ));
                            }
                        }
                    }
                });
            }
        }
    }
    Ok(relays)
}

async fn relay_host_udp_session(
    path: PathBuf,
    target: [u8; 4],
    host_udp: Arc<UdpSocket>,
    peer: SocketAddr,
    mut rx: mpsc::Receiver<Vec<u8>>,
) {
    let Ok(Ok(relay)) = tokio::time::timeout(CONTROL_TIMEOUT, async {
        let mut relay = UnixStream::connect(&path).await?;
        relay.write_all(&target).await?;
        Ok::<_, io::Error>(relay)
    })
    .await
    else {
        return;
    };
    let (mut relay_read, mut relay_write) = relay.into_split();
    let active = Arc::new(AtomicBool::new(false));
    let active_out = Arc::clone(&active);
    let outbound = async move {
        while let Some(packet) = rx.recv().await {
            active_out.store(true, Ordering::Relaxed);
            if write_udp_frame(&mut relay_write, &packet).await.is_err() {
                break;
            }
        }
    };
    let active_in = Arc::clone(&active);
    let inbound = async move {
        while let Ok(Some(reply)) = read_udp_frame(&mut relay_read).await {
            active_in.store(true, Ordering::Relaxed);
            if host_udp.send_to(&reply, peer).await.is_err() {
                break;
            }
        }
    };
    tokio::select! {
        _ = outbound => {}
        _ = inbound => {}
        _ = idle_watchdog(&active) => {}
    }
}

async fn write_udp_frame(writer: &mut OwnedWriteHalf, packet: &[u8]) -> io::Result<()> {
    let length = u16::try_from(packet.len())
        .ok()
        .filter(|length| usize::from(*length) <= MAX_UDP_DATAGRAM)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "UDP datagram too large"))?;
    writer.write_all(&length.to_be_bytes()).await?;
    writer.write_all(packet).await
}

async fn read_udp_frame(reader: &mut OwnedReadHalf) -> io::Result<Option<Vec<u8>>> {
    let mut header = [0u8; 2];
    let first = reader.read(&mut header[..1]).await?;
    if first == 0 {
        return Ok(None);
    }
    reader.read_exact(&mut header[1..]).await?;
    let length = usize::from(u16::from_be_bytes(header));
    if length > MAX_UDP_DATAGRAM {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "UDP datagram frame exceeds maximum size",
        ));
    }
    let mut payload = vec![0u8; length];
    reader.read_exact(&mut payload).await?;
    Ok(Some(payload))
}

async fn idle_watchdog(active: &AtomicBool) {
    let mut idle_ticks = 0u8;
    loop {
        tokio::time::sleep(UDP_IDLE_POLL).await;
        if active.swap(false, Ordering::Relaxed) {
            idle_ticks = 0;
        } else {
            idle_ticks += 1;
            if idle_ticks >= UDP_IDLE_TICKS {
                break;
            }
        }
    }
}

pub async fn run_gateway(root: &Path, network_id: &str) -> io::Result<()> {
    if !valid_id(network_id, 64) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid network ID",
        ));
    }
    let store = Store::open(root.join("engine.sqlite3")).map_err(io::Error::other)?;
    if !store.network_exists(network_id).map_err(io::Error::other)? {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "network no longer exists",
        ));
    }
    let path = socket(root, network_id);
    let lock_path = path.with_extension("lock");
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)?;
    // The lock file stays in the private data root. Keeping its inode stable
    // serializes startup across monitors even if a previous gateway crashed.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let error = io::Error::last_os_error();
        return if error.kind() == io::ErrorKind::WouldBlock {
            Ok(())
        } else {
            Err(error)
        };
    }
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.file_type().is_socket() => fs::remove_file(&path)?,
        Ok(_) => return Err(io::Error::other("network gateway path is occupied")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }

    ip(&["link", "set", "lo", "up"])?;
    ip(&["link", "add", "rdbr0", "type", "bridge"])?;
    ip(&["addr", "add", &format!("{GATEWAY}/24"), "dev", "rdbr0"])?;
    ip(&["link", "set", "rdbr0", "up"])?;
    let nameservers: Arc<[_]> = egress::initialize().await?.into();
    let dns = Arc::new(UdpSocket::bind(SocketAddrV4::new(GATEWAY, 53)).await?);
    let proxy = UnixListener::bind(&path)?;
    let _socket = SocketFile(path);
    let mut queries = [0; 4096];
    let mut lookups = JoinSet::new();
    let mut relays = JoinSet::new();
    let mut check = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            _ = check.tick() => {
                if !root.join("engine.sqlite3").is_file()
                    || !store.network_exists(network_id).map_err(io::Error::other)?
                {
                    let _ = fs::remove_file(&lock_path);
                    return Ok(());
                }
            }
            result = dns.recv_from(&mut queries) => {
                let (length, source) = result?;
                if let Some((mut reply, external)) = dns_reply(&store, network_id, &queries[..length])? {
                    if !nameservers.is_empty() && external {
                        reply[3] = 2; // SERVFAIL when the upstream resolver is unavailable.
                        if lookups.len() < MAX_DNS_REQUESTS {
                            let socket = dns.clone();
                            let nameservers = Arc::clone(&nameservers);
                            let query = queries[..length].to_vec();
                            lookups.spawn(async move {
                                let response = egress::lookup(&nameservers, &query).await.unwrap_or(reply);
                                let _ = socket.send_to(&response, source).await;
                            });
                            continue;
                        }
                    }
                    let _ = dns.send_to(&reply, source).await;
                }
            }
            _ = lookups.join_next(), if !lookups.is_empty() => {}
            _ = relays.join_next(), if !relays.is_empty() => {}
            accepted = proxy.accept(), if relays.len() < MAX_CONNECTIONS => {
                let (mut stream, _) = accepted?;
                relays.spawn(async move {
                    let mut destination = [0; 4];
                    let header = tokio::time::timeout(CONTROL_TIMEOUT, async {
                        stream.read_exact(&mut destination).await?;
                        let [proto, host, high, low] = destination;
                        if !(2..=254).contains(&host) {
                            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid relay address"));
                        }
                        Ok((proto, SocketAddrV4::new(address(host), u16::from_be_bytes([high, low]))))
                    }).await;
                    let Ok(Ok((proto, target_addr))) = header else { return };
                    match proto {
                        PROTO_TCP => {
                            if let Ok(mut target) = TcpStream::connect(target_addr).await {
                                let _ = copy_bidirectional(&mut stream, &mut target).await;
                            }
                        }
                        PROTO_UDP => {
                            relay_gateway_udp(stream, target_addr).await;
                        }
                        _ => {}
                    }
                });
            }
        }
    }
}

struct SocketFile(PathBuf);

impl Drop for SocketFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

async fn relay_gateway_udp(stream: UnixStream, target_addr: SocketAddrV4) {
    let Ok(container_udp) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await else {
        return;
    };
    if container_udp.connect(target_addr).await.is_err() {
        return;
    }
    let container_udp = Arc::new(container_udp);
    let (mut stream_read, mut stream_write) = stream.into_split();
    let active = Arc::new(AtomicBool::new(false));
    let active_out = Arc::clone(&active);
    let udp_out = Arc::clone(&container_udp);
    let outbound = async move {
        while let Ok(Some(packet)) = read_udp_frame(&mut stream_read).await {
            active_out.store(true, Ordering::Relaxed);
            if let Err(error) = udp_out.send(&packet).await
                && error.kind() != io::ErrorKind::ConnectionRefused
            {
                break;
            }
        }
    };
    let active_in = Arc::clone(&active);
    let inbound = async move {
        let mut buf = vec![0u8; MAX_UDP_DATAGRAM];
        loop {
            match container_udp.recv(&mut buf).await {
                Ok(len) => {
                    active_in.store(true, Ordering::Relaxed);
                    if write_udp_frame(&mut stream_write, &buf[..len])
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {}
                Err(_) => break,
            }
        }
    };
    tokio::select! {
        _ = outbound => {}
        _ = inbound => {}
        _ = idle_watchdog(&active) => {}
    }
}

pub fn run_hook(host: u8, interface: &str) -> io::Result<()> {
    #[derive(Deserialize)]
    struct HookState {
        pid: u32,
    }
    if !(2..=254).contains(&host) || !valid_id(interface, 12) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid network endpoint",
        ));
    }
    let HookState { pid } =
        serde_json::from_reader(io::stdin().take(64 * 1024)).map_err(io::Error::other)?;
    if pid == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid container PID",
        ));
    }
    let pid = pid.to_string();
    let interface = format!("rd{interface}");
    ip(&[
        "link", "add", &interface, "type", "veth", "peer", "name", "eth0", "netns", &pid,
    ])?;
    let setup = || {
        ip(&["link", "set", &interface, "master", "rdbr0"])?;
        ip(&["link", "set", &interface, "up"])?;
        ns_ip(&pid, &["link", "set", "lo", "up"])?;
        ns_ip(
            &pid,
            &[
                "addr",
                "add",
                &format!("{}/24", address(host)),
                "dev",
                "eth0",
            ],
        )?;
        ns_ip(&pid, &["link", "set", "eth0", "up"])?;
        if egress::configured()? {
            ns_ip(
                &pid,
                &[
                    "route",
                    "add",
                    "default",
                    "via",
                    &GATEWAY.to_string(),
                    "dev",
                    "eth0",
                ],
            )?;
        }
        Ok(())
    };
    if let Err(error) = setup() {
        let _ = ip(&["link", "delete", &interface]);
        return Err(error);
    }
    Ok(())
}

fn valid_id(id: &str, len: usize) -> bool {
    id.len() == len && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn ip(args: &[&str]) -> io::Result<()> {
    checked(StdCommand::new("ip").args(args))
}

fn ns_ip(pid: &str, args: &[&str]) -> io::Result<()> {
    checked(
        StdCommand::new("nsenter")
            .args(["--target", pid, "--net", "--", "ip"])
            .args(args),
    )
}

fn checked(command: &mut StdCommand) -> io::Result<()> {
    let output = command.output()?;
    if output.status.success() {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "{} failed: {}",
        command.get_program().to_string_lossy(),
        String::from_utf8_lossy(&output.stderr).trim()
    )))
}

fn dns_reply(store: &Store, network_id: &str, query: &[u8]) -> io::Result<Option<(Vec<u8>, bool)>> {
    if query.len() < 17 || query[2] & 0xf8 != 0 || query[4..6] != [0, 1] {
        return Ok(None);
    }
    let mut offset = 12;
    let mut labels = Vec::new();
    loop {
        let Some(&count) = query.get(offset) else {
            return Ok(None);
        };
        offset += 1;
        if count == 0 {
            break;
        }
        if count > 63 || offset + usize::from(count) > 255 + 12 {
            return Ok(None);
        }
        let Some(label) = query.get(offset..offset + usize::from(count)) else {
            return Ok(None);
        };
        let Ok(label) = std::str::from_utf8(label) else {
            return Ok(None);
        };
        labels.push(label);
        offset += usize::from(count);
    }
    let Some(kind) = query.get(offset..offset + 4) else {
        return Ok(None);
    };
    let requested = labels.join(".");
    let mut matches = Vec::new();
    if kind[2..4] == [0, 1] {
        for (name, aliases, host) in store.network_names(network_id).map_err(io::Error::other)? {
            let aliases =
                serde_json::from_str::<Vec<String>>(&aliases).map_err(io::Error::other)?;
            if name.eq_ignore_ascii_case(&requested)
                || aliases
                    .iter()
                    .any(|alias| alias.eq_ignore_ascii_case(&requested))
            {
                matches.push(host);
            }
        }
    }
    let response_code = if matches.is_empty() { 3 } else { 0 };
    let mut reply = vec![
        query[0],
        query[1],
        0x84 | (query[2] & 1),
        response_code,
        0,
        1,
        0,
        0,
        0,
        0,
        0,
        0,
    ];
    reply.extend_from_slice(&query[12..offset + 4]);
    if kind[..2] == [0, 1] || kind[..2] == [0, 255] {
        let maximum = (512 - reply.len()) / 16;
        if matches.len() > maximum {
            reply[2] |= 0x02;
            matches.truncate(maximum);
        }
        reply[6..8].copy_from_slice(&(matches.len() as u16).to_be_bytes());
        for host in matches {
            reply.extend_from_slice(&[0xc0, 0x0c, 0, 1, 0, 1, 0, 0, 0, 1, 0, 4]);
            reply.extend_from_slice(&address(host).octets());
        }
    }
    let external = response_code == 3 && kind[2..4] == [0, 1] && requested.contains('.');
    Ok(Some((reply, external)))
}
