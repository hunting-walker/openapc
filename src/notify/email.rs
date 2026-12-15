use std::time::{Duration, Instant};

use lettre::message::header::ContentType;
use lettre::message::Mailbox;
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::{Message, SmtpTransport, Transport};

use crate::config::{validate_non_metadata_host, EmailNotifyConfig, EmailSecurity};
use crate::{app_error, AppResult};

use super::proxy::{self, EffectiveNotifyProxy};
use super::{read_secret_file, NotificationPayload};

pub(super) fn send_email(
    config: &EmailNotifyConfig,
    payload: &NotificationPayload,
    timeout: Duration,
    proxy: &EffectiveNotifyProxy,
) -> AppResult<()> {
    validate_non_metadata_host("email.host", &config.host)?;
    let message = build_email_message(config, payload)?;
    let password = resolve_password(config)?;

    if let EffectiveNotifyProxy::Socks5(socks) = proxy {
        let tls = match config.security {
            EmailSecurity::StartTls => {
                Tls::Required(TlsParameters::new(config.host.clone()).map_err(|err| {
                    app_error(format!("invalid SMTP host {}: {err}", config.host))
                })?)
            }
            EmailSecurity::Tls => {
                Tls::Wrapper(TlsParameters::new(config.host.clone()).map_err(|err| {
                    app_error(format!("invalid SMTP host {}: {err}", config.host))
                })?)
            }
            EmailSecurity::None => Tls::None,
        };

        let started = Instant::now();
        let upstream =
            proxy::connect_socks5_tcp(socks, &config.host, config.effective_port(), timeout)?;
        let remaining = timeout
            .saturating_sub(started.elapsed())
            .max(Duration::from_millis(100));
        let bridge = proxy::Socks5LoopbackBridge::start(upstream, remaining)?;

        let mut builder = SmtpTransport::builder_dangerous("127.0.0.1")
            .port(bridge.port())
            .tls(tls)
            .timeout(Some(remaining));

        if let Some(username) = &config.username {
            builder = builder.credentials(Credentials::new(
                username.clone(),
                password.clone().unwrap_or_default(),
            ));
        }

        let transport = builder.build();
        let send_result = transport.send(&message);
        drop(transport);
        drop(bridge);

        send_result.map_err(|err| {
            let mut sanitized = proxy::sanitize_proxy_error(&err.to_string(), proxy);
            if let Some(secret) = password.as_deref().filter(|value| value.len() >= 4) {
                sanitized = sanitized.replace(secret, "***");
            }
            app_error(format!("SMTP send failed: {sanitized}"))
        })?;
        return Ok(());
    }

    let mut builder = match config.security {
        EmailSecurity::StartTls => SmtpTransport::starttls_relay(&config.host)
            .map_err(|err| app_error(format!("invalid SMTP host {}: {err}", config.host)))?,
        EmailSecurity::Tls => SmtpTransport::relay(&config.host)
            .map_err(|err| app_error(format!("invalid SMTP host {}: {err}", config.host)))?,
        EmailSecurity::None => SmtpTransport::builder_dangerous(&config.host),
    };

    builder = builder.port(config.effective_port()).timeout(Some(timeout));

    if let Some(username) = &config.username {
        builder = builder.credentials(Credentials::new(
            username.clone(),
            password.clone().unwrap_or_default(),
        ));
    }

    let transport = builder.build();
    transport.send(&message).map_err(|err| {
        let mut sanitized = err.to_string();
        if let Some(secret) = password.as_deref().filter(|value| value.len() >= 4) {
            sanitized = sanitized.replace(secret, "***");
        }
        app_error(format!("SMTP send failed: {sanitized}"))
    })?;
    Ok(())
}

fn build_email_message(
    config: &EmailNotifyConfig,
    payload: &NotificationPayload,
) -> AppResult<Message> {
    let from = config.from.parse::<Mailbox>().map_err(|err| {
        app_error(format!(
            "invalid email from address {:?} on channel {}: {err}",
            config.from, config.name
        ))
    })?;

    let subject = match &config.subject_prefix {
        Some(prefix) => format!("{prefix} {}", payload.short_title),
        None => payload.title.clone(),
    };

    let mut builder = Message::builder()
        .from(from)
        .subject(subject)
        .header(ContentType::TEXT_PLAIN);

    for recipient in &config.to {
        let mailbox = recipient.parse::<Mailbox>().map_err(|err| {
            app_error(format!(
                "invalid email recipient {:?} on channel {}: {err}",
                recipient, config.name
            ))
        })?;
        builder = builder.to(mailbox);
    }

    builder
        .body(payload.summary())
        .map_err(|err| app_error(format!("failed to build email message: {err}")))
}

fn resolve_password(config: &EmailNotifyConfig) -> AppResult<Option<String>> {
    if let Some(path) = &config.password_file {
        Ok(Some(read_secret_file(path)?))
    } else {
        Ok(config.password.clone())
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;

    use crate::events::{Event, EventKind};
    use crate::ups::{LineState, UpsSnapshot};

    use super::*;

    fn sample_email_config(port: u16) -> EmailNotifyConfig {
        EmailNotifyConfig {
            name: "ops".to_string(),
            enabled: true,
            host: "127.0.0.1".to_string(),
            port: Some(port),
            security: EmailSecurity::None,
            username: None,
            password: None,
            password_file: None,
            from: "OpenAPC <alerts@example.com>".to_string(),
            to: vec![
                "admin@example.com".to_string(),
                "ops@example.com".to_string(),
            ],
            subject_prefix: Some("[UPS]".to_string()),
            proxy: None,
            proxy_file: None,
            events: vec![EventKind::OnBattery],
            timeout_secs: Some(5),
            cooldown_secs: Some(0),
        }
    }

    #[test]
    fn builds_and_delivers_email_against_local_smtp_server() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock smtp server");
        let port = listener.local_addr().expect("mock smtp addr").port();
        let (tx, rx) = mpsc::channel();

        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept smtp connection");
            let mut writer = stream.try_clone().expect("clone smtp stream");
            let mut reader = BufReader::new(stream);
            writer
                .write_all(b"220 localhost ESMTP OpenAPC-Mock\r\n")
                .expect("write greeting");

            let mut captured = String::new();
            let mut in_data = false;
            let mut line = String::new();
            loop {
                line.clear();
                if reader.read_line(&mut line).expect("read smtp line") == 0 {
                    break;
                }
                if in_data {
                    if line == ".\r\n" {
                        in_data = false;
                        writer.write_all(b"250 OK queued\r\n").expect("ack data");
                    } else {
                        captured.push_str(&line);
                    }
                    continue;
                }

                let upper = line.to_ascii_uppercase();
                if upper.starts_with("EHLO") || upper.starts_with("HELO") {
                    writer
                        .write_all(b"250-localhost\r\n250 SIZE 1048576\r\n")
                        .expect("ack ehlo");
                } else if upper.starts_with("MAIL FROM") || upper.starts_with("RCPT TO") {
                    writer.write_all(b"250 OK\r\n").expect("ack envelope");
                } else if upper.starts_with("DATA") {
                    in_data = true;
                    writer
                        .write_all(b"354 End data with <CR><LF>.<CR><LF>\r\n")
                        .expect("ack data start");
                } else if upper.starts_with("QUIT") {
                    writer.write_all(b"221 Bye\r\n").expect("ack quit");
                    break;
                } else {
                    writer.write_all(b"250 OK\r\n").expect("ack misc");
                }
            }
            tx.send(captured).expect("send captured email data");
        });

        let event = Event::with_timestamp(1_760_000_000, EventKind::OnBattery, "UPS on battery");
        let snapshot = UpsSnapshot {
            line_state: LineState::OnBattery,
            battery_capacity_percent: Some(77),
            runtime_remaining_secs: Some(600),
            load_percent: Some(20),
            model: Some("BK650".to_string()),
            ..UpsSnapshot::default()
        };
        let payload = NotificationPayload::from_event(&event, "nas-01", Some(&snapshot));
        let cfg = sample_email_config(port);

        send_email(
            &cfg,
            &payload,
            Duration::from_secs(5),
            &EffectiveNotifyProxy::Default,
        )
        .expect("send mock smtp email");
        let data = rx.recv().expect("captured email body");
        assert!(data.contains("Subject: [UPS] nas-01: On Battery"));
        assert!(data.contains("admin@example.com"));
        assert!(data.contains("ops@example.com"));
        assert!(data.contains("Battery: 77%"));
        server.join().expect("join mock smtp server");
    }

    #[test]
    fn delivers_email_through_socks5_proxy_with_auth() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock smtp server");
        let smtp_addr = listener.local_addr().expect("mock smtp addr");
        let (tx, rx) = mpsc::channel();

        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept proxied smtp connection");
            let mut writer = stream.try_clone().expect("clone smtp stream");
            let mut reader = BufReader::new(stream);
            writer
                .write_all(b"220 smtp.example.test ESMTP OpenAPC-Mock\r\n")
                .expect("write greeting");

            let mut captured = String::new();
            let mut in_data = false;
            let mut line = String::new();
            loop {
                line.clear();
                if reader.read_line(&mut line).expect("read smtp line") == 0 {
                    break;
                }
                if in_data {
                    if line == ".\r\n" {
                        in_data = false;
                        writer.write_all(b"250 OK queued\r\n").expect("ack data");
                    } else {
                        captured.push_str(&line);
                    }
                    continue;
                }

                let upper = line.to_ascii_uppercase();
                if upper.starts_with("EHLO") || upper.starts_with("HELO") {
                    writer
                        .write_all(b"250-smtp.example.test\r\n250 SIZE 1048576\r\n")
                        .expect("ack ehlo");
                } else if upper.starts_with("MAIL FROM") || upper.starts_with("RCPT TO") {
                    writer.write_all(b"250 OK\r\n").expect("ack envelope");
                } else if upper.starts_with("DATA") {
                    in_data = true;
                    writer
                        .write_all(b"354 End data with <CR><LF>.<CR><LF>\r\n")
                        .expect("ack data start");
                } else if upper.starts_with("QUIT") {
                    writer.write_all(b"221 Bye\r\n").expect("ack quit");
                    break;
                } else {
                    writer.write_all(b"250 OK\r\n").expect("ack misc");
                }
            }
            tx.send(captured).expect("send captured email data");
        });

        let socks = super::proxy::test_socks5::MockSocks5Server::start(
            Some(("mailuser", "mailpass-99")),
            Some(smtp_addr),
            1,
        );
        let proxy = EffectiveNotifyProxy::Socks5(
            crate::config::parse_socks5_proxy_url(
                "proxy",
                &format!("socks5h://mailuser:mailpass-99@{}", socks.addr),
            )
            .expect("parse smtp socks5 proxy"),
        );

        let event = Event::with_timestamp(1_760_000_000, EventKind::OnBattery, "UPS on battery");
        let payload = NotificationPayload::from_event(&event, "nas-01", None);
        let mut cfg = sample_email_config(2525);
        cfg.host = "smtp.example.test".to_string();

        send_email(&cfg, &payload, Duration::from_secs(5), &proxy)
            .expect("send mock smtp email through socks5");
        let data = rx.recv().expect("captured proxied email body");
        assert!(data.contains("Subject: [UPS] nas-01: On Battery"));
        assert!(data.contains("admin@example.com"));

        let recorded = socks.connects.lock().unwrap().clone();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].atyp, 0x03);
        assert_eq!(recorded[0].host, "smtp.example.test");
        assert_eq!(recorded[0].port, 2525);

        socks.join();
        server.join().expect("join mock smtp server");
    }
}
