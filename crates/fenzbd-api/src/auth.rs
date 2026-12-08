//! Access control: exposure levels, local networks, proxies, host check, sessions, CSRF and
//! login throttling (`docs/spec/ancillary.md` section 7). Pure logic, no HTTP types, so it is
//! unit-testable.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// Message bodies of 401/403 responses (`api_warnings` on).
pub mod msg {
    /// Level check failed.
    pub const EXTERNAL_DENIED: &str =
        "External internet access denied - https://sabnzbd.org/access-denied";
    /// No key given.
    pub const KEY_REQUIRED: &str = "API Key Required";
    /// Wrong key.
    pub const KEY_INCORRECT: &str = "API Key Incorrect";
    /// DNS rebinding protection.
    pub const HOSTNAME: &str =
        "Access denied - Hostname verification failed: https://sabnzbd.org/hostname-check";
    /// Stale session token.
    pub const SESSION_EXPIRED: &str = "Session expired, reload the page";
    /// Missing/invalid session token.
    pub const SESSION_INVALID: &str =
        "Access denied - Missing or invalid session token, reload the page and try again";
    /// Too many login attempts.
    pub const TOO_MANY_LOGINS: &str = "Too many failed login attempts, try again later.";
    /// Wrong credentials.
    pub const LOGIN_FAILED: &str = "Authentication failed, check username/password.";
}

/// Constant-time string equality.
pub fn ct_eq(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

// ---- networks ---------------------------------------------------------------------------

/// An address range (`addr/prefix`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Net {
    addr: IpAddr,
    prefix: u8,
}

impl Net {
    /// Parses CIDR, `addr/netmask`, a bare address, or the legacy prefix form `192.168.1.`.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.is_empty() {
            return None;
        }
        if let Some((a, m)) = s.split_once('/') {
            let addr: IpAddr = a.trim().parse().ok()?;
            let m = m.trim();
            let prefix = if let Ok(p) = m.parse::<u8>() {
                p
            } else {
                match m.parse::<IpAddr>().ok()? {
                    IpAddr::V4(mask) => u8::try_from(u32::from(mask).count_ones()).ok()?,
                    IpAddr::V6(mask) => u8::try_from(u128::from(mask).count_ones()).ok()?,
                }
            };
            return Self::new(addr, prefix);
        }
        if let Ok(addr) = s.parse::<IpAddr>() {
            let prefix = if addr.is_ipv4() { 32 } else { 128 };
            return Self::new(addr, prefix);
        }
        // Legacy "192.168.1." / "fd00:1:" prefix: each part adds 8 (v4) or 16 (v6) bits.
        let trimmed = s.trim_end_matches(['.', ':']);
        if s.contains('.') {
            let parts: Vec<&str> = trimmed.split('.').collect();
            if parts.len() > 4 {
                return None;
            }
            let mut octets = [0u8; 4];
            for (i, p) in parts.iter().enumerate() {
                octets[i] = p.parse().ok()?;
            }
            return Self::new(
                IpAddr::V4(Ipv4Addr::from(octets)),
                u8::try_from(parts.len() * 8).ok()?,
            );
        }
        if s.contains(':') {
            let parts: Vec<&str> = trimmed.split(':').collect();
            if parts.len() > 8 {
                return None;
            }
            let mut groups = [0u16; 8];
            for (i, p) in parts.iter().enumerate() {
                groups[i] = u16::from_str_radix(p, 16).ok()?;
            }
            return Self::new(
                IpAddr::V6(Ipv6Addr::from(groups)),
                u8::try_from(parts.len() * 16).ok()?,
            );
        }
        None
    }

    fn new(addr: IpAddr, prefix: u8) -> Option<Self> {
        let max = if addr.is_ipv4() { 32 } else { 128 };
        (prefix <= max).then_some(Self { addr, prefix })
    }

    /// Whether `ip` is in this range (families must match).
    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.addr, ip) {
            (IpAddr::V4(n), IpAddr::V4(i)) => {
                mask_v4(self.prefix) & u32::from(n) == mask_v4(self.prefix) & u32::from(i)
            }
            (IpAddr::V6(n), IpAddr::V6(i)) => {
                mask_v6(self.prefix) & u128::from(n) == mask_v6(self.prefix) & u128::from(i)
            }
            _ => false,
        }
    }
}

fn mask_v4(prefix: u8) -> u32 {
    u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0)
}

fn mask_v6(prefix: u8) -> u128 {
    u128::MAX.checked_shl(128 - u32::from(prefix)).unwrap_or(0)
}

/// Unwraps IPv4-mapped IPv6 (`::ffff:a.b.c.d`).
pub fn unmap(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

/// 127/8 or `::1`.
pub fn is_loopback(ip: IpAddr) -> bool {
    unmap(ip).is_loopback()
}

/// RFC1918, link-local and unique-local ranges.
pub fn is_lan(ip: IpAddr) -> bool {
    match unmap(ip) {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            o[0] == 10
                || (o[0] == 172 && (16..=31).contains(&o[1]))
                || (o[0] == 192 && o[1] == 168)
                || (o[0] == 169 && o[1] == 254)
        }
        IpAddr::V6(v6) => {
            let seg = v6.segments()[0];
            (seg & 0xfe00) == 0xfc00 || (seg & 0xffc0) == 0xfe80
        }
    }
}

/// The set of "local" networks (`local_ranges` or the LAN default).
#[derive(Debug, Clone, Default)]
pub struct LocalNets(Vec<Net>);

impl LocalNets {
    /// Parses config entries, ignoring unparsable ones.
    pub fn parse(entries: &[String]) -> Self {
        Self(entries.iter().filter_map(|e| Net::parse(e)).collect())
    }

    /// `is_local_addr`: loopback always; otherwise the configured ranges, or LAN when none.
    pub fn is_local(&self, ip: IpAddr) -> bool {
        let ip = unmap(ip);
        if is_loopback(ip) {
            return true;
        }
        if self.0.is_empty() {
            is_lan(ip)
        } else {
            self.0.iter().any(|n| n.contains(ip))
        }
    }
}

// ---- client address / proxies -------------------------------------------------------------

/// Who is on the other end after proxy handling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Client {
    /// Resolved client address.
    Known(IpAddr),
    /// Forwarded headers present but not trustworthy; the reason is appended to denials.
    Unresolved(&'static str),
}

/// Resolves the client from the TCP peer and `X-Forwarded-For` (spec 7.3).
///
/// Forwarded headers are honoured only when `verify_xff` is on and the peer is trusted
/// (loopback or local); the client is then the right-most untrusted entry of the chain (or the
/// left-most when all are trusted). Otherwise a request carrying the header is unresolvable.
pub fn resolve_client(
    peer: IpAddr,
    xff: Option<&str>,
    forwarded: bool,
    verify_xff: bool,
    nets: &LocalNets,
) -> Client {
    if forwarded {
        return Client::Unresolved("Forwarded header not supported");
    }
    let Some(xff) = xff else {
        return Client::Known(peer);
    };
    if !verify_xff || !(is_loopback(peer) || nets.is_local(peer)) {
        return Client::Unresolved("untrusted X-Forwarded-For");
    }
    let chain: Vec<IpAddr> = xff
        .split(',')
        .filter_map(|p| p.trim().parse::<IpAddr>().ok())
        .collect();
    if chain.is_empty() {
        return Client::Unresolved("invalid X-Forwarded-For");
    }
    let client = chain
        .iter()
        .rev()
        .find(|ip| !nets.is_local(**ip))
        .or(chain.first())
        .copied();
    client.map_or(Client::Unresolved("invalid X-Forwarded-For"), Client::Known)
}

/// `check_access`: allowed if `level <= inet_exposure`, else only for local clients.
pub fn check_access(
    level: u8,
    inet_exposure: i64,
    client: &Client,
    nets: &LocalNets,
) -> Result<(), String> {
    if i64::from(level) <= inet_exposure {
        return Ok(());
    }
    match client {
        Client::Known(ip) if nets.is_local(*ip) => Ok(()),
        Client::Known(_) => Err(msg::EXTERNAL_DENIED.to_owned()),
        Client::Unresolved(why) => Err(format!("{} - {why}", msg::EXTERNAL_DENIED)),
    }
}

/// DNS-rebinding protection (spec 7.7): is this `Host` header acceptable?
pub fn host_allowed(host: Option<&str>, whitelist: &[String]) -> bool {
    let Some(host) = host.map(str::trim).filter(|h| !h.is_empty()) else {
        return false;
    };
    let mut h = host.to_ascii_lowercase();
    // strip ":port" (but not the colons of a bare/bracketed IPv6 literal)
    if let Some(idx) = h.rfind(':') {
        let (head, tail) = h.split_at(idx);
        if !tail[1..].is_empty()
            && tail[1..].bytes().all(|b| b.is_ascii_digit())
            && (!head.contains(':') || head.ends_with(']'))
        {
            h = head.to_owned();
        }
    }
    h == "localhost"
        || h.parse::<Ipv4Addr>().is_ok()
        || (h.starts_with('[') && h.ends_with(']'))
        || h.ends_with(".local")
        || h.ends_with(".local.")
        || whitelist.iter().any(|w| w.eq_ignore_ascii_case(&h))
}

// ---- sessions -------------------------------------------------------------------------------

const IDLE_EXPIRY: i64 = 14 * 86_400;
const MAX_LIFETIME: i64 = 90 * 86_400;

/// A login session as listed by `mode=sessions`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    /// First 16 hex characters of the token hash.
    pub id: String,
    /// Created (unix).
    pub created: i64,
    /// Last seen (unix).
    pub last_seen: i64,
    /// Expires (unix).
    pub expires: i64,
    /// Client IP text.
    pub ip: String,
    /// User agent (max 200 chars).
    pub user_agent: String,
}

#[derive(Debug, Clone)]
struct Session {
    info: SessionInfo,
    fingerprint: String,
}

/// In-memory session store (only token hashes are kept).
#[derive(Debug, Default)]
pub struct SessionStore {
    sessions: Mutex<HashMap<String, Session>>,
}

fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `sha256("username:password")`: changing credentials invalidates every session.
pub fn credential_fingerprint(username: &str, password: &str) -> String {
    sha256_hex(format!("{username}:{password}").as_bytes())
}

/// A URL-safe random token (32 bytes of entropy).
pub fn random_token() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let bytes: [u8; 43] = rand::random();
    bytes
        .iter()
        .map(|b| char::from(ALPHABET[usize::from(*b) % ALPHABET.len()]))
        .collect()
}

/// 32 random lowercase hex characters (api/nzb keys).
pub fn random_key() -> String {
    let bytes: [u8; 16] = rand::random();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl SessionStore {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Session>> {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Creates a session and returns its cookie token.
    pub fn create(&self, ip: &str, user_agent: &str, fingerprint: &str, now: i64) -> String {
        let token = random_token();
        let hash = sha256_hex(token.as_bytes());
        let info = SessionInfo {
            id: hash[..16].to_owned(),
            created: now,
            last_seen: now,
            expires: now + IDLE_EXPIRY,
            ip: ip.to_owned(),
            user_agent: user_agent.chars().take(200).collect(),
        };
        let mut map = self.lock();
        // Drop sessions that can no longer be used.
        map.retain(|_, s| s.info.expires >= now && now - s.info.created <= MAX_LIFETIME);
        map.insert(
            hash,
            Session {
                info,
                fingerprint: fingerprint.to_owned(),
            },
        );
        token
    }

    /// Validates a cookie token against the current credentials and touches the session.
    pub fn validate(&self, token: &str, fingerprint: &str, ip: &str, now: i64) -> bool {
        let hash = sha256_hex(token.as_bytes());
        let mut map = self.lock();
        let Some(s) = map.get_mut(&hash) else {
            return false;
        };
        if s.fingerprint != fingerprint
            || s.info.expires < now
            || now - s.info.created > MAX_LIFETIME
        {
            map.remove(&hash);
            return false;
        }
        s.info.last_seen = now;
        s.info.ip = ip.to_owned();
        s.info.expires = (now + IDLE_EXPIRY).min(s.info.created + MAX_LIFETIME);
        true
    }

    /// Removes the session of a cookie token.
    pub fn remove_token(&self, token: &str) {
        self.lock().remove(&sha256_hex(token.as_bytes()));
    }

    /// Lists sessions, most recently seen first.
    pub fn list(&self) -> Vec<SessionInfo> {
        let mut v: Vec<SessionInfo> = self.lock().values().map(|s| s.info.clone()).collect();
        v.sort_by(|a, b| b.last_seen.cmp(&a.last_seen).then(a.id.cmp(&b.id)));
        v
    }

    /// Deletes by public id; false if unknown.
    pub fn delete(&self, id: &str) -> bool {
        let mut map = self.lock();
        let key = map
            .iter()
            .find(|(_, s)| s.info.id == id)
            .map(|(k, _)| k.clone());
        key.is_some_and(|k| map.remove(&k).is_some())
    }

    /// Deletes every session.
    pub fn delete_all(&self) {
        self.lock().clear();
    }
}

// ---- CSRF -------------------------------------------------------------------------------------

/// HMAC-SHA256 as lowercase hex.
pub fn hmac_sha256_hex(key: &[u8], msg: &[u8]) -> String {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    inner.update(msg);
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

// ---- login throttling ---------------------------------------------------------------------------

const MAX_FAILURES: u32 = 5;
const LOCKOUT: Duration = Duration::from_secs(300);

/// Brute-force limiter: 5 failures per client IP lock it out for 300 seconds; the cooldown is
/// renewed by every further failure and cleared by a success.
#[derive(Debug, Default)]
pub struct LoginLimiter {
    failures: Mutex<HashMap<String, (u32, Instant)>>,
}

impl LoginLimiter {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, (u32, Instant)>> {
        self.failures
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Seconds the client must wait, if it is locked out.
    pub fn locked_for(&self, ip: &str, now: Instant) -> Option<u64> {
        let mut map = self.lock();
        let (count, last) = *map.get(ip)?;
        let elapsed = now.saturating_duration_since(last);
        if elapsed >= LOCKOUT {
            map.remove(ip);
            return None;
        }
        (count >= MAX_FAILURES).then(|| (LOCKOUT - elapsed).as_secs().max(1))
    }

    /// Records a failed attempt.
    pub fn record_failure(&self, ip: &str, now: Instant) {
        let mut map = self.lock();
        // Forget clients whose cooldown has elapsed so the table cannot grow without bound.
        map.retain(|_, (_, last)| now.saturating_duration_since(*last) < LOCKOUT);
        let e = map.entry(ip.to_owned()).or_insert((0, now));
        e.0 += 1;
        e.1 = now;
    }

    /// Clears the record after a successful login.
    pub fn clear(&self, ip: &str) {
        self.lock().remove(ip);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn net_parsing() {
        assert!(
            Net::parse("192.168.1.0/24")
                .unwrap()
                .contains(ip("192.168.1.77"))
        );
        assert!(
            !Net::parse("192.168.1.0/24")
                .unwrap()
                .contains(ip("192.168.2.1"))
        );
        assert!(
            Net::parse("10.0.0.0/255.0.0.0")
                .unwrap()
                .contains(ip("10.9.9.9"))
        );
        assert!(
            Net::parse("203.0.113.5")
                .unwrap()
                .contains(ip("203.0.113.5"))
        );
        assert!(
            Net::parse("192.168.1.")
                .unwrap()
                .contains(ip("192.168.1.200"))
        );
        assert!(Net::parse("fd00:1:").unwrap().contains(ip("fd00:1::9")));
        assert!(Net::parse("junk").is_none());
        assert!(Net::parse("1.2.3.4/40").is_none());
    }

    #[test]
    fn local_rules() {
        let none = LocalNets::default();
        assert!(none.is_local(ip("127.0.0.1")) && none.is_local(ip("::1")));
        assert!(none.is_local(ip("192.168.0.9")) && none.is_local(ip("::ffff:10.1.1.1")));
        assert!(!none.is_local(ip("8.8.8.8")));
        let custom = LocalNets::parse(&["8.8.8.0/24".to_owned()]);
        assert!(custom.is_local(ip("8.8.8.8")) && !custom.is_local(ip("192.168.0.9")));
        assert!(custom.is_local(ip("127.0.0.1")));
    }

    #[test]
    fn access_levels() {
        let n = LocalNets::default();
        let ext = Client::Known(ip("8.8.8.8"));
        let loc = Client::Known(ip("192.168.0.2"));
        assert!(check_access(2, 0, &loc, &n).is_ok());
        assert_eq!(
            check_access(2, 0, &ext, &n).unwrap_err(),
            msg::EXTERNAL_DENIED
        );
        assert!(check_access(1, 1, &ext, &n).is_ok());
        assert!(check_access(2, 1, &ext, &n).is_err());
        assert!(check_access(3, 3, &ext, &n).is_ok());
        assert!(check_access(4, 3, &ext, &n).is_err());
        let un = Client::Unresolved("x");
        assert!(check_access(2, 0, &un, &n).unwrap_err().ends_with(" - x"));
    }

    #[test]
    fn xff_resolution() {
        let n = LocalNets::default();
        let peer = ip("127.0.0.1");
        assert_eq!(
            resolve_client(peer, Some("8.8.4.4, 192.168.0.5"), false, true, &n),
            Client::Known(ip("8.8.4.4"))
        );
        // untrusted peer cannot spoof a local address
        assert!(matches!(
            resolve_client(ip("8.8.8.8"), Some("127.0.0.1"), false, true, &n),
            Client::Unresolved(_)
        ));
        assert!(matches!(
            resolve_client(peer, Some("8.8.4.4"), false, false, &n),
            Client::Unresolved(_)
        ));
        assert!(matches!(
            resolve_client(peer, None, true, true, &n),
            Client::Unresolved(_)
        ));
        assert_eq!(
            resolve_client(ip("8.8.8.8"), None, false, true, &n),
            Client::Known(ip("8.8.8.8"))
        );
    }

    #[test]
    fn host_check() {
        let wl = vec!["nas.example.com".to_owned()];
        assert!(host_allowed(Some("localhost:8080"), &wl));
        assert!(host_allowed(Some("192.168.1.2:8080"), &wl));
        assert!(host_allowed(Some("[::1]:8080"), &wl));
        assert!(host_allowed(Some("[::1]"), &wl));
        assert!(host_allowed(Some("printer.local"), &wl));
        assert!(host_allowed(Some("NAS.example.com:80"), &wl));
        assert!(!host_allowed(Some("evil.com"), &wl));
        assert!(!host_allowed(Some(""), &wl));
        assert!(!host_allowed(None, &wl));
    }

    #[test]
    fn sessions() {
        let s = SessionStore::default();
        let fp = credential_fingerprint("u", "p");
        let t = s.create("1.2.3.4", "UA", &fp, 1000);
        assert!(s.validate(&t, &fp, "1.2.3.4", 2000));
        assert!(!s.validate(&t, &credential_fingerprint("u", "x"), "1.2.3.4", 2001));
        // invalidated by the failed fingerprint check
        assert!(!s.validate(&t, &fp, "1.2.3.4", 2002));
        let t = s.create("1.2.3.4", "UA", &fp, 1000);
        assert!(!s.validate(&t, &fp, "1.2.3.4", 1000 + 15 * 86_400));
        let t = s.create("1.2.3.4", "UA", &fp, 5000);
        let id = s.list()[0].id.clone();
        assert_eq!(id.len(), 16);
        assert!(s.delete(&id));
        assert!(!s.delete(&id));
        assert!(!s.validate(&t, &fp, "ip", 5001));
        s.create("a", "b", &fp, 1);
        s.delete_all();
        assert!(s.list().is_empty());
    }

    #[test]
    fn hmac_vector() {
        // RFC 4231 test case 2
        assert_eq!(
            hmac_sha256_hex(b"Jefe", b"what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn limiter() {
        let l = LoginLimiter::default();
        let t0 = Instant::now();
        for _ in 0..4 {
            l.record_failure("ip", t0);
        }
        assert!(l.locked_for("ip", t0).is_none());
        l.record_failure("ip", t0);
        assert!(l.locked_for("ip", t0).is_some());
        assert!(l.locked_for("other", t0).is_none());
        assert!(l.locked_for("ip", t0 + Duration::from_secs(301)).is_none());
        l.record_failure("ip", t0);
        l.clear("ip");
        assert!(l.locked_for("ip", t0).is_none());
    }

    #[test]
    fn tables_are_pruned() {
        let s = SessionStore::default();
        let fp = credential_fingerprint("u", "p");
        for i in 0..5 {
            s.create("ip", "ua", &fp, 1000 + i);
        }
        assert_eq!(s.list().len(), 5);
        // a much later login drops every expired session
        s.create("ip", "ua", &fp, 1000 + 20 * 86_400);
        assert_eq!(s.list().len(), 1);

        let l = LoginLimiter::default();
        let t0 = Instant::now();
        for i in 0..10 {
            l.record_failure(&format!("ip{i}"), t0);
        }
        l.record_failure("late", t0 + Duration::from_secs(400));
        assert_eq!(l.lock().len(), 1);
    }

    #[test]
    fn keys() {
        assert_eq!(random_key().len(), 32);
        assert_ne!(random_token(), random_token());
    }
}
