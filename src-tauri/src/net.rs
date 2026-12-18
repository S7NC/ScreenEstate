//! Public-DNS-pinned, credential-free HTTPS reads with robots and rate checks.
use crate::{Error, Result};
use hickory_resolver::TokioAsyncResolver;
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    net::{IpAddr, SocketAddr},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};
use url::Url;

pub(crate) const USER_AGENT: &str = "ScreenEstate/0.2";
pub(crate) const BODY_LIMIT: usize = 8 * 1024 * 1024;
pub(crate) const IMAGE_LIMIT: usize = 16 * 1024 * 1024;
const DNS_TIMEOUT: Duration = Duration::from_secs(3);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);

fn fail(message: &str) -> Error {
    Error(format!("Source read refused: {message}"))
}

pub(crate) fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let n = u32::from(ip);
            // Conservative IANA special-purpose exclusions, including transition ranges.
            ![
                (0, 8),
                (0x0a000000, 8),
                (0x64400000, 10),
                (0x7f000000, 8),
                (0xa9fe0000, 16),
                (0xac100000, 12),
                (0xc0000000, 24),
                (0xc0000200, 24),
                (0xc01fc400, 24),
                (0xc034c100, 24),
                (0xc0586300, 24),
                (0xc0a80000, 16),
                (0xc0af3000, 24),
                (0xc6120000, 15),
                (0xc6336400, 24),
                (0xcb007100, 24),
                (0xe0000000, 3),
            ]
            .iter()
            .any(|&(base, bits)| n >> (32 - bits) == base >> (32 - bits))
        }
        IpAddr::V6(ip) => {
            let s = ip.segments();
            // Only native global unicast; no mapped, NAT64, ULA, link-local or multicast.
            s[0] & 0xe000 == 0x2000
                && !(s[0] == 0x2001 && s[1] < 0x200)
                && !(s[0] == 0x2001 && s[1] == 0xdb8)
                && s[0] != 0x2002
                && !(s[0] == 0x3fff && s[1] < 0x1000)
                && !(s[0] == 0x2620 && s[1] == 0x4f && s[2] == 0x8000)
        }
    }
}

pub(crate) fn https_url(value: &str) -> Result<Url> {
    safe_reference(value)?;
    let url = Url::parse(value).map_err(|_| fail("invalid HTTPS URL"))?;
    if !value.starts_with("https://")
        || url.scheme() != "https"
        || url.port_or_known_default() != Some(443)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(fail(
            "HTTPS on port 443 without credentials or fragments is required",
        ));
    }
    let host = url.host_str().ok_or_else(|| fail("missing hostname"))?;
    validate_host(host)?;
    Ok(url)
}

pub(crate) fn resolve_url(base: &Url, value: &str) -> Result<Url> {
    safe_reference(value)?;
    let url = base
        .join(value)
        .map_err(|_| fail("invalid URL reference"))?;
    https_url(url.as_str())?;
    Ok(url)
}

fn safe_reference(value: &str) -> Result<()> {
    let authority = value
        .split_once("://")
        .map(|(_, rest)| rest)
        .or_else(|| value.strip_prefix("//"));
    if value.is_empty()
        || value.len() > 2048
        || value.contains('\\')
        || value.contains('#')
        || value.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(fail("unsafe URL reference"));
    }
    if authority.is_some_and(|rest| {
        rest.split(['/', '?', '#'])
            .next()
            .is_some_and(|host| host.contains('@'))
    }) {
        return Err(fail("URL credentials are forbidden"));
    }
    Ok(())
}

fn validate_host(host: &str) -> Result<()> {
    if host.len() > 253
        || host != host.to_ascii_lowercase()
        || !host.contains('.')
        || host.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
        || host.parse::<IpAddr>().is_ok()
        || [
            "localhost",
            "local",
            "internal",
            "invalid",
            "test",
            "example",
            "onion",
            "home",
            "arpa",
        ]
        .iter()
        .any(|suffix| host == *suffix || host.ends_with(&format!(".{suffix}")))
    {
        return Err(fail(
            "a canonical public DNS hostname is required (not an IP address)",
        ));
    }
    Ok(())
}

pub(crate) fn approved_hosts(source: &Url, media: &[String]) -> Result<HashSet<String>> {
    if media.len() > 16 {
        return Err(fail("at most 16 media hosts may be approved"));
    }
    let mut hosts = HashSet::from([source.host_str().unwrap().to_owned()]);
    for host in media {
        validate_host(host)?;
        hosts.insert(host.clone());
    }
    Ok(hosts)
}

pub(crate) fn resolve_public(host: &str, deadline: Instant) -> Result<Vec<SocketAddr>> {
    validate_host(host)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| fail("DNS runtime unavailable"))?;
    let timeout = DNS_TIMEOUT.min(deadline.saturating_duration_since(Instant::now()));
    if timeout.is_zero() {
        return Err(fail("scan deadline exceeded"));
    }
    let (config, mut opts) = hickory_resolver::system_conf::read_system_conf()
        .map_err(|_| fail("system DNS configuration unavailable"))?;
    if config.name_servers().is_empty() {
        return Err(fail("system DNS configuration has no resolvers"));
    }
    opts.timeout = DNS_TIMEOUT;
    opts.attempts = 1;
    opts.use_hosts_file = false;
    let ips = runtime
        .block_on(async {
            // Absolute names bypass system search suffixes; only configured system resolvers.
            let resolver = TokioAsyncResolver::tokio(config, opts);
            tokio::time::timeout(timeout, resolver.lookup_ip(format!("{host}."))).await
        })
        .map_err(|_| fail("DNS timed out"))?
        .map_err(|_| fail("DNS lookup failed"))?;
    validated_addrs(ips.iter().collect())
}

fn validated_addrs(ips: Vec<IpAddr>) -> Result<Vec<SocketAddr>> {
    if ips.is_empty() || ips.len() > 32 || ips.iter().any(|ip| !public_ip(*ip)) {
        return Err(fail("DNS includes non-public or excessive addresses"));
    }
    Ok(ips.into_iter().map(|ip| SocketAddr::new(ip, 443)).collect())
}

#[derive(Debug)]
pub(crate) struct Reply {
    pub url: Url,
    pub body: Vec<u8>,
}
pub(crate) trait Fetch {
    fn get(&mut self, url: &Url, limit: usize) -> Result<Reply>;
    fn robots(&mut self, origin: &Url) -> Result<String> {
        let reply = self.get(
            &origin
                .join("/robots.txt")
                .map_err(|_| fail("invalid origin"))?,
            256 * 1024,
        )?;
        String::from_utf8(reply.body).map_err(|_| fail("robots.txt is not UTF-8"))
    }
}

pub(crate) struct Network {
    hosts: HashSet<String>,
    deadline: Instant,
    robots: HashMap<String, String>,
    remaining: usize,
    closing: Arc<AtomicBool>,
    #[cfg(test)]
    mock: Option<SocketAddr>,
}

impl Network {
    pub(crate) fn for_url(url: &Url) -> Result<Self> {
        Ok(Self::new(approved_hosts(url, &[])?))
    }
    pub(crate) fn new(hosts: HashSet<String>) -> Self {
        Self {
            hosts,
            deadline: Instant::now() + Duration::from_secs(600),
            robots: HashMap::new(),
            remaining: 64 * 1024 * 1024,
            closing: Arc::default(),
            #[cfg(test)]
            mock: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_cancellation(mut self, closing: Arc<AtomicBool>) -> Self {
        self.closing = closing;
        self
    }

    fn checkpoint(&self) -> Result<()> {
        if self.closing.load(Ordering::SeqCst) {
            return Err(fail("application is closing; source reads cancelled"));
        }
        if Instant::now() >= self.deadline {
            return Err(fail("scan deadline exceeded"));
        }
        Ok(())
    }

    fn checked(&self, url: &Url) -> Result<()> {
        self.checkpoint()?;
        https_url(url.as_str())?;
        if !self.hosts.contains(url.host_str().unwrap()) {
            return Err(fail("host was not explicitly approved"));
        }
        Ok(())
    }

    fn robots_allowed(&mut self, url: &Url) -> Result<()> {
        let host = url.host_str().unwrap().to_owned();
        if !self.robots.contains_key(&host) {
            let robots = url
                .join("/robots.txt")
                .map_err(|_| fail("invalid robots URL"))?;
            let (status, reply) = self.request(&robots, 256 * 1024, true)?;
            let body = match status {
                200 => {
                    String::from_utf8(reply.body).map_err(|_| fail("robots.txt is not UTF-8"))?
                }
                404 | 410 => String::new(),
                _ => {
                    return Err(fail(
                        "robots.txt unavailable or denied; retry after agency fixes access",
                    ))
                }
            };
            self.robots.insert(host.clone(), body);
        }
        if !robotstxt::DefaultMatcher::default().one_agent_allowed_by_robots(
            &self.robots[&host],
            "ScreenEstate",
            url.as_str(),
        ) {
            return Err(fail("robots.txt disallows this path"));
        }
        Ok(())
    }

    fn request(&mut self, start: &Url, limit: usize, robots: bool) -> Result<(u16, Reply)> {
        let mut url = start.clone();
        for redirects in 0..=3 {
            self.checked(&url)?;
            if !robots {
                self.robots_allowed(&url)?;
            }
            // Serialize all external GETs and keep a process-wide per-host rate, across scans.
            static RATE: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
            let mut rate = RATE
                .get_or_init(|| Mutex::new(HashMap::new()))
                .lock()
                .map_err(|_| fail("rate limiter unavailable"))?;
            let host = url.host_str().unwrap();
            if let Some(last) = rate.get(host) {
                let wait = Duration::from_secs(1).saturating_sub(last.elapsed());
                if Instant::now() + wait >= self.deadline {
                    return Err(fail("scan deadline exceeded"));
                }
                std::thread::sleep(wait);
            }
            self.checkpoint()?;
            #[cfg(not(test))]
            let ips = resolve_public(host, self.deadline)?;
            #[cfg(test)]
            let ips = if self.mock.is_some() {
                Vec::new()
            } else {
                resolve_public(host, self.deadline)?
            };
            self.checkpoint()?;
            let timeout =
                REQUEST_TIMEOUT.min(self.deadline.saturating_duration_since(Instant::now()));
            if timeout.is_zero() {
                return Err(fail("scan deadline exceeded"));
            }
            let client = reqwest::blocking::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .user_agent(USER_AGENT)
                .timeout(timeout)
                .connect_timeout(timeout.min(Duration::from_secs(3)))
                .resolve_to_addrs(host, &ips)
                .build()
                .map_err(|_| fail("HTTPS client unavailable"))?;
            rate.insert(host.to_owned(), Instant::now());
            #[cfg(not(test))]
            let target = url.clone();
            #[cfg(test)]
            let target = if let Some(address) = self.mock {
                let mut target =
                    Url::parse(&format!("http://{address}")).expect("test socket address");
                target.set_path(url.path());
                target.set_query(url.query());
                target
            } else {
                url.clone()
            };
            let mut response = client
                .get(target)
                .header(reqwest::header::HOST, host)
                .send()
                .map_err(|_| fail("HTTPS GET failed"))?;
            let status = response.status().as_u16();
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                if redirects == 3 {
                    return Err(fail("redirect limit exceeded"));
                }
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| fail("invalid redirect"))?;
                let next = redirect(&url, location, &self.hosts)?;
                if robots && (next.path() != "/robots.txt" || next.query().is_some()) {
                    return Err(fail("robots redirect must remain /robots.txt"));
                }
                url = next;
                continue;
            }
            if response
                .content_length()
                .is_some_and(|n| n > limit as u64 || n > self.remaining as u64)
            {
                return Err(fail("response size limit exceeded"));
            }
            let cap = limit.min(self.remaining);
            let mut body = Vec::new();
            response
                .by_ref()
                .take(cap as u64 + 1)
                .read_to_end(&mut body)
                .map_err(|_| fail("incomplete response body"))?;
            if body.len() > cap {
                return Err(fail("response or total scan byte limit exceeded"));
            }
            self.remaining -= body.len();
            self.checkpoint()?;
            return Ok((status, Reply { url, body }));
        }
        Err(fail("redirect limit exceeded"))
    }
}

fn redirect(url: &Url, location: &str, hosts: &HashSet<String>) -> Result<Url> {
    let next = resolve_url(url, location)?;
    if next.host_str() != url.host_str() || !hosts.contains(next.host_str().unwrap()) {
        return Err(fail("redirect must remain on the same approved host"));
    }
    Ok(next)
}

impl Fetch for Network {
    fn robots(&mut self, origin: &Url) -> Result<String> {
        self.robots_allowed(origin)?;
        Ok(self
            .robots
            .get(origin.host_str().unwrap())
            .cloned()
            .unwrap_or_default())
    }
    fn get(&mut self, url: &Url, limit: usize) -> Result<Reply> {
        let (status, reply) = self.request(url, limit, false)?;
        if status != 200 {
            return Err(fail(&format!("expected HTTP 200, received {status}")));
        }
        Ok(reply)
    }
}

pub(crate) fn pinned_client(url: &Url) -> Result<reqwest::blocking::Client> {
    https_url(url.as_str())?;
    let host = url.host_str().ok_or_else(|| fail("missing host"))?;
    let ips = resolve_public(host, Instant::now() + DNS_TIMEOUT)?;
    reqwest::blocking::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(5))
        .resolve_to_addrs(host, &ips)
        .build()
        .map_err(|_| fail("HTTPS client unavailable"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shutdown_cancels_before_dns_or_http() {
        let url = https_url("https://agency.be/feed").unwrap();
        let closing = Arc::new(AtomicBool::new(true));
        let mut network =
            Network::new(approved_hosts(&url, &[]).unwrap()).with_cancellation(closing);
        assert!(network
            .get(&url, BODY_LIMIT)
            .unwrap_err()
            .to_string()
            .contains("cancelled"));
        assert_eq!(network.remaining, 64 * 1024 * 1024);
        assert!(network.robots.is_empty());
    }
    #[test]
    fn unapproved_hosts_robots_and_expired_deadlines_refuse_before_network() {
        let url = https_url("https://agency.be/feed").unwrap();
        let mut network = Network::new(HashSet::new());
        assert!(network
            .get(&url, BODY_LIMIT)
            .unwrap_err()
            .to_string()
            .contains("approved"));
        network.hosts.insert("agency.be".into());
        network.robots.insert(
            "agency.be".into(),
            "User-agent: ScreenEstate\nDisallow: /feed\n".into(),
        );
        assert!(network
            .get(&url, BODY_LIMIT)
            .unwrap_err()
            .to_string()
            .contains("robots.txt disallows"));
        network.robots.insert("agency.be".into(), String::new());
        network.deadline = Instant::now() - Duration::from_secs(1);
        assert!(network
            .get(&url, BODY_LIMIT)
            .unwrap_err()
            .to_string()
            .contains("deadline"));
    }
    #[test]
    fn special_addresses_and_hostile_urls_are_refused() {
        for ip in [
            "0.0.0.0",
            "10.0.0.1",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.169.254",
            "172.16.0.1",
            "192.168.1.1",
            "192.0.0.9",
            "192.0.2.1",
            "198.18.0.1",
            "198.51.100.1",
            "203.0.113.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:8.8.8.8",
            "64:ff9b::808:808",
            "fc00::1",
            "fe80::1",
            "ff02::1",
            "2001::1",
            "2001:db8::1",
            "2002:808:808::1",
            "3fff::1",
        ] {
            assert!(!public_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "1.1.1.1", "2606:4700:4700::1111"] {
            assert!(public_ip(ip.parse().unwrap()));
        }
        assert!(validated_addrs(vec![
            "8.8.8.8".parse().unwrap(),
            "127.0.0.1".parse().unwrap()
        ])
        .is_err());
        assert!(validated_addrs(vec![]).is_err());
        assert!(validated_addrs(vec!["8.8.8.8".parse().unwrap(); 33]).is_err());
        assert_eq!(
            validated_addrs(vec!["8.8.8.8".parse().unwrap()]).unwrap()[0].port(),
            443
        );
        for url in [
            "http://agency.be",
            "https://127.0.0.1",
            "https://[::1]",
            "https://agency.be:444/",
            "https://user@agency.be/",
            "https://agency.be/#x",
            "https://agency.local/",
            "https://agency.be./",
            "https://agency.be\\@evil.be/",
        ] {
            assert!(https_url(url).is_err(), "{url}");
        }
    }
    #[test]
    fn external_links_allow_public_https_licenses_and_sources_only() {
        for value in [
            crate::LICENSE_URL,
            "https://agency.be/listing/REF-1?language=nl",
        ] {
            assert!(https_url(value).is_ok());
        }
        for value in [
            "javascript:alert(1)",
            "data:text/html,test",
            "file:///etc/passwd",
            "http://agency.be/",
            "mailto:agent@agency.be",
            "https://localhost/",
            "https://127.0.0.1/",
            "https://agency.be:444/",
            "https://user:secret@agency.be/",
            "https://agency.internal/",
        ] {
            assert!(https_url(value).is_err(), "{value}");
        }
        // The resolver used by open_external rejects mixed public/private DNS answers.
        assert!(validated_addrs(vec![
            "8.8.8.8".parse().unwrap(),
            "192.168.1.1".parse().unwrap()
        ])
        .is_err());
    }
    #[test]
    fn redirects_cannot_expand_approval() {
        let url = https_url("https://agency.be/feed").unwrap();
        let hosts = approved_hosts(&url, &["media.be".into()]).unwrap();
        for next in [
            "http://agency.be/feed",
            "https://media.be/a",
            "https://127.0.0.1/a",
            "https://agency.be:444/a",
            "https://u@agency.be/a",
            "/a#fragment",
        ] {
            assert!(redirect(&url, next, &hosts).is_err());
        }
        assert!(redirect(&url, "/next?page=2", &hosts).is_ok());
    }
    #[test]
    fn robots_matches_agent_paths_and_queries() {
        let body = "User-agent: *\nDisallow: /private\nUser-agent: ScreenEstate\nDisallow: /feed\nAllow: /feed/public$\n";
        let mut matcher = robotstxt::DefaultMatcher::default();
        assert!(!matcher.one_agent_allowed_by_robots(
            body,
            "ScreenEstate",
            "https://agency.be/feed?page=1"
        ));
        assert!(matcher.one_agent_allowed_by_robots(
            body,
            "ScreenEstate",
            "https://agency.be/feed/public"
        ));
    }
    #[test]
    fn native_http_mock_uses_real_robots_redirect_and_size_logic() {
        use std::{io::Write, net::TcpListener};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let thread = std::thread::spawn(move || {
            for expected in ["/robots.txt", "/start", "/final", "/large"] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut request = Vec::new();
                let mut b = [0; 1];
                while !request.ends_with(b"\r\n\r\n") {
                    stream.read_exact(&mut b).unwrap();
                    request.push(b[0]);
                }
                let request = String::from_utf8(request).unwrap();
                assert!(request.starts_with(&format!("GET {expected} HTTP/1.1")));
                let response = match expected {
                    "/robots.txt" => { let body = "User-agent: ScreenEstate\nDisallow: /private\n"; format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()) },
                    "/start" => "HTTP/1.1 302 Found\r\nLocation: /final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
                    "/final" => "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbody".into(),
                    _ => "HTTP/1.1 200 OK\r\nContent-Length: 100000\r\nConnection: close\r\n\r\n".into(),
                };
                stream.write_all(response.as_bytes()).unwrap();
            }
        });
        let url = https_url("https://http-mock.agency.be/start").unwrap();
        let mut network = Network::for_url(&url).unwrap();
        network.mock = Some(address);
        assert_eq!(network.get(&url, 1024).unwrap().body, b"body");
        assert!(network
            .get(&url.join("/private").unwrap(), 1024)
            .unwrap_err()
            .to_string()
            .contains("robots"));
        assert!(network
            .get(&url.join("/large").unwrap(), 1024)
            .unwrap_err()
            .to_string()
            .contains("size limit"));
        thread.join().unwrap();
    }
}
