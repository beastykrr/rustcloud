//! URL policies for credentials, signed streams, and public thumbnails.
//! Validate addresses at connection time as well as checking URL syntax.
use std::net::IpAddr;

use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::NextTimeout;
use url::{Host, Url};

use super::NetError;

pub fn validate_api_v2_url(raw: &str) -> bool {
    // Check the wire authority too: Url normalizes explicit :443 and empty userinfo.
    let Some((scheme, remainder)) = raw.split_once("://") else {
        return false;
    };
    let authority = remainder.split(['/', '?', '#']).next().unwrap_or("");
    scheme.eq_ignore_ascii_case("https")
        && authority.eq_ignore_ascii_case("api-v2.soundcloud.com")
        && clean_url(raw)
        && Url::parse(raw)
            .is_ok_and(|u| u.host_str() == Some("api-v2.soundcloud.com") && u.fragment().is_none())
}

fn clean_url(s: &str) -> bool {
    !s.contains('\\') && !s.chars().any(|c| c.is_ascii_control() || c.is_whitespace())
}

fn domain_or_child(host: &str, base: &str) -> bool {
    host == base
        || host
            .strip_suffix(base)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let [a, b, ..] = v.octets();
            !(v.is_loopback()
                || v.is_private()
                || v.is_link_local()
                || v.is_unspecified()
                || v.is_multicast()
                || v.is_documentation()
                || a == 0
                || a >= 240
                || (a == 100 && (64..=127).contains(&b))
                || (a == 198 && (b == 18 || b == 19)))
        }
        IpAddr::V6(v) => {
            if let Some(v4) = v.to_ipv4() {
                return public_ip(v4.into());
            }
            // Only global unicast; in particular no ULA, link-local, multicast, or unspecified.
            (v.segments()[0] & 0xe000) == 0x2000
                && !(v.segments()[0] == 0x2001 && v.segments()[1] == 0x0db8)
        }
    }
}

fn media_url_ok(u: &Url) -> bool {
    u.scheme() == "https"
        && u.username().is_empty()
        && u.password().is_none()
        && u.port().is_none()
        && u.fragment().is_none()
        && match u.host() {
            Some(Host::Domain(host)) => !host.ends_with('.') && !domain_or_child(host, "localhost"),
            Some(Host::Ipv4(ip)) => public_ip(ip.into()),
            Some(Host::Ipv6(ip)) => public_ip(ip.into()),
            None => false,
        }
}

fn clean_reference(raw: &str) -> bool {
    if !clean_url(raw) {
        return false;
    }
    let authority = raw
        .strip_prefix("//")
        .or_else(|| raw.split_once("://").map(|(_, s)| s));
    authority.is_none_or(|s| !s.split(['/', '?', '#']).next().unwrap_or("").contains('@'))
}

pub(super) fn parse_media_url(raw: &str) -> Result<Url, NetError> {
    if clean_reference(raw) {
        if let Ok(u) = Url::parse(raw) {
            if media_url_ok(&u) {
                return Ok(u);
            }
        }
    }
    Err(NetError::Parse("invalid HTTPS media origin".into()))
}

pub(super) fn media_reference(base: &Url, reference: &str, origin: &Url) -> Result<Url, NetError> {
    let result = base
        .join(reference)
        .map_err(|_| NetError::Parse("invalid media reference".into()))?;
    let trusted = result.origin() == origin.origin()
        || result.domain().is_some_and(|h| {
            domain_or_child(h, "sndcdn.com") || domain_or_child(h, "soundcloud.cloud")
        });
    if !clean_reference(reference) || !media_url_ok(&result) || !trusted {
        return Err(NetError::Parse("disallowed media origin".into()));
    }
    Ok(result)
}

pub(super) fn small_cdn_url(raw: &str, artwork: bool) -> Result<Url, NetError> {
    let u = parse_media_url(raw)?;
    // Reject an explicit port even when the url parser would erase it as the default.
    let authority = raw
        .split_once("://")
        .and_then(|(_, s)| s.split(['/', '?', '#']).next());
    if authority.is_some_and(|a| !a.contains([':', '@']))
        && u.domain().is_some_and(|h| {
            domain_or_child(h, "sndcdn.com") || (artwork && domain_or_child(h, "soundcloud.com"))
        })
    {
        return Ok(u);
    }
    Err(NetError::Parse("disallowed artwork/waveform origin".into()))
}

#[derive(Debug, Default)]
pub(super) struct PublicResolver(DefaultResolver);
impl Resolver for PublicResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let addresses = self.0.resolve(uri, config, timeout)?;
        if !addresses.iter().all(|a| public_ip(a.ip())) {
            return Err(ureq::Error::HostNotFound);
        }
        Ok(addresses)
    }
}
