//! Transport check only. No DNS, HTTP, credentials, model name or prompt.
use local_agent_core::providers::{is_loopback_url, validate_provider_endpoint};
use std::{
    io::ErrorKind,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};
use tokio::{
    net::TcpStream,
    time::{Instant, timeout_at},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Endpoint {
    // localhost must fail on both address families before it can be skipped.
    address: Option<IpAddr>,
    port: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Offline {
    Refused,
    Timeout,
}

impl Endpoint {
    pub(crate) fn parse(endpoint: &str) -> Option<Self> {
        let url = validate_provider_endpoint(endpoint, "", None).ok()?;
        if !is_loopback_url(&url) {
            return None;
        }
        let address = match url.host()? {
            url::Host::Ipv4(ip) => Some(ip.into()),
            url::Host::Ipv6(ip) => Some(ip.into()),
            url::Host::Domain("localhost") => None,
            _ => return None,
        };
        Some(Self {
            address,
            port: url.port_or_known_default()?,
        })
    }

    /// Other I/O errors (e.g. local resource exhaustion) say nothing about
    /// the model. Let the regular transport handle those cases.
    pub(crate) async fn offline(self, deadline: Instant) -> Option<Offline> {
        let check = |ip: IpAddr| async move {
            match timeout_at(deadline, TcpStream::connect((ip, self.port))).await {
                Ok(Err(e)) if e.kind() == ErrorKind::ConnectionRefused => Some(Offline::Refused),
                Err(_) => Some(Offline::Timeout),
                Ok(Err(e)) if e.kind() == ErrorKind::TimedOut => Some(Offline::Timeout),
                _ => None,
            }
        };
        if let Some(ip) = self.address {
            return check(ip).await;
        }
        let v4 = check(Ipv4Addr::LOCALHOST.into());
        let v6 = check(Ipv6Addr::LOCALHOST.into());
        tokio::pin!(v4, v6);
        let (first, second) = tokio::select! {
            outcome = &mut v4 => (outcome?, v6.await?),
            outcome = &mut v6 => (outcome?, v4.await?),
        };
        Some(if first == second {
            first
        } else {
            Offline::Timeout
        })
    }
}
