//! Minimal IPv4 configuration for PRTW.
//!
//! PRTW has no libc and no `ip` dependency, so interfaces are configured with
//! `ioctl(2)` on a datagram socket. Static configuration is the boot default;
//! a small DHCP client (DISCOVER/OFFER/REQUEST/ACK over UDP) is also included
//! so real networks can hand out an address without BusyBox.

use crate::sys;
use std::ffi::CString;
use std::fs;
use std::io;
use std::net::Ipv4Addr;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const AF_INET: i32 = 2;
const SOCK_DGRAM: i32 = 2;
const IPPROTO_UDP: i32 = 17;

const SOL_SOCKET: i32 = 1;
const SO_REUSEADDR: i32 = 2;
const SO_BROADCAST: i32 = 6;
const SO_BINDTODEVICE: i32 = 25;

const DHCP_SERVER_PORT: u16 = 67;
const DHCP_CLIENT_PORT: u16 = 68;
const DHCP_MAGIC: [u8; 4] = [99, 130, 83, 99];
const DHCPDISCOVER: u8 = 1;
const DHCPOFFER: u8 = 2;
const DHCPREQUEST: u8 = 3;
const DHCPACK: u8 = 5;
const OPTION_PAD: u8 = 0;
const OPTION_END: u8 = 255;

const SIOCADDRT: usize = 0x890b;
const SIOCDELRT: usize = 0x890c;
const SIOCGIFFLAGS: usize = 0x8913;
const SIOCSIFFLAGS: usize = 0x8914;
const SIOCGIFADDR: usize = 0x8915;
const SIOCSIFADDR: usize = 0x8916;
const SIOCGIFNETMASK: usize = 0x891b;
const SIOCSIFNETMASK: usize = 0x891c;

const IFF_UP: u16 = 0x1;
const RTF_UP: u16 = 0x1;
const RTF_GATEWAY: u16 = 0x2;

pub const CONFIG_PATH: &str = "/etc/prtw/network";
const RESOLV_CONF: &str = "/etc/resolv.conf";

/// Linux `struct ifreq` is 40 bytes on x86_64: a 16-byte name followed by a
/// 24-byte union. The union is addressed through a byte buffer so the code
/// does not depend on Rust's struct padding.
#[repr(C)]
#[derive(Clone, Copy)]
struct IfReq {
    name: [u8; 16],
    data: [u8; 24],
}

impl IfReq {
    fn new(name: &str) -> io::Result<Self> {
        let bytes = name.as_bytes();
        if bytes.is_empty() || bytes.len() >= 16 {
            return Err(invalid(format!("invalid interface name: {name}")));
        }
        let mut req = IfReq {
            name: [0; 16],
            data: [0; 24],
        };
        req.name[..bytes.len()].copy_from_slice(bytes);
        Ok(req)
    }

    fn set_sockaddr(&mut self, addr: Ipv4Addr) {
        self.data = [0; 24];
        self.data[0..2].copy_from_slice(&(AF_INET as u16).to_ne_bytes());
        self.data[4..8].copy_from_slice(&addr.octets());
    }

    fn sockaddr(&self) -> Ipv4Addr {
        Ipv4Addr::new(self.data[4], self.data[5], self.data[6], self.data[7])
    }

    fn flags(&self) -> u16 {
        u16::from_ne_bytes([self.data[0], self.data[1]])
    }

    fn set_flags(&mut self, flags: u16) {
        self.data[0..2].copy_from_slice(&flags.to_ne_bytes());
    }
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn ifreq_ptr(req: &mut IfReq) -> usize {
    req as *mut IfReq as usize
}

fn socket_fd() -> io::Result<i32> {
    sys::socket(AF_INET, SOCK_DGRAM, 0)
}

fn write_sockaddr(buf: &mut [u8], addr: Ipv4Addr) {
    buf[0..2].copy_from_slice(&(AF_INET as u16).to_ne_bytes());
    buf[2..4].copy_from_slice(&0u16.to_be_bytes());
    buf[4..8].copy_from_slice(&addr.octets());
    for byte in &mut buf[8..16] {
        *byte = 0;
    }
}

/// Bring an interface up or down without changing its address.
pub fn set_up(name: &str, up: bool) -> io::Result<()> {
    let fd = socket_fd()?;
    let result = (|| {
        let mut req = IfReq::new(name)?;
        sys::ioctl(fd, SIOCGIFFLAGS, ifreq_ptr(&mut req))?;
        let flags = if up {
            req.flags() | IFF_UP
        } else {
            req.flags() & !IFF_UP
        };
        req.set_flags(flags);
        sys::ioctl(fd, SIOCSIFFLAGS, ifreq_ptr(&mut req))
    })();
    let _ = sys::close(fd);
    result
}

/// Assign an IPv4 address and netmask, then bring the interface up.
pub fn set_ipv4(name: &str, address: Ipv4Addr, netmask: Ipv4Addr) -> io::Result<()> {
    let fd = socket_fd()?;
    let result = (|| {
        let mut req = IfReq::new(name)?;
        req.set_sockaddr(address);
        sys::ioctl(fd, SIOCSIFADDR, ifreq_ptr(&mut req))?;
        req.set_sockaddr(netmask);
        sys::ioctl(fd, SIOCSIFNETMASK, ifreq_ptr(&mut req))?;
        sys::ioctl(fd, SIOCGIFFLAGS, ifreq_ptr(&mut req))?;
        req.set_flags(req.flags() | IFF_UP);
        sys::ioctl(fd, SIOCSIFFLAGS, ifreq_ptr(&mut req))
    })();
    let _ = sys::close(fd);
    result
}

fn route_request(name: &str, gateway: Ipv4Addr) -> io::Result<([u8; 120], CString)> {
    let device = CString::new(name).map_err(|_| invalid("interface name contains NUL".into()))?;
    let mut route = [0u8; 120];

    // struct rtentry, as laid out on x86_64 Linux:
    //   rt_dst=8, rt_gateway=24, rt_genmask=40, rt_flags=56, rt_dev=88
    write_sockaddr(&mut route[8..24], Ipv4Addr::UNSPECIFIED);
    write_sockaddr(&mut route[24..40], gateway);
    write_sockaddr(&mut route[40..56], Ipv4Addr::UNSPECIFIED);
    route[56..58].copy_from_slice(&(RTF_UP | RTF_GATEWAY).to_ne_bytes());
    route[88..96].copy_from_slice(&(device.as_ptr() as usize).to_ne_bytes());
    Ok((route, device))
}

pub fn add_default_route(name: &str, gateway: Ipv4Addr) -> io::Result<()> {
    let fd = socket_fd()?;
    let result = (|| {
        let (mut route, _device) = route_request(name, gateway)?;
        sys::ioctl(fd, SIOCADDRT, route.as_mut_ptr() as usize)
    })();
    let _ = sys::close(fd);
    result
}

pub fn delete_default_route(name: &str, gateway: Ipv4Addr) -> io::Result<()> {
    let fd = socket_fd()?;
    let result = (|| {
        let (mut route, _device) = route_request(name, gateway)?;
        sys::ioctl(fd, SIOCDELRT, route.as_mut_ptr() as usize)
    })();
    let _ = sys::close(fd);
    result
}

fn get_sockaddr(fd: i32, name: &str, request: usize) -> io::Result<Ipv4Addr> {
    let mut req = IfReq::new(name)?;
    sys::ioctl(fd, request, ifreq_ptr(&mut req))?;
    Ok(req.sockaddr())
}

/// Read the current default gateway from /proc/net/route.
pub fn default_gateway() -> Option<Ipv4Addr> {
    let text = fs::read_to_string("/proc/net/route").ok()?;
    for line in text.lines().skip(1) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 4 || fields[1] != "00000000" {
            continue;
        }
        let raw = u32::from_str_radix(fields[2], 16).ok()?;
        let [a, b, c, d] = raw.to_le_bytes();
        let gateway = Ipv4Addr::new(a, b, c, d);
        if !gateway.is_unspecified() {
            return Some(gateway);
        }
    }
    None
}

pub fn prefix_len(netmask: Ipv4Addr) -> u8 {
    u32::from(netmask).count_ones() as u8
}

pub fn netmask_from_prefix(prefix: u8) -> Option<Ipv4Addr> {
    if prefix > 32 {
        return None;
    }
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - u32::from(prefix))
    };
    Some(Ipv4Addr::from(mask))
}

/// Parse `a.b.c.d` or `a.b.c.d/nn`.
pub fn parse_cidr(input: &str) -> Option<(Ipv4Addr, Option<u8>)> {
    match input.split_once('/') {
        Some((addr, prefix)) => {
            let address = addr.parse::<Ipv4Addr>().ok()?;
            let prefix = prefix.parse::<u8>().ok()?;
            netmask_from_prefix(prefix)?;
            Some((address, Some(prefix)))
        }
        None => Some((input.parse::<Ipv4Addr>().ok()?, None)),
    }
}

pub fn interface_exists(name: &str) -> bool {
    Path::new(&format!("/sys/class/net/{name}")).exists()
}

/// Wait for a network interface to appear after its driver module was loaded.
pub fn wait_for_interface(name: &str, timeout: Duration) -> bool {
    let start = Instant::now();
    loop {
        if interface_exists(name) {
            return true;
        }
        if start.elapsed() >= timeout {
            return false;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn read_first_line(path: String) -> String {
    fs::read_to_string(path)
        .map(|text| text.trim().to_string())
        .unwrap_or_default()
}

pub struct Interface {
    pub name: String,
    pub mac: String,
    pub operstate: String,
    pub address: Option<Ipv4Addr>,
    pub netmask: Option<Ipv4Addr>,
}

impl Interface {
    pub fn cidr(&self) -> String {
        match (self.address, self.netmask) {
            (Some(address), Some(netmask)) => {
                format!("{address}/{}", prefix_len(netmask))
            }
            (Some(address), None) => address.to_string(),
            _ => "unconfigured".to_string(),
        }
    }
}

pub fn list_interfaces() -> io::Result<Vec<Interface>> {
    let fd = socket_fd()?;
    let result = (|| {
        let mut names = Vec::new();
        for entry in fs::read_dir("/sys/class/net")? {
            names.push(entry?.file_name().to_string_lossy().into_owned());
        }
        names.sort();

        let mut interfaces = Vec::new();
        for name in names {
            interfaces.push(Interface {
                mac: read_first_line(format!("/sys/class/net/{name}/address")),
                operstate: read_first_line(format!("/sys/class/net/{name}/operstate")),
                address: get_sockaddr(fd, &name, SIOCGIFADDR).ok(),
                netmask: get_sockaddr(fd, &name, SIOCGIFNETMASK).ok(),
                name,
            });
        }
        Ok(interfaces)
    })();
    let _ = sys::close(fd);
    result
}

pub fn set_dns(servers: &[Ipv4Addr]) -> io::Result<()> {
    let mut text = String::from("# Generated by prtw-init / prtw-sh\n");
    for server in servers {
        text.push_str(&format!("nameserver {server}\n"));
    }
    fs::write(RESOLV_CONF, text)
}

pub fn read_dns() -> Vec<Ipv4Addr> {
    let Ok(text) = fs::read_to_string(RESOLV_CONF) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            (fields.next() == Some("nameserver"))
                .then(|| fields.next())
                .flatten()
                .and_then(|value| value.parse().ok())
        })
        .collect()
}

fn sockaddr_in(address: Ipv4Addr, port: u16) -> [u8; 16] {
    let mut raw = [0u8; 16];
    raw[0..2].copy_from_slice(&(AF_INET as u16).to_ne_bytes());
    raw[2..4].copy_from_slice(&port.to_be_bytes());
    raw[4..8].copy_from_slice(&address.octets());
    raw
}

fn ipv4_at(data: &[u8]) -> Ipv4Addr {
    Ipv4Addr::new(data[0], data[1], data[2], data[3])
}

fn apply_gateway(interface: &str, gateway: Ipv4Addr) -> io::Result<()> {
    let current = default_gateway();
    if current != Some(gateway) {
        if let Some(old) = current {
            // Best effort: an old route may already be gone.
            let _ = delete_default_route(interface, old);
        }
    }
    match add_default_route(interface, gateway) {
        Ok(()) => Ok(()),
        Err(error) if error.raw_os_error() == Some(17) => Ok(()),
        Err(error) => Err(error),
    }
}

fn mac_address(interface: &str) -> io::Result<[u8; 6]> {
    let text = fs::read_to_string(format!("/sys/class/net/{interface}/address"))?;
    let mut mac = [0u8; 6];
    let mut count = 0;
    for part in text.trim().split(':') {
        if count >= mac.len() {
            return Err(invalid(format!("invalid MAC address: {}", text.trim())));
        }
        mac[count] = u8::from_str_radix(part, 16)
            .map_err(|_| invalid(format!("invalid MAC address: {}", text.trim())))?;
        count += 1;
    }
    if count != mac.len() {
        return Err(invalid(format!("invalid MAC address: {}", text.trim())));
    }
    Ok(mac)
}

fn transaction_id() -> u32 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let seconds = now.as_secs() as u32;
    let nanos = now.subsec_nanos();
    seconds ^ nanos.rotate_left(13) ^ std::process::id().rotate_left(7)
}

fn dhcp_socket(interface: &str) -> io::Result<i32> {
    let fd = sys::socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP)?;
    let result = (|| {
        sys::setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &1i32.to_ne_bytes())?;
        sys::setsockopt(fd, SOL_SOCKET, SO_BROADCAST, &1i32.to_ne_bytes())?;

        // Bind the socket to one interface so DHCP traffic cannot leak onto
        // another NIC. The option value includes the trailing NUL byte.
        let mut device = interface.as_bytes().to_vec();
        device.push(0);
        sys::setsockopt(fd, SOL_SOCKET, SO_BINDTODEVICE, &device)?;

        let local = sockaddr_in(Ipv4Addr::UNSPECIFIED, DHCP_CLIENT_PORT);
        sys::bind(fd, &local)
    })();

    match result {
        Ok(()) => Ok(fd),
        Err(error) => {
            let _ = sys::close(fd);
            Err(error)
        }
    }
}

fn push_option(packet: &mut Vec<u8>, code: u8, data: &[u8]) {
    packet.push(code);
    if code == OPTION_END {
        return;
    }
    packet.push(data.len() as u8);
    packet.extend_from_slice(data);
}

fn dhcp_packet(xid: u32, mac: [u8; 6], message_type: u8, extra: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let mut packet = vec![0u8; 240];

    // BOOTP header. chaddr starts at byte 28; the magic cookie at byte 236.
    packet[0] = 1; // BOOTREQUEST
    packet[1] = 1; // Ethernet
    packet[2] = 6; // hardware address length
    packet[4..8].copy_from_slice(&xid.to_be_bytes());
    packet[10..12].copy_from_slice(&0x8000u16.to_be_bytes()); // broadcast flag
    packet[28..34].copy_from_slice(&mac);
    packet[236..240].copy_from_slice(&DHCP_MAGIC);

    push_option(&mut packet, 53, &[message_type]);
    for (code, data) in extra {
        push_option(&mut packet, *code, data);
    }
    // Subnet mask, router and DNS server.
    push_option(&mut packet, 55, &[1, 3, 6]);
    push_option(&mut packet, OPTION_END, &[]);
    packet
}

struct DhcpReply {
    message_type: u8,
    yiaddr: Ipv4Addr,
    server: Option<Ipv4Addr>,
    netmask: Option<Ipv4Addr>,
    router: Option<Ipv4Addr>,
    dns: Vec<Ipv4Addr>,
}

fn parse_reply(packet: &[u8], xid: u32) -> Option<DhcpReply> {
    if packet.len() < 244 || packet[0] != 2 {
        return None;
    }
    if u32::from_be_bytes(packet[4..8].try_into().ok()?) != xid {
        return None;
    }
    if packet[236..240] != DHCP_MAGIC[..] {
        return None;
    }

    let mut reply = DhcpReply {
        message_type: 0,
        yiaddr: ipv4_at(&packet[16..20]),
        server: None,
        netmask: None,
        router: None,
        dns: Vec::new(),
    };

    let mut index = 240;
    while index < packet.len() {
        let code = packet[index];
        index += 1;
        match code {
            OPTION_PAD => continue,
            OPTION_END => break,
            _ => {}
        }
        if index >= packet.len() {
            break;
        }
        let length = packet[index] as usize;
        index += 1;
        if index + length > packet.len() {
            break;
        }
        let data = &packet[index..index + length];
        index += length;

        match code {
            53 if !data.is_empty() => reply.message_type = data[0],
            54 if data.len() >= 4 => reply.server = Some(ipv4_at(data)),
            1 if data.len() >= 4 => reply.netmask = Some(ipv4_at(data)),
            3 if data.len() >= 4 => reply.router = Some(ipv4_at(data)),
            6 => reply
                .dns
                .extend(data.as_chunks::<4>().0.iter().map(|quad| ipv4_at(quad))),
            _ => {}
        }
    }
    Some(reply)
}

fn send_broadcast(fd: i32, packet: &[u8]) -> io::Result<()> {
    let destination = sockaddr_in(Ipv4Addr::BROADCAST, DHCP_SERVER_PORT);
    sys::sendto(fd, packet, &destination).map(|_| ())
}

fn receive_reply(
    fd: i32,
    xid: u32,
    wanted: u8,
    timeout: Duration,
) -> io::Result<Option<DhcpReply>> {
    let deadline = Instant::now() + timeout;
    let mut buffer = [0u8; 1500];
    let mut source = [0u8; 16];
    let mut source_len = source.len() as u32;

    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(None);
        }

        let wait_ms = remaining.as_millis().min(500) as i32;
        if !sys::poll_readable(fd, wait_ms)? {
            continue;
        }

        match sys::recvfrom(fd, &mut buffer, &mut source, &mut source_len) {
            Ok(length) => {
                if let Some(reply) = parse_reply(&buffer[..length], xid) {
                    if reply.message_type == wanted {
                        return Ok(Some(reply));
                    }
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => continue,
            Err(error) if error.raw_os_error() == Some(11) => continue,
            Err(error) if error.raw_os_error() == Some(4) => continue,
            Err(error) => return Err(error),
        }
    }
}

pub struct Lease {
    pub address: Ipv4Addr,
    pub netmask: Ipv4Addr,
    pub gateway: Option<Ipv4Addr>,
    pub dns: Vec<Ipv4Addr>,
}

impl Lease {
    pub fn cidr(&self) -> String {
        format!("{}/{}", self.address, prefix_len(self.netmask))
    }
}

/// Run a minimal DHCP handshake and apply the resulting lease.
pub fn dhcp_configure(interface: &str) -> io::Result<Lease> {
    if !interface_exists(interface) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("interface not found: {interface}"),
        ));
    }

    let mac = mac_address(interface)?;
    set_up(interface, true)?;
    let fd = dhcp_socket(interface)?;

    let result = (|| {
        let xid = transaction_id();
        let discover = dhcp_packet(xid, mac, DHCPDISCOVER, &[]);

        let mut offer = None;
        for _ in 0..3 {
            send_broadcast(fd, &discover)?;
            if let Some(reply) = receive_reply(fd, xid, DHCPOFFER, Duration::from_secs(2))? {
                offer = Some(reply);
                break;
            }
        }
        let offer = offer
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "no DHCP offer received"))?;
        let server = offer.server.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "DHCP offer has no server identifier",
            )
        })?;

        let request = dhcp_packet(
            xid,
            mac,
            DHCPREQUEST,
            &[
                (50, offer.yiaddr.octets().to_vec()),
                (54, server.octets().to_vec()),
            ],
        );

        let mut ack = None;
        for _ in 0..3 {
            send_broadcast(fd, &request)?;
            if let Some(reply) = receive_reply(fd, xid, DHCPACK, Duration::from_secs(2))? {
                ack = Some(reply);
                break;
            }
        }
        let ack =
            ack.ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "no DHCP ACK received"))?;

        let address = if ack.yiaddr.is_unspecified() {
            offer.yiaddr
        } else {
            ack.yiaddr
        };
        let netmask = ack
            .netmask
            .or(offer.netmask)
            .unwrap_or(Ipv4Addr::new(255, 255, 255, 0));
        let gateway = ack.router.or(offer.router);
        let dns = if ack.dns.is_empty() {
            offer.dns
        } else {
            ack.dns
        };

        set_ipv4(interface, address, netmask)?;
        if let Some(gateway) = gateway {
            apply_gateway(interface, gateway)?;
        }
        if dns.is_empty() {
            if let Some(gateway) = gateway {
                set_dns(&[gateway])?;
            }
        } else {
            set_dns(&dns)?;
        }

        Ok(Lease {
            address,
            netmask,
            gateway,
            dns,
        })
    })();

    let _ = sys::close(fd);
    result
}

/// Network configuration used at boot and by `net set`.
#[derive(Clone)]
pub struct Config {
    pub interface: String,
    pub dhcp: bool,
    pub address: Ipv4Addr,
    pub netmask: Ipv4Addr,
    pub gateway: Option<Ipv4Addr>,
    pub dns: Vec<Ipv4Addr>,
}

impl Default for Config {
    fn default() -> Self {
        // QEMU user-mode networking (slirp) uses this fixed range.
        Config {
            interface: "eth0".to_string(),
            dhcp: false,
            address: Ipv4Addr::new(10, 0, 2, 15),
            netmask: Ipv4Addr::new(255, 255, 255, 0),
            gateway: Some(Ipv4Addr::new(10, 0, 2, 2)),
            dns: vec![Ipv4Addr::new(10, 0, 2, 3)],
        }
    }
}

impl Config {
    /// Load `/etc/prtw/network`, falling back to the built-in QEMU defaults.
    pub fn load() -> Config {
        let mut config = Config::default();
        let Ok(text) = fs::read_to_string(CONFIG_PATH) else {
            return config;
        };

        let mut dns = Vec::new();
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let value = value.trim();

            match key {
                "interface" if !value.is_empty() => config.interface = value.to_string(),
                "dhcp" => {
                    config.dhcp = matches!(
                        value.to_ascii_lowercase().as_str(),
                        "1" | "yes" | "true" | "on"
                    )
                }
                "address" => {
                    if let Some((address, prefix)) = parse_cidr(value) {
                        config.address = address;
                        if let Some(prefix) = prefix {
                            config.netmask = netmask_from_prefix(prefix).unwrap();
                        }
                    }
                }
                "netmask" => {
                    if let Ok(netmask) = value.parse() {
                        config.netmask = netmask;
                    }
                }
                "gateway" => {
                    if let Ok(gateway) = value.parse() {
                        config.gateway = Some(gateway);
                    }
                }
                "dns" => {
                    for item in value.split([',', ' ']) {
                        if let Ok(server) = item.parse() {
                            dns.push(server);
                        }
                    }
                }
                _ => {}
            }
        }
        if !dns.is_empty() {
            config.dns = dns;
        }
        config
    }

    pub fn save(&self) -> io::Result<()> {
        if let Some(parent) = Path::new(CONFIG_PATH).parent() {
            fs::create_dir_all(parent)?;
        }

        let mut text = String::from("# PRTW network configuration\n");
        text.push_str(&format!("interface={}\n", self.interface));
        if self.dhcp {
            text.push_str("dhcp=1\n");
        }
        text.push_str(&format!("address={}\n", self.address));
        text.push_str(&format!("netmask={}\n", self.netmask));
        if let Some(gateway) = self.gateway {
            text.push_str(&format!("gateway={gateway}\n"));
        }
        for server in &self.dns {
            text.push_str(&format!("dns={server}\n"));
        }
        fs::write(CONFIG_PATH, text)
    }

    pub fn apply(&self) -> io::Result<()> {
        if !interface_exists(&self.interface) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("interface not found: {}", self.interface),
            ));
        }

        if self.dhcp {
            dhcp_configure(&self.interface)?;
            return Ok(());
        }

        set_ipv4(&self.interface, self.address, self.netmask)?;

        if let Some(gateway) = self.gateway {
            if !gateway.is_unspecified() {
                apply_gateway(&self.interface, gateway)?;
            }
        }

        if !self.dns.is_empty() {
            set_dns(&self.dns)?;
        }
        Ok(())
    }

    pub fn summary(&self) -> String {
        if self.dhcp {
            let lease = list_interfaces()
                .ok()
                .and_then(|interfaces| {
                    interfaces
                        .into_iter()
                        .find(|interface| interface.name == self.interface)
                })
                .map(|interface| interface.cidr())
                .unwrap_or_else(|| "dhcp".to_string());
            return format!("{} {} (dhcp)", self.interface, lease);
        }

        let gateway = self
            .gateway
            .map(|gateway| gateway.to_string())
            .unwrap_or_else(|| "none".to_string());
        format!(
            "{} {}/{} via {}",
            self.interface,
            self.address,
            prefix_len(self.netmask),
            gateway
        )
    }
}
