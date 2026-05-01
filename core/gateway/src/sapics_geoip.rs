//! [`origin_ip::GeoIp`] backend over the `sapics/ip-location-db`
//! country-only CSV dataset.
//!
//! The dataset publishes one row per IP range:
//!
//! ```text
//! start_ip,end_ip,country_code
//! 1.0.0.0,1.0.0.255,US
//! 1.0.1.0,1.0.3.255,CN
//! ```
//!
//! Two CSVs cover the address space — one for IPv4 (`*-ipv4.csv`) and
//! one for IPv6 (`*-ipv6.csv`). Both are tiny (~6 MB IPv4, ~3 MB IPv6)
//! so we load them fully into memory and serve lookups via binary
//! search. Initial load is O(n log n) for the sort; every lookup is
//! O(log n) and allocation-free.
//!
//! City-level resolution is intentionally out of scope here. Sapics
//! ships a city CSV but the dataset is ~100 MB and benefits from a
//! proper interval tree; that lands behind the same [`GeoIp`] trait in
//! a follow-up. Country alone is enough to unlock the
//! "new contacts in Lagos / new contacts in San Francisco" grouping.
//!
//! ## File source
//!
//! Recommended files (CC0):
//!   * `https://cdn.jsdelivr.net/npm/@ip-location-db/geo-whois-asn-country/geo-whois-asn-country-ipv4.csv`
//!   * `https://cdn.jsdelivr.net/npm/@ip-location-db/geo-whois-asn-country/geo-whois-asn-country-ipv6.csv`
//!
//! Drop both files anywhere on disk and point `SapicsGeoIp::load`
//! at them. Refresh on whatever cadence suits the deployment — sapics
//! updates the dataset daily but country boundaries change far less
//! often than that.

use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;

use crate::origin_ip::{GeoIp, GeoLookup};

/// In-memory IPv4 + IPv6 lookup tables sorted by `start_ip`.
pub struct SapicsGeoIp {
    v4: Vec<V4Range>,
    v6: Vec<V6Range>,
}

#[derive(Debug, Clone, Copy)]
struct V4Range {
    start: u32,
    end: u32,
    cc: [u8; 2], // ISO-3166-1 alpha-2, ASCII upper.
}

#[derive(Debug, Clone, Copy)]
struct V6Range {
    start: u128,
    end: u128,
    cc: [u8; 2],
}

#[derive(Debug, thiserror::Error)]
pub enum SapicsLoadError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("malformed row at line {line}: {reason}")]
    Malformed { line: usize, reason: String },
}

impl SapicsGeoIp {
    /// Load both IPv4 and IPv6 CSVs. Either path may be `None`, in
    /// which case lookups for that family return `None`.
    pub fn load(ipv4_csv: Option<&Path>, ipv6_csv: Option<&Path>) -> Result<Self, SapicsLoadError> {
        let v4 = match ipv4_csv {
            Some(p) => parse_v4(&fs::read_to_string(p)?)?,
            None => Vec::new(),
        };
        let v6 = match ipv6_csv {
            Some(p) => parse_v6(&fs::read_to_string(p)?)?,
            None => Vec::new(),
        };
        tracing::info!(
            v4_ranges = v4.len(),
            v6_ranges = v6.len(),
            "sapics_geoip loaded"
        );
        Ok(Self { v4, v6 })
    }

    /// Build from already-parsed memory (useful for tests).
    pub fn from_csv_str(ipv4: &str, ipv6: &str) -> Result<Self, SapicsLoadError> {
        Ok(Self {
            v4: parse_v4(ipv4)?,
            v6: parse_v6(ipv6)?,
        })
    }
}

impl GeoIp for SapicsGeoIp {
    fn lookup(&self, ip: IpAddr) -> Option<GeoLookup> {
        let cc: [u8; 2] = match ip {
            IpAddr::V4(v) => find_cc_v4(&self.v4, u32::from(v))?,
            IpAddr::V6(v) => {
                // sapics's IPv4-mapped ranges live in the v4 CSV. If
                // someone hands us a v4-mapped v6 address (e.g.
                // `::ffff:1.2.3.4`), unwrap it and re-search the v4
                // table — that's where the answer is.
                if let Some(v4) = v4_in_v6(&v) {
                    find_cc_v4(&self.v4, u32::from(v4))?
                } else {
                    find_cc_v6(&self.v6, u128::from(v))?
                }
            }
        };
        let country = std::str::from_utf8(&cc).ok().map(str::to_owned);
        Some(GeoLookup {
            country,
            city: None,
        })
    }
}

// ── CSV parsing ──────────────────────────────────────────────────────────────

fn parse_v4(csv: &str) -> Result<Vec<V4Range>, SapicsLoadError> {
    let mut out = Vec::with_capacity(256_000);
    for (i, line) in csv.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut it = line.split(',');
        let s = it.next();
        let e = it.next();
        let c = it.next();
        let (Some(s), Some(e), Some(c)) = (s, e, c) else {
            return Err(SapicsLoadError::Malformed {
                line: i + 1,
                reason: "expected 3 columns".into(),
            });
        };
        let start: Ipv4Addr = s.parse().map_err(|_| SapicsLoadError::Malformed {
            line: i + 1,
            reason: format!("bad start_ip: {s}"),
        })?;
        let end: Ipv4Addr = e.parse().map_err(|_| SapicsLoadError::Malformed {
            line: i + 1,
            reason: format!("bad end_ip: {e}"),
        })?;
        out.push(V4Range {
            start: u32::from(start),
            end: u32::from(end),
            cc: cc_bytes(c)?,
        });
    }
    out.sort_unstable_by_key(|r| r.start);
    Ok(out)
}

fn parse_v6(csv: &str) -> Result<Vec<V6Range>, SapicsLoadError> {
    let mut out = Vec::with_capacity(64_000);
    for (i, line) in csv.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut it = line.split(',');
        let s = it.next();
        let e = it.next();
        let c = it.next();
        let (Some(s), Some(e), Some(c)) = (s, e, c) else {
            return Err(SapicsLoadError::Malformed {
                line: i + 1,
                reason: "expected 3 columns".into(),
            });
        };
        let start: Ipv6Addr = s.parse().map_err(|_| SapicsLoadError::Malformed {
            line: i + 1,
            reason: format!("bad start_ip: {s}"),
        })?;
        let end: Ipv6Addr = e.parse().map_err(|_| SapicsLoadError::Malformed {
            line: i + 1,
            reason: format!("bad end_ip: {e}"),
        })?;
        out.push(V6Range {
            start: u128::from(start),
            end: u128::from(end),
            cc: cc_bytes(c)?,
        });
    }
    out.sort_unstable_by_key(|r| r.start);
    Ok(out)
}

fn cc_bytes(s: &str) -> Result<[u8; 2], SapicsLoadError> {
    let s = s.trim();
    let bytes = s.as_bytes();
    if bytes.len() != 2 {
        return Err(SapicsLoadError::Malformed {
            line: 0,
            reason: format!("country code must be 2 chars: {s:?}"),
        });
    }
    let upper = |b: u8| -> u8 {
        if b.is_ascii_lowercase() {
            b - 32
        } else {
            b
        }
    };
    Ok([upper(bytes[0]), upper(bytes[1])])
}

// ── Lookup ───────────────────────────────────────────────────────────────────

fn find_cc_v4(table: &[V4Range], ip: u32) -> Option<[u8; 2]> {
    let idx = match table.binary_search_by_key(&ip, |r| r.start) {
        Ok(i) => i,
        Err(0) => return None,
        Err(i) => i - 1,
    };
    let r = &table[idx];
    if ip <= r.end {
        Some(r.cc)
    } else {
        None
    }
}

fn find_cc_v6(table: &[V6Range], ip: u128) -> Option<[u8; 2]> {
    let idx = match table.binary_search_by_key(&ip, |r| r.start) {
        Ok(i) => i,
        Err(0) => return None,
        Err(i) => i - 1,
    };
    let r = &table[idx];
    if ip <= r.end {
        Some(r.cc)
    } else {
        None
    }
}

fn v4_in_v6(v: &Ipv6Addr) -> Option<Ipv4Addr> {
    let s = v.segments();
    // ::ffff:0:0/96 — IPv4-mapped IPv6.
    if s[0] == 0 && s[1] == 0 && s[2] == 0 && s[3] == 0 && s[4] == 0 && s[5] == 0xffff {
        let octets = v.octets();
        return Some(Ipv4Addr::new(
            octets[12], octets[13], octets[14], octets[15],
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_V4: &str = "\
1.0.0.0,1.0.0.255,US
102.165.16.0,102.165.16.255,NG
208.67.222.0,208.67.222.255,US
2001:db8::,2001:db8::ffff:ffff:ffff:ffff,XX
";
    const TEST_V6: &str = "\
2001:db8::,2001:db8::ffff:ffff:ffff:ffff,XX
2606:4700::,2606:4700::ffff:ffff:ffff:ffff,US
";

    fn db() -> SapicsGeoIp {
        // Strip the bogus v6 row from V4 set.
        let v4 = TEST_V4
            .lines()
            .filter(|l| !l.starts_with("2001:"))
            .collect::<Vec<_>>()
            .join("\n");
        SapicsGeoIp::from_csv_str(&v4, TEST_V6).unwrap()
    }

    #[test]
    fn ipv4_lagos_lookup() {
        let ip: IpAddr = "102.165.16.42".parse().unwrap();
        let r = db().lookup(ip).expect("hit");
        assert_eq!(r.country.as_deref(), Some("NG"));
    }

    #[test]
    fn ipv4_us_lookup() {
        let ip: IpAddr = "208.67.222.5".parse().unwrap();
        let r = db().lookup(ip).expect("hit");
        assert_eq!(r.country.as_deref(), Some("US"));
    }

    #[test]
    fn ipv4_miss_outside_ranges() {
        let ip: IpAddr = "5.5.5.5".parse().unwrap();
        assert!(db().lookup(ip).is_none());
    }

    #[test]
    fn ipv6_lookup() {
        let ip: IpAddr = "2606:4700::1".parse().unwrap();
        let r = db().lookup(ip).expect("hit");
        assert_eq!(r.country.as_deref(), Some("US"));
    }

    #[test]
    fn ipv4_mapped_v6_falls_through_to_v4_table() {
        let ip: IpAddr = "::ffff:102.165.16.42".parse().unwrap();
        let r = db().lookup(ip).expect("hit");
        assert_eq!(r.country.as_deref(), Some("NG"));
    }

    #[test]
    fn rejects_malformed_row() {
        let bad = "1.0.0.0,xx,US\n";
        assert!(SapicsGeoIp::from_csv_str(bad, "").is_err());
    }
}
