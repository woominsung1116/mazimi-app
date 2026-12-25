//! The caller's address as limits count it: one IPv4 address, or one IPv6
//! /64. A single IPv6 customer holds a whole /64, so counting single IPv6
//! addresses would give that customer a fresh limit per request.
use axum::{
    extract::{ConnectInfo, FromRequestParts},
    http::{request::Parts, Extensions, HeaderMap},
};
use std::convert::Infallible;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use tower_governor::{key_extractor::KeyExtractor, GovernorError};

/// The address the nearest proxy saw. Caddy replaces `X-Forwarded-For`; a
/// proxy that appended to it would add the address last, so what a client
/// put in front never counts.
pub(crate) fn address(headers: &HeaderMap, extensions: &Extensions) -> IpAddr {
    let last = |name: &str| -> Option<IpAddr> {
        let value = headers.get_all(name).iter().next_back()?;
        value.to_str().ok()?.rsplit(',').next()?.trim().parse().ok()
    };
    last("x-forwarded-for")
        .or_else(|| last("x-real-ip"))
        .or_else(|| {
            extensions
                .get::<ConnectInfo<SocketAddr>>()
                .map(|peer| peer.ip())
        })
        .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
}

pub(crate) fn network(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from_bits(v6.to_bits() >> 64 << 64)),
        v4 => v4,
    }
}

/// Rate-limit key: the [`address`], narrowed to [`network`], whoever is
/// signed in.
#[derive(Debug, Clone, Copy)]
pub struct ClientNetworkKey;

impl KeyExtractor for ClientNetworkKey {
    type Key = IpAddr;

    fn extract<T>(&self, req: &axum::http::Request<T>) -> Result<IpAddr, GovernorError> {
        Ok(network(address(req.headers(), req.extensions())))
    }
}

/// The same address for a handler.
pub struct ClientNetwork(pub IpAddr);

impl<S: Sync> FromRequestParts<S> for ClientNetwork {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Infallible> {
        Ok(Self(network(address(&parts.headers, &parts.extensions))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(headers: &[(&'static str, &str)]) -> IpAddr {
        let mut map = HeaderMap::new();
        for (name, value) in headers {
            map.append(*name, value.parse().unwrap());
        }
        network(address(&map, &Extensions::new()))
    }

    #[test]
    fn only_the_nearest_proxys_word_counts_and_a_64_is_one_line() {
        let real: IpAddr = "203.0.113.7".parse().unwrap();
        assert_eq!(seen(&[("x-forwarded-for", "203.0.113.7")]), real);
        assert_eq!(seen(&[("x-forwarded-for", "1.1.1.1, 203.0.113.7")]), real);
        assert_eq!(
            seen(&[
                ("x-forwarded-for", "1.1.1.1"),
                ("x-forwarded-for", "203.0.113.7"),
                ("x-real-ip", "2.2.2.2"),
            ]),
            real
        );
        assert_eq!(seen(&[("x-forwarded-for", "::ffff:203.0.113.7")]), real);
        assert_eq!(
            seen(&[("x-forwarded-for", "2001:db8:1:2:aaaa::1")]),
            seen(&[("x-forwarded-for", "2001:db8:1:2:bbbb::2")])
        );
        assert_ne!(
            seen(&[("x-forwarded-for", "2001:db8:1:2::1")]),
            seen(&[("x-forwarded-for", "2001:db8:1:3::1")])
        );
    }

    #[test]
    fn one_ipv6_customer_is_one_key_and_ipv4_stays_exact() {
        let key = |ip: &str| {
            let request = axum::http::Request::builder()
                .header("x-real-ip", ip)
                .body(())
                .unwrap();
            ClientNetworkKey.extract(&request).unwrap()
        };
        assert_eq!(key("2001:db8:1:2::1"), key("2001:db8:1:2:ffff:ffff::9"));
        assert_ne!(key("2001:db8:1:2::1"), key("2001:db8:1:3::1"));
        assert_ne!(key("192.0.2.1"), key("192.0.2.2"));
        assert_eq!(key("::ffff:192.0.2.1"), key("192.0.2.1"));
    }
}
