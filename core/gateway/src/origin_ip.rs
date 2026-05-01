//! Origin-IP and country decode for inbound mail.
//!
//! Walks the `Received:` header chain top-to-bottom, picks the first
//! public-IP literal that is NOT a known relay, and runs a GeoIP lookup
//! to populate `(country_iso2, city)`. When every hop is a relay we fall
//! back to the relay name so the UI can still surface "via SendGrid".
//!
//! The originating IP is retained on the envelope row for audit only —
//! it is **never** sent to the LLM. Only the country / city / relay
//! tuple ever leaves the database.
//!
//! GeoIP resolution is deliberately a thin trait. A future commit wires
//! a [`maxminddb`] backend (GeoLite2-City, refreshed monthly via cron);
//! today the default backend is [`NoopGeoIp`] so the call site is stable
//! while we ship the parsing + persistence layer first.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// What we managed to learn about a message's origin.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct OriginInfo {
    /// First public, non-relay IP address found in the Received chain.
    /// Audit only — never sent to the LLM.
    pub ip: Option<String>,
    /// ISO-3166-1 alpha-2, e.g. "NG", "US".
    pub country: Option<String>,
    /// City name from GeoIP. May be present without country in odd cases.
    pub city: Option<String>,
    /// Relay name (e.g. "sendgrid", "google") when geo lookup falls back
    /// to a known relay rather than a true originator.
    pub relay: Option<String>,
}

/// GeoIP backend trait. Stubbed today; real impl is plugged in by the
/// gateway during construction.
pub trait GeoIp: Send + Sync {
    fn lookup(&self, ip: IpAddr) -> Option<GeoLookup>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeoLookup {
    pub country: Option<String>,
    pub city: Option<String>,
}

/// Default no-op implementation. Returns `None` for every IP. Useful in
/// tests and as a placeholder while the MaxMind DB is being wired.
pub struct NoopGeoIp;

impl GeoIp for NoopGeoIp {
    fn lookup(&self, _ip: IpAddr) -> Option<GeoLookup> {
        None
    }
}

/// Decode origin information from a list of `Received:` header values
/// (top of the chain first — i.e. the order Gmail returns them in).
///
/// Returns `OriginInfo::default()` when the chain is empty or contains
/// no public IPs. Never panics.
pub fn decode_received_chain(received: &[&str], geo: &dyn GeoIp) -> OriginInfo {
    let mut first_relay: Option<&'static str> = None;

    for line in received {
        let Some(ip) = first_public_ip(line) else {
            continue;
        };

        if let Some(relay) = relay_name_for(ip) {
            // Track the first relay we saw so we can surface it as the
            // origin when no true originator exists in the chain.
            if first_relay.is_none() {
                first_relay = Some(relay);
            }
            continue;
        }

        let geo_lookup = geo.lookup(ip);
        return OriginInfo {
            ip: Some(ip.to_string()),
            country: geo_lookup.as_ref().and_then(|g| g.country.clone()),
            city: geo_lookup.and_then(|g| g.city),
            relay: None,
        };
    }

    OriginInfo {
        ip: None,
        country: None,
        city: None,
        relay: first_relay.map(|s| s.to_owned()),
    }
}

/// Extract the first IP literal in square brackets from a `Received:`
/// line, ignoring private / link-local / shared / loopback ranges.
///
/// Matches Gmail's typical layout
/// `from foo (foo [102.165.16.42])` for IPv4 and
/// `from foo ([2001:db8::1])` for IPv6.
fn first_public_ip(line: &str) -> Option<IpAddr> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'[' {
            let start = i + 1;
            let end = bytes[start..]
                .iter()
                .position(|&b| b == b']')
                .map(|p| start + p)?;
            let candidate = &line[start..end];
            // Strip leading IPv6 zone-id prefix `IPv6:` that some
            // servers emit, and any whitespace.
            let stripped = candidate
                .trim()
                .trim_start_matches("IPv6:")
                .trim_start_matches("ipv6:")
                .trim();
            if let Ok(ip) = stripped.parse::<IpAddr>() {
                if is_public(&ip) {
                    return Some(ip);
                }
            }
            i = end + 1;
            continue;
        }
        i += 1;
    }
    None
}

/// True for globally-routable unicast addresses. Rejects RFC1918,
/// loopback, link-local, shared-CGNAT, ULA, multicast, broadcast.
fn is_public(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => is_public_v4(v),
        IpAddr::V6(v) => is_public_v6(v),
    }
}

fn is_public_v4(v: &Ipv4Addr) -> bool {
    let o = v.octets();
    if v.is_loopback()
        || v.is_link_local()
        || v.is_broadcast()
        || v.is_multicast()
        || v.is_unspecified()
    {
        return false;
    }
    // RFC1918
    if o[0] == 10 {
        return false;
    }
    if o[0] == 172 && (16..=31).contains(&o[1]) {
        return false;
    }
    if o[0] == 192 && o[1] == 168 {
        return false;
    }
    // RFC6598 CGNAT
    if o[0] == 100 && (64..=127).contains(&o[1]) {
        return false;
    }
    // Documentation / TEST-NET (RFC 5737)
    if o[0] == 192 && o[1] == 0 && o[2] == 2 {
        return false;
    }
    if o[0] == 198 && (o[1] == 51 && o[2] == 100) {
        return false;
    }
    if o[0] == 203 && o[1] == 0 && o[2] == 113 {
        return false;
    }
    true
}

fn is_public_v6(v: &Ipv6Addr) -> bool {
    if v.is_loopback() || v.is_unspecified() || v.is_multicast() {
        return false;
    }
    let s = v.segments();
    // ULA fc00::/7
    if (s[0] & 0xfe00) == 0xfc00 {
        return false;
    }
    // Link-local fe80::/10
    if (s[0] & 0xffc0) == 0xfe80 {
        return false;
    }
    true
}

/// Return the relay name when an IP belongs to a well-known mail relay
/// CIDR block. Used to ignore relay hops while walking the chain.
///
/// Conservative: only blocks we're confident about. Unknown relays just
/// look like ordinary public IPs and get forwarded to GeoIP, which
/// usually resolves to the data-centre region — acceptable for v1.
fn relay_name_for(ip: IpAddr) -> Option<&'static str> {
    // Gmail / Google sending MX (very common — most consumer mail
    // arrives via these). We treat these as relays so a known-relay
    // sender's underlying region wins.
    let v4 = match ip {
        IpAddr::V4(v) => v,
        IpAddr::V6(_) => return None,
    };
    let o = v4.octets();

    // SendGrid (Twilio) — 167.89.0.0/17, 168.245.0.0/17.
    if o[0] == 167 && o[1] == 89 {
        return Some("sendgrid");
    }
    if o[0] == 168 && o[1] == 245 {
        return Some("sendgrid");
    }

    // Mailgun — 173.193.210.0/24, 198.61.254.0/24, 209.61.151.0/24.
    if o[0] == 173 && o[1] == 193 && o[2] == 210 {
        return Some("mailgun");
    }
    if o[0] == 198 && o[1] == 61 && o[2] == 254 {
        return Some("mailgun");
    }
    if o[0] == 209 && o[1] == 61 && o[2] == 151 {
        return Some("mailgun");
    }

    // Postmark — 50.31.156.0/22, 50.31.32.0/19.
    if o[0] == 50 && o[1] == 31 && (156..=159).contains(&o[2]) {
        return Some("postmark");
    }
    if o[0] == 50 && o[1] == 31 && (32..=63).contains(&o[2]) {
        return Some("postmark");
    }

    // AWS SES (us-east-1 sending pool — partial list, common ones).
    // 23.249.208.0/20, 54.240.0.0/18.
    if o[0] == 23 && o[1] == 249 && (208..=223).contains(&o[2]) {
        return Some("aws-ses");
    }
    if o[0] == 54 && o[1] == 240 {
        return Some("aws-ses");
    }

    // Google MX (gmail-smtp-in). 209.85.128.0/17 is a large net used by
    // Google's outbound + MX. Treating as relay so the underlying
    // sender's geography is preferred when available.
    if o[0] == 209 && o[1] == 85 {
        return Some("google");
    }
    if o[0] == 64 && o[1] == 233 {
        return Some("google");
    }
    if o[0] == 66 && o[1] == 102 {
        return Some("google");
    }
    if o[0] == 66 && o[1] == 249 {
        return Some("google");
    }
    if o[0] == 72 && o[1] == 14 && (192..=255).contains(&o[2]) {
        return Some("google");
    }
    if o[0] == 74 && o[1] == 125 {
        return Some("google");
    }
    if o[0] == 173 && o[1] == 194 {
        return Some("google");
    }

    // Microsoft / Outlook / Office365 outbound.
    if o[0] == 40 && (74..=125).contains(&o[1]) {
        return Some("microsoft");
    }
    if o[0] == 52 && (96..=103).contains(&o[1]) {
        return Some("microsoft");
    }
    if o[0] == 104 && (40..=47).contains(&o[1]) {
        return Some("microsoft");
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    struct StaticGeo(Option<GeoLookup>);
    impl GeoIp for StaticGeo {
        fn lookup(&self, _ip: IpAddr) -> Option<GeoLookup> {
            self.0.clone()
        }
    }

    #[test]
    fn extracts_lagos_origin_from_received_chain() {
        let lines = [
            "from mail.flutterwave.com (mail.flutterwave.com [102.165.16.42]) by mx.google.com",
            "from internal.flutterwave.com (internal.flutterwave.com [10.0.0.5])",
        ];
        let geo = StaticGeo(Some(GeoLookup {
            country: Some("NG".into()),
            city: Some("Lagos".into()),
        }));
        let info = decode_received_chain(&lines, &geo);
        assert_eq!(info.ip.as_deref(), Some("102.165.16.42"));
        assert_eq!(info.country.as_deref(), Some("NG"));
        assert_eq!(info.city.as_deref(), Some("Lagos"));
        assert_eq!(info.relay, None);
    }

    #[test]
    fn falls_through_sendgrid_relay_to_real_origin() {
        let lines = [
            "from mta.sendgrid.net ([167.89.123.45]) by mx.google.com",
            "from app.somecorp.com (app.somecorp.com [102.165.16.99]) by mta.sendgrid.net",
        ];
        let geo = StaticGeo(Some(GeoLookup {
            country: Some("NG".into()),
            city: Some("Lagos".into()),
        }));
        let info = decode_received_chain(&lines, &geo);
        assert_eq!(info.ip.as_deref(), Some("102.165.16.99"));
        assert_eq!(info.country.as_deref(), Some("NG"));
        assert_eq!(info.relay, None);
    }

    #[test]
    fn surfaces_relay_when_no_real_origin() {
        let lines = ["from mta.sendgrid.net ([167.89.123.45])"];
        let geo = StaticGeo(None);
        let info = decode_received_chain(&lines, &geo);
        assert_eq!(info.ip, None);
        assert_eq!(info.country, None);
        assert_eq!(info.relay.as_deref(), Some("sendgrid"));
    }

    #[test]
    fn skips_private_ips() {
        let lines = [
            "from internal (internal [10.0.0.5])",
            "from edge (edge [192.168.1.1])",
            "from cgnat (cgnat [100.64.0.7])",
        ];
        let info = decode_received_chain(&lines, &NoopGeoIp);
        assert!(info.ip.is_none());
        assert!(info.relay.is_none());
    }

    #[test]
    fn handles_empty_chain() {
        let info = decode_received_chain(&[], &NoopGeoIp);
        assert_eq!(info, OriginInfo::default());
    }

    #[test]
    fn rejects_unparseable_brackets() {
        let lines = ["from x ([not-an-ip]) by y"];
        let info = decode_received_chain(&lines, &NoopGeoIp);
        assert!(info.ip.is_none());
    }
}
