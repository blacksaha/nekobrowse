//! Ad/tracker blocking rules.
//!
//! The flat list mixes plain domains and domain+path entries; matching a path
//! entry against a host can never succeed, so entries are split and matched
//! separately: host rules block the whole domain, path rules only the prefix.

use std::collections::HashSet;

pub struct Rules {
    domains: HashSet<&'static str>,
    paths: Vec<(&'static str, &'static str)>,
}

impl Rules {
    pub fn from_entries(entries: &[&'static str]) -> Self {
        let mut domains = HashSet::new();
        let mut paths = Vec::new();
        for e in entries {
            match e.split_once('/') {
                Some((d, p)) => paths.push((d, p)),
                None => {
                    domains.insert(d_trim(*e));
                }
            }
        }
        Self { domains, paths }
    }

    pub fn blocked(&self, url: &str) -> bool {
        let (host, path) = split_url(url);
        if host.is_empty() {
            return false;
        }
        if self.domains.iter().any(|d| host_matches(host, d)) {
            return true;
        }
        self.paths
            .iter()
            .any(|(d, p)| host_matches(host, d) && path.trim_start_matches('/').starts_with(*p))
    }
}

fn d_trim(s: &'static str) -> &'static str {
    s.trim()
}

fn host_matches(host: &str, domain: &str) -> bool {
    host == domain || host.ends_with(&format!(".{domain}"))
}

/// Lowercased host and path of a URL, tolerant of a missing scheme.
fn split_url(url: &str) -> (&str, &str) {
    let rest = match url.find("://") {
        Some(i) => &url[i + 3..],
        None => url,
    };
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    }
}

/// Built-in ad/tracker rules used by the browser.
pub fn blocklist() -> Rules {
    Rules::from_entries(&[
            "doubleclick.net", "googlesyndication.com", "google-analytics.com",
            "googletagmanager.com", "googletagservices.com", "adservice.google.com",
            "facebook.net", "scorecardresearch.com", "adnxs.com", "criteo.com",
            "taboola.com", "outbrain.com", "hotjar.com", "mixpanel.com",
            "segment.io", "amplitude.com", "quantserve.com", "zedo.com",
            "rubiconproject.com", "pubmatic.com", "casalemedia.com", "openx.net",
            "moatads.com", "advertising.com", "yieldmo.com", "sharethrough.com",
            "smartadserver.com", "teads.tv", "spotxchange.com", "innovid.com",
            "sizmek.com", "serving-sys.com", "2mdn.net", "adform.net",
            "flashtalking.com", "mathtag.com", "bluekai.com", "demdex.net",
            "krxd.net", "exelator.com", "agkn.com", "rlcdn.com", "liveramp.com",
            "adsrvr.org", "bidswitch.net", "tremorhub.com", "yieldlab.net",
            "districtm.io", "emxdgt.com", "contextweb.com", "gumgum.com",
            "indexww.com", "sovrn.com", "lijit.com", "triplelift.com",
            "adroll.com", "bing.com/bat.js", "clarity.ms", "fullstory.com",
            "optimizely.com", "vwo.com", "clicktale.net", "crazyegg.com",
            "chartbeat.com", "parsely.com", "newrelic.com/jserror",
            "bugsnag.com", "sentry-cdn.com", "mc.yandex.ru",
        ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> Rules {
        Rules::from_entries(&[
            "doubleclick.net",
            "google-analytics.com",
            "bing.com/bat.js",
            "newrelic.com/jserror",
            "adservice.google.com",
        ])
    }

    #[test]
    fn blocks_domain_and_subdomains() {
        let r = rules();
        assert!(r.blocked("https://doubleclick.net/ad.js"));
        assert!(r.blocked("https://stats.g.doubleclick.net/pixel.png"));
        assert!(r.blocked("http://google-analytics.com/collect?v=1"));
        assert!(!r.blocked("https://example.com/doubleclick.net"));
        assert!(!r.blocked("https://notdoubleclick.net/x"));
    }

    #[test]
    fn path_entries_only_match_their_path() {
        let r = rules();
        assert!(r.blocked("https://bing.com/bat.js"));
        assert!(r.blocked("https://www.bing.com/bat.js?v=2"));
        assert!(!r.blocked("https://bing.com/search?q=x"));
        assert!(r.blocked("https://newrelic.com/jserror"));
        assert!(!r.blocked("https://newrelic.com/other"));
    }

    #[test]
    fn empty_and_relative_urls_are_not_blocked() {
        let r = rules();
        assert!(!r.blocked(""));
        assert!(!r.blocked("neko://home"));
        assert!(!r.blocked("https://adservice.google.com.evil.example/x"));
    }
}
