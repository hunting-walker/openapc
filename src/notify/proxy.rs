use std::io::{self, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use reqwest::blocking::Client;

use crate::config::{is_direct_proxy, parse_socks5_proxy_url, ParsedSocks5Proxy};
use crate::{app_error, AppResult};

use super::read_secret_file;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum EffectiveNotifyProxy {
    Default,
    Direct,
    Socks5(ParsedSocks5Proxy),
}

pub(super) fn resolve_effective_proxy(
    channel_name: &str,
    channel_proxy: Option<&str>,
    channel_proxy_file: Option<&Path>,
    global_proxy: Option<&str>,
    global_proxy_file: Option<&Path>,
) -> AppResult<EffectiveNotifyProxy> {
    if let Some(path) = channel_proxy_file {
        let raw = read_secret_file(path)?;
        return parse_channel_proxy_value(&format!("channel {channel_name} proxy_file"), &raw);
    }

    if let Some(raw) = channel_proxy {
        return parse_channel_proxy_value(&format!("channel {channel_name} proxy"), raw);
    }

    if let Some(path) = global_proxy_file {
        let raw = read_secret_file(path)?;
        return parse_global_proxy_value("notify.proxy_file", &raw);
    }

    if let Some(raw) = global_proxy {
        return parse_global_proxy_value("notify.proxy", raw);
    }

    Ok(EffectiveNotifyProxy::Default)
}

fn parse_channel_proxy_value(field: &str, raw: &str) -> AppResult<EffectiveNotifyProxy> {
    if is_direct_proxy(raw) {
        return Ok(EffectiveNotifyProxy::Direct);
    }
    parse_socks5_proxy_url(field, raw).map(EffectiveNotifyProxy::Socks5)
}

fn parse_global_proxy_value(field: &str, raw: &str) -> AppResult<EffectiveNotifyProxy> {
    if is_direct_proxy(raw) {
        return Err(app_error(format!(
            "{field} cannot be \"direct\"; omit proxy to connect directly"
        )));
    }
    parse_socks5_proxy_url(field, raw).map(EffectiveNotifyProxy::Socks5)
}

pub(super) fn sanitize_proxy_error(message: &str, proxy: &EffectiveNotifyProxy) -> String {
    let EffectiveNotifyProxy::Socks5(socks) = proxy else {
        return message.to_string();
    };
    let mut sanitized = message.replace(&socks.raw_url, &socks.masked);
    if let Some((user, pass)) = &socks.auth {
        sanitized = sanitized.replace(&format!("{user}:{pass}@"), "***@");
        if let Ok(parsed) = reqwest::Url::parse(&socks.raw_url) {
            let encoded_user = parsed.username();
            if let Some(encoded_pass) = parsed.password() {
                sanitized = sanitized.replace(&format!("{encoded_user}:{encoded_pass}@"), "***@");
                if encoded_pass.len() >= 4 {
                    sanitized = sanitized.replace(encoded_pass, "***");
                }
            }
        }
        if pass.len() >= 4 {
            sanitized = sanitized.replace(pass, "***");
        }
    }
    sanitized
}

pub(super) fn build_http_client(
    timeout: Duration,
    proxy: &EffectiveNotifyProxy,
    context: &str,
) -> AppResult<Client> {
    let builder = Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none());
    let builder = match proxy {
        EffectiveNotifyProxy::Default => builder,
        EffectiveNotifyProxy::Direct => builder.no_proxy(),
        EffectiveNotifyProxy::Socks5(socks) => {
            let reqwest_proxy = reqwest::Proxy::all(&socks.raw_url).map_err(|err| {
                let sanitized = sanitize_proxy_error(&err.to_string(), proxy);
                app_error(format!(
                    "invalid {context} SOCKS5 proxy {}: {sanitized}",
                    socks.masked
                ))
            })?;
            builder.proxy(reqwest_proxy)
        }
    };

    builder.build().map_err(|err| {
        let sanitized = sanitize_proxy_error(&err.to_string(), proxy);
        app_error(format!(
            "failed to create {context} HTTP client: {sanitized}"
        ))
    })
}

pub(super) fn connect_socks5_tcp(
    proxy: &ParsedSocks5Proxy,
    target_host: &str,
    target_port: u16,
    timeout: Duration,
) -> AppResult<TcpStream> {
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| app_error("SOCKS5 timeout is too large"))?;
    let proxy_addrs = (proxy.host.as_str(), proxy.port)
        .to_socket_addrs()
        .map_err(|err| {
            app_error(format!(
                "failed to resolve SOCKS5 proxy {}: {err}",
                proxy.masked
            ))
        })?
        .collect::<Vec<_>>();

    if proxy_addrs.is_empty() {
        return Err(app_error(format!(
            "SOCKS5 proxy {} resolved to no addresses",
            proxy.masked
        )));
    }

    let mut stream = None;
    let mut last_err = None;
    for addr in proxy_addrs {
        let remaining = remaining_timeout(deadline)?;
        match TcpStream::connect_timeout(&addr, remaining) {
            Ok(connected) => {
                stream = Some(connected);
                break;
            }
            Err(err) => last_err = Some(err),
        }
    }

    let mut stream = stream.ok_or_else(|| {
        let err_detail = last_err
            .map(|err| err.to_string())
            .unwrap_or_else(|| "connection failed".to_string());
        app_error(format!(
            "failed to connect to SOCKS5 proxy {}: {err_detail}",
            proxy.masked
        ))
    })?;

    stream.set_nodelay(true).map_err(|err| {
        app_error(format!(
            "failed to configure SOCKS5 socket {}: {err}",
            proxy.masked
        ))
    })?;
    apply_stream_timeouts(&stream, remaining_timeout(deadline)?)?;

    let expected_method = if proxy.auth.is_some() { 0x02u8 } else { 0x00u8 };
    stream
        .write_all(&[0x05, 0x01, expected_method])
        .map_err(|err| app_error(format!("SOCKS5 greeting write failed: {err}")))?;
    let mut neg_res = [0u8; 2];
    stream
        .read_exact(&mut neg_res)
        .map_err(|err| app_error(format!("SOCKS5 greeting read failed: {err}")))?;
    if neg_res[0] != 0x05 {
        return Err(app_error(format!(
            "SOCKS5 proxy {} returned invalid protocol version {}",
            proxy.masked, neg_res[0]
        )));
    }
    if neg_res[1] == 0xff {
        return Err(app_error(format!(
            "SOCKS5 proxy {} rejected the offered authentication method",
            proxy.masked
        )));
    }
    if neg_res[1] != expected_method {
        return Err(app_error(format!(
            "SOCKS5 proxy {} selected unexpected authentication method {}",
            proxy.masked, neg_res[1]
        )));
    }

    if let Some((username, password)) = &proxy.auth {
        apply_stream_timeouts(&stream, remaining_timeout(deadline)?)?;
        let user_bytes = username.as_bytes();
        let pass_bytes = password.as_bytes();
        if user_bytes.len() > 255 || pass_bytes.len() > 255 {
            return Err(app_error(
                "SOCKS5 username and password must each be at most 255 bytes",
            ));
        }
        let mut auth_req = Vec::with_capacity(3 + user_bytes.len() + pass_bytes.len());
        auth_req.push(0x01);
        auth_req.push(user_bytes.len() as u8);
        auth_req.extend_from_slice(user_bytes);
        auth_req.push(pass_bytes.len() as u8);
        auth_req.extend_from_slice(pass_bytes);

        stream
            .write_all(&auth_req)
            .map_err(|err| app_error(format!("SOCKS5 authentication write failed: {err}")))?;
        let mut auth_res = [0u8; 2];
        stream
            .read_exact(&mut auth_res)
            .map_err(|err| app_error(format!("SOCKS5 authentication read failed: {err}")))?;
        if auth_res[0] != 0x01 || auth_res[1] != 0x00 {
            return Err(app_error(format!(
                "SOCKS5 proxy {} authentication failed",
                proxy.masked
            )));
        }
    }

    apply_stream_timeouts(&stream, remaining_timeout(deadline)?)?;
    let clean_host = target_host
        .trim()
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(target_host.trim());
    if clean_host.is_empty() {
        return Err(app_error("SOCKS5 target host cannot be empty"));
    }

    let mut connect_req = Vec::with_capacity(7 + clean_host.len());
    connect_req.extend_from_slice(&[0x05, 0x01, 0x00]);
    if let Ok(ip) = clean_host.parse::<IpAddr>() {
        append_ip_addr(&mut connect_req, ip);
    } else if proxy.remote_dns {
        if clean_host.len() > 255 {
            return Err(app_error(
                "SOCKS5 target hostname exceeds 255-byte protocol limit",
            ));
        }
        connect_req.push(0x03);
        connect_req.push(clean_host.len() as u8);
        connect_req.extend_from_slice(clean_host.as_bytes());
    } else {
        let resolved = (clean_host, target_port)
            .to_socket_addrs()
            .map_err(|err| {
                app_error(format!(
                    "failed to resolve target host {clean_host} for SOCKS5 proxy: {err}"
                ))
            })?
            .next()
            .ok_or_else(|| {
                app_error(format!(
                    "target host {clean_host} resolved to no addresses for SOCKS5 proxy"
                ))
            })?;
        append_ip_addr(&mut connect_req, resolved.ip());
    }
    connect_req.extend_from_slice(&target_port.to_be_bytes());

    stream
        .write_all(&connect_req)
        .map_err(|err| app_error(format!("SOCKS5 connect request write failed: {err}")))?;

    let mut reply_head = [0u8; 4];
    stream
        .read_exact(&mut reply_head)
        .map_err(|err| app_error(format!("SOCKS5 connect reply read failed: {err}")))?;
    if reply_head[0] != 0x05 {
        return Err(app_error(format!(
            "SOCKS5 proxy {} returned invalid connect reply version {}",
            proxy.masked, reply_head[0]
        )));
    }
    if reply_head[1] != 0x00 {
        return Err(app_error(format!(
            "SOCKS5 proxy {} connect failed: {}",
            proxy.masked,
            socks5_reply_reason(reply_head[1])
        )));
    }

    match reply_head[3] {
        0x01 => {
            let mut rest = [0u8; 6];
            stream
                .read_exact(&mut rest)
                .map_err(|err| app_error(format!("SOCKS5 bind address read failed: {err}")))?;
        }
        0x04 => {
            let mut rest = [0u8; 18];
            stream
                .read_exact(&mut rest)
                .map_err(|err| app_error(format!("SOCKS5 bind address read failed: {err}")))?;
        }
        0x03 => {
            let mut len_buf = [0u8; 1];
            stream.read_exact(&mut len_buf).map_err(|err| {
                app_error(format!("SOCKS5 bind domain length read failed: {err}"))
            })?;
            let mut rest = vec![0u8; len_buf[0] as usize + 2];
            stream
                .read_exact(&mut rest)
                .map_err(|err| app_error(format!("SOCKS5 bind domain read failed: {err}")))?;
        }
        other => {
            return Err(app_error(format!(
                "SOCKS5 proxy {} returned unsupported bind address type {other}",
                proxy.masked
            )));
        }
    }

    Ok(stream)
}

fn append_ip_addr(buf: &mut Vec<u8>, ip: IpAddr) {
    match ip {
        IpAddr::V4(v4) => {
            buf.push(0x01);
            buf.extend_from_slice(&v4.octets());
        }
        IpAddr::V6(v6) => {
            buf.push(0x04);
            buf.extend_from_slice(&v6.octets());
        }
    }
}

fn remaining_timeout(deadline: Instant) -> AppResult<Duration> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        Err(app_error("SOCKS5 proxy connection timed out"))
    } else {
        Ok(remaining)
    }
}

fn apply_stream_timeouts(stream: &TcpStream, timeout: Duration) -> AppResult<()> {
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|err| app_error(format!("failed to set SOCKS5 read timeout: {err}")))?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|err| app_error(format!("failed to set SOCKS5 write timeout: {err}")))?;
    Ok(())
}

fn socks5_reply_reason(code: u8) -> &'static str {
    match code {
        0x01 => "general SOCKS server failure",
        0x02 => "connection not allowed by ruleset",
        0x03 => "network unreachable",
        0x04 => "host unreachable",
        0x05 => "connection refused",
        0x06 => "TTL expired",
        0x07 => "command not supported",
        0x08 => "address type not supported",
        _ => "unknown SOCKS5 error",
    }
}

pub(super) struct Socks5LoopbackBridge {
    local_addr: SocketAddr,
    upstream_killer: TcpStream,
    cancelled: Arc<AtomicBool>,
    accepted: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Socks5LoopbackBridge {
    pub(super) fn start(upstream: TcpStream, io_timeout: Duration) -> AppResult<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .map_err(|err| app_error(format!("failed to bind SOCKS5 loopback bridge: {err}")))?;
        let local_addr = listener.local_addr().map_err(|err| {
            app_error(format!("failed to read SOCKS5 loopback bridge addr: {err}"))
        })?;
        let upstream_killer = upstream
            .try_clone()
            .map_err(|err| app_error(format!("failed to clone SOCKS5 upstream stream: {err}")))?;
        let cancelled = Arc::new(AtomicBool::new(false));
        let accepted = Arc::new(AtomicBool::new(false));
        let cancelled_clone = Arc::clone(&cancelled);
        let accepted_clone = Arc::clone(&accepted);

        let thread = thread::Builder::new()
            .name("openapc-smtp-socks5".to_string())
            .spawn(move || {
                let accept_result = listener.accept();
                drop(listener);
                let Ok((client_stream, _)) = accept_result else {
                    let _ = upstream.shutdown(Shutdown::Both);
                    return;
                };
                accepted_clone.store(true, Ordering::SeqCst);
                if cancelled_clone.load(Ordering::SeqCst) {
                    let _ = client_stream.shutdown(Shutdown::Both);
                    let _ = upstream.shutdown(Shutdown::Both);
                    return;
                }

                let _ = client_stream.set_nodelay(true);
                let _ = upstream.set_nodelay(true);
                let _ = client_stream.set_read_timeout(Some(io_timeout));
                let _ = client_stream.set_write_timeout(Some(io_timeout));
                let _ = upstream.set_read_timeout(Some(io_timeout));
                let _ = upstream.set_write_timeout(Some(io_timeout));

                let (Ok(mut client_reader), Ok(mut upstream_reader)) =
                    (client_stream.try_clone(), upstream.try_clone())
                else {
                    let _ = client_stream.shutdown(Shutdown::Both);
                    let _ = upstream.shutdown(Shutdown::Both);
                    return;
                };

                let mut client_writer = client_stream;
                let mut upstream_writer = upstream;

                thread::scope(|scope| {
                    let c2u = scope.spawn(|| {
                        let _ = io::copy(&mut client_reader, &mut upstream_writer);
                        let _ = upstream_writer.shutdown(Shutdown::Write);
                    });
                    let _ = io::copy(&mut upstream_reader, &mut client_writer);
                    let _ = client_writer.shutdown(Shutdown::Write);
                    let _ = c2u.join();
                });

                let _ = client_reader.shutdown(Shutdown::Both);
                let _ = upstream_reader.shutdown(Shutdown::Both);
            })
            .map_err(|err| app_error(format!("failed to spawn SOCKS5 loopback bridge: {err}")))?;

        Ok(Self {
            local_addr,
            upstream_killer,
            cancelled,
            accepted,
            thread: Some(thread),
        })
    }

    pub(super) fn port(&self) -> u16 {
        self.local_addr.port()
    }
}

impl Drop for Socks5LoopbackBridge {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if !self.accepted.load(Ordering::SeqCst) {
            let _ = TcpStream::connect_timeout(&self.local_addr, Duration::from_millis(100));
        }
        let _ = self.upstream_killer.shutdown(Shutdown::Both);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
pub(super) mod test_socks5 {
    use std::io::{self, Read, Write};
    use std::net::{Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct RecordedConnect {
        pub atyp: u8,
        pub host: String,
        pub port: u16,
    }

    pub struct MockSocks5Server {
        pub addr: SocketAddr,
        pub connects: Arc<Mutex<Vec<RecordedConnect>>>,
        stop: Arc<AtomicBool>,
        handle: Option<JoinHandle<()>>,
    }

    impl MockSocks5Server {
        pub fn start(
            expected_auth: Option<(&str, &str)>,
            forward_override: Option<SocketAddr>,
            max_connections: usize,
        ) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock socks5 server");
            let addr = listener.local_addr().expect("mock socks5 addr");
            let expected_auth = expected_auth.map(|(u, p)| (u.to_string(), p.to_string()));
            let connects = Arc::new(Mutex::new(Vec::new()));
            let connects_clone = Arc::clone(&connects);
            let stop = Arc::new(AtomicBool::new(false));
            let stop_clone = Arc::clone(&stop);

            let handle = thread::spawn(move || {
                let mut handlers = Vec::new();
                for _ in 0..max_connections {
                    if stop_clone.load(Ordering::SeqCst) {
                        break;
                    }
                    let Ok((mut client, _)) = listener.accept() else {
                        break;
                    };
                    if stop_clone.load(Ordering::SeqCst) {
                        break;
                    }
                    let auth = expected_auth.clone();
                    let recorded = Arc::clone(&connects_clone);
                    handlers.push(thread::spawn(move || {
                        let _ = client.set_read_timeout(Some(Duration::from_secs(5)));
                        let _ = client.set_write_timeout(Some(Duration::from_secs(5)));
                        handle_socks5_client(
                            &mut client,
                            auth.as_ref(),
                            forward_override,
                            &recorded,
                        );
                    }));
                }
                for handler in handlers {
                    let _ = handler.join();
                }
            });

            Self {
                addr,
                connects,
                stop,
                handle: Some(handle),
            }
        }

        pub fn join(mut self) {
            if let Some(handle) = self.handle.take() {
                handle.join().expect("join mock socks5 server");
            }
        }
    }

    impl Drop for MockSocks5Server {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(100));
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn handle_socks5_client(
        client: &mut TcpStream,
        expected_auth: Option<&(String, String)>,
        forward_override: Option<SocketAddr>,
        recorded: &Arc<Mutex<Vec<RecordedConnect>>>,
    ) {
        let mut head = [0u8; 2];
        if client.read_exact(&mut head).is_err() || head[0] != 0x05 {
            return;
        }
        let mut methods = vec![0u8; head[1] as usize];
        if client.read_exact(&mut methods).is_err() {
            return;
        }

        let required_method = if expected_auth.is_some() { 0x02 } else { 0x00 };
        if !methods.contains(&required_method) {
            let _ = client.write_all(&[0x05, 0xff]);
            return;
        }
        if client.write_all(&[0x05, required_method]).is_err() {
            return;
        }

        if let Some((expected_user, expected_pass)) = expected_auth {
            let mut auth_head = [0u8; 2];
            if client.read_exact(&mut auth_head).is_err() || auth_head[0] != 0x01 {
                return;
            }
            let mut user_buf = vec![0u8; auth_head[1] as usize];
            if client.read_exact(&mut user_buf).is_err() {
                return;
            }
            let mut plen_buf = [0u8; 1];
            if client.read_exact(&mut plen_buf).is_err() {
                return;
            }
            let mut pass_buf = vec![0u8; plen_buf[0] as usize];
            if client.read_exact(&mut pass_buf).is_err() {
                return;
            }
            let user_ok = user_buf == expected_user.as_bytes();
            let pass_ok = pass_buf == expected_pass.as_bytes();
            if !user_ok || !pass_ok {
                let _ = client.write_all(&[0x01, 0x01]);
                return;
            }
            if client.write_all(&[0x01, 0x00]).is_err() {
                return;
            }
        }

        let mut req_head = [0u8; 4];
        if client.read_exact(&mut req_head).is_err() || req_head[0] != 0x05 || req_head[1] != 0x01 {
            return;
        }
        let atyp = req_head[3];
        let host = match atyp {
            0x01 => {
                let mut ip = [0u8; 4];
                if client.read_exact(&mut ip).is_err() {
                    return;
                }
                Ipv4Addr::from(ip).to_string()
            }
            0x03 => {
                let mut len = [0u8; 1];
                if client.read_exact(&mut len).is_err() {
                    return;
                }
                let mut domain = vec![0u8; len[0] as usize];
                if client.read_exact(&mut domain).is_err() {
                    return;
                }
                String::from_utf8_lossy(&domain).into_owned()
            }
            0x04 => {
                let mut ip = [0u8; 16];
                if client.read_exact(&mut ip).is_err() {
                    return;
                }
                Ipv6Addr::from(ip).to_string()
            }
            _ => {
                let _ = client.write_all(&[0x05, 0x08, 0x00, 0x01, 0, 0, 0, 0, 0, 0]);
                return;
            }
        };
        let mut port_buf = [0u8; 2];
        if client.read_exact(&mut port_buf).is_err() {
            return;
        }
        let port = u16::from_be_bytes(port_buf);

        recorded.lock().unwrap().push(RecordedConnect {
            atyp,
            host: host.clone(),
            port,
        });

        let upstream = match forward_override {
            Some(target) => TcpStream::connect_timeout(&target, Duration::from_secs(3)),
            None => TcpStream::connect((host.as_str(), port)),
        };

        let Ok(upstream) = upstream else {
            let _ = client.write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0]);
            return;
        };

        let _ = upstream.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = upstream.set_write_timeout(Some(Duration::from_secs(5)));
        let _ = upstream.set_nodelay(true);
        let _ = client.set_nodelay(true);

        if client
            .write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0])
            .is_err()
        {
            return;
        }

        let (Ok(mut client_reader), Ok(mut upstream_reader)) =
            (client.try_clone(), upstream.try_clone())
        else {
            return;
        };
        let mut client_writer = match client.try_clone() {
            Ok(writer) => writer,
            Err(_) => return,
        };
        let mut upstream_writer = upstream;

        thread::scope(|scope| {
            let c2u = scope.spawn(|| {
                let _ = io::copy(&mut client_reader, &mut upstream_writer);
                let _ = upstream_writer.shutdown(Shutdown::Write);
            });
            let _ = io::copy(&mut upstream_reader, &mut client_writer);
            let _ = client_writer.shutdown(Shutdown::Write);
            let _ = c2u.join();
        });
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::test_socks5::MockSocks5Server;
    use super::*;

    #[test]
    fn resolves_effective_proxy_with_expected_precedence_and_direct_override() {
        let dir = std::env::temp_dir().join(format!("openapc-proxy-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        let global_file = dir.join("global.proxy");
        let channel_file = dir.join("channel.proxy");
        fs::write(&global_file, "socks5://global-file:1080\n").expect("write global file");
        fs::write(&channel_file, "direct\n").expect("write channel file");

        let default_proxy = resolve_effective_proxy("c1", None, None, None, None).unwrap();
        assert_eq!(default_proxy, EffectiveNotifyProxy::Default);

        let global_inline =
            resolve_effective_proxy("c1", None, None, Some("socks5h://user:pw@127.0.0.1"), None)
                .unwrap();
        let EffectiveNotifyProxy::Socks5(parsed_global) = global_inline else {
            panic!("expected socks5");
        };
        assert_eq!(parsed_global.port, 1080);
        assert!(parsed_global.remote_dns);
        assert_eq!(
            parsed_global.auth,
            Some(("user".to_string(), "pw".to_string()))
        );
        assert_eq!(parsed_global.masked, "socks5h://***@127.0.0.1:1080");

        let global_from_file = resolve_effective_proxy(
            "c1",
            None,
            None,
            Some("socks5://ignored:1080"),
            Some(&global_file),
        )
        .unwrap();
        let EffectiveNotifyProxy::Socks5(parsed_file) = global_from_file else {
            panic!("expected socks5");
        };
        assert_eq!(parsed_file.host, "global-file");

        let channel_direct = resolve_effective_proxy(
            "c1",
            Some("direct"),
            None,
            Some("socks5://ignored:1080"),
            Some(&global_file),
        )
        .unwrap();
        assert_eq!(channel_direct, EffectiveNotifyProxy::Direct);

        let channel_file_direct = resolve_effective_proxy(
            "c1",
            Some("socks5://ignored:1080"),
            Some(&channel_file),
            Some("socks5://ignored2:1080"),
            Some(&global_file),
        )
        .unwrap();
        assert_eq!(channel_file_direct, EffectiveNotifyProxy::Direct);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn connect_socks5_tcp_supports_auth_remote_dns_and_local_dns_without_leaking_secrets() {
        let echo_listener = TcpListener::bind("127.0.0.1:0").expect("bind echo server");
        let echo_addr = echo_listener.local_addr().expect("echo addr");
        let echo_handle = thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = echo_listener.accept().expect("accept echo");
                let mut buf = [0u8; 4];
                stream.read_exact(&mut buf).expect("read ping");
                assert_eq!(&buf, b"ping");
                stream.write_all(b"pong").expect("write pong");
            }
        });

        let socks_server =
            MockSocks5Server::start(Some(("alice", "s3cr3t-pass")), Some(echo_addr), 3);

        let remote_dns_proxy = parse_socks5_proxy_url(
            "proxy",
            &format!("socks5h://alice:s3cr3t-pass@{}", socks_server.addr),
        )
        .expect("parse remote dns proxy");
        let mut s1 = connect_socks5_tcp(
            &remote_dns_proxy,
            "smtp.example.test",
            465,
            Duration::from_secs(3),
        )
        .expect("connect via socks5h");
        s1.write_all(b"ping").unwrap();
        let mut pong = [0u8; 4];
        s1.read_exact(&mut pong).unwrap();
        assert_eq!(&pong, b"pong");
        drop(s1);

        let local_dns_proxy = parse_socks5_proxy_url(
            "proxy",
            &format!("socks5://alice:s3cr3t-pass@{}", socks_server.addr),
        )
        .expect("parse local dns proxy");
        let mut s2 = connect_socks5_tcp(
            &local_dns_proxy,
            "localhost",
            echo_addr.port(),
            Duration::from_secs(3),
        )
        .expect("connect via socks5");
        s2.write_all(b"ping").unwrap();
        s2.read_exact(&mut pong).unwrap();
        assert_eq!(&pong, b"pong");
        drop(s2);

        let bad_auth_proxy = parse_socks5_proxy_url(
            "proxy",
            &format!("socks5h://alice:wrong-secret-xyz@{}", socks_server.addr),
        )
        .expect("parse bad auth proxy");
        let err = connect_socks5_tcp(
            &bad_auth_proxy,
            "smtp.example.test",
            465,
            Duration::from_secs(3),
        )
        .unwrap_err();
        let err_text = err.to_string();
        assert!(err_text.contains("authentication failed"));
        assert!(!err_text.contains("wrong-secret-xyz"));
        assert!(!err_text.contains("alice:"));

        let recorded = socks_server.connects.lock().unwrap().clone();
        assert_eq!(recorded.len(), 2);
        assert_eq!(recorded[0].atyp, 0x03);
        assert_eq!(recorded[0].host, "smtp.example.test");
        assert_eq!(recorded[0].port, 465);
        assert_ne!(recorded[1].atyp, 0x03);
        assert_eq!(recorded[1].port, echo_addr.port());

        socks_server.join();
        echo_handle.join().expect("join echo server");
    }

    #[test]
    fn parses_ipv6_and_percent_encoded_credentials_and_masks_urls() {
        let ipv6 = parse_socks5_proxy_url("proxy", "socks5h://u%401:p%3A2@[::1]")
            .expect("parse ipv6 proxy");
        assert_eq!(ipv6.host, "::1");
        assert_eq!(ipv6.port, 1080);
        assert!(ipv6.remote_dns);
        assert_eq!(ipv6.auth, Some(("u@1".to_string(), "p:2".to_string())));
        assert_eq!(ipv6.masked, "socks5h://***@[::1]:1080");

        let unauth = parse_socks5_proxy_url("proxy", "socks5://proxy.local:1081")
            .expect("parse unauth proxy");
        assert_eq!(unauth.host, "proxy.local");
        assert_eq!(unauth.port, 1081);
        assert!(!unauth.remote_dns);
        assert_eq!(unauth.auth, None);
        assert_eq!(unauth.masked, "socks5://proxy.local:1081");
    }
}
