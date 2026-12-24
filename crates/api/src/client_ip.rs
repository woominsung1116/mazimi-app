//! The caller's address as limits count it: one IPv4 address, or one IPv6
//! /64. A single IPv6 customer holds a whole /64, so counting single IPv6
//! addresses would give that customer a fresh limit per request.
use std::net::{IpAddr, Ipv6Addr};
use tower_governor::{
    key_extractor::{KeyExtractor, SmartIpKeyExtractor},
    GovernorError,
};

fn network(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from_bits(v6.to_bits() >> 64 << 64)),
        v4 => v4,
    }
}

/// Rate-limit key: [`SmartIpKeyExtractor`]'s address, narrowed to [`network`].
#[derive(Debug, Clone, Copy)]
pub struct ClientNetworkKey;

impl KeyExtractor for ClientNetworkKey {
    type Key = IpAddr;

    fn extract<T>(&self, req: &axum::http::Request<T>) -> Result<IpAddr, GovernorError> {
        SmartIpKeyExtractor.extract(req).map(network)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
