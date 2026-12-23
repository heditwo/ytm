//! YouTube cookies and the Netscape cookies.txt format that yt-dlp and rustypipe read.

use url::Url;

/// Set when a Google sign-in hands over to YouTube.
pub(super) const LOGIN_COOKIE: &str = "LOGIN_INFO";

const HEADER: &str = "# Netscape HTTP Cookie File\n";

#[derive(Debug, Clone)]
pub(super) struct Cookie {
    pub(super) domain: String,
    pub(super) path: String,
    pub(super) secure: bool,
    /// Seconds since the epoch; 0 for a session cookie.
    pub(super) expires: i64,
    pub(super) name: String,
    pub(super) value: String,
}

pub(super) fn is_youtube(domain: &str) -> bool {
    let domain = domain.trim_start_matches('.');
    domain == "youtube.com" || domain.ends_with(".youtube.com")
}

pub(super) fn to_netscape(cookies: &[Cookie]) -> String {
    let mut out = String::from(HEADER);
    for c in cookies {
        let domain = if c.domain.starts_with('.') { c.domain.clone() } else { format!(".{}", c.domain) };
        let secure = if c.secure { "TRUE" } else { "FALSE" };
        out += &format!("{domain}\tTRUE\t{}\t{secure}\t{}\t{}\t{}\n", c.path, c.expires, c.name, c.value);
    }
    out
}

/// Keeps only youtube.com lines, so other sites' cookies are never stored.
pub(super) fn youtube_only(cookies_txt: &str) -> String {
    let mut out = String::from(HEADER);
    for line in cookies_txt.lines() {
        let domain = line.strip_prefix("#HttpOnly_").unwrap_or(line).split('\t').next().unwrap_or_default();
        if !line.starts_with("# ") && is_youtube(domain) && line.split('\t').count() == 7 {
            out += line;
            out.push('\n');
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CookieChange {
    Set(Cookie),
    Remove { domain: String, path: String, name: String },
}

impl PartialEq for Cookie {
    fn eq(&self, other: &Self) -> bool {
        self.domain == other.domain
            && self.path == other.path
            && self.secure == other.secure
            && self.expires == other.expires
            && self.name == other.name
            && self.value == other.value
    }
}

impl Eq for Cookie {}

/// Netscape cookies from the stored jar, keeping youtube.com lines only.
pub(super) fn parse_netscape(cookies_txt: &str) -> Vec<Cookie> {
    let mut cookies = Vec::new();
    for line in cookies_txt.lines() {
        let line = line.trim_end_matches('\r');
        let line = line.strip_prefix("#HttpOnly_").unwrap_or(line);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() != 7 || !is_youtube(cols[0]) {
            continue;
        }
        if cols[6].is_empty() {
            continue;
        }
        let Ok(expires) = cols[4].parse::<i64>() else { continue };
        cookies.push(Cookie {
            domain: cols[0].to_owned(),
            path: cols[2].to_owned(),
            secure: cols[3].eq_ignore_ascii_case("true"),
            expires,
            name: cols[5].to_owned(),
            value: cols[6].to_owned(),
        });
    }
    cookies
}

/// The Cookie header rustypipe builds from these cookies.
pub(super) fn request_cookie(cookies: &[Cookie]) -> String {
    let mut out = String::new();
    for c in cookies {
        if !c.domain.eq_ignore_ascii_case(".youtube.com") || c.path != "/" {
            continue;
        }
        if !out.is_empty() {
            out.push_str("; ");
        }
        out.push_str(&c.name);
        out.push('=');
        out.push_str(&c.value);
    }
    out
}

fn same_key(cookie: &Cookie, domain: &str, path: &str, name: &str) -> bool {
    cookie.domain.trim_start_matches('.').eq_ignore_ascii_case(domain.trim_start_matches('.'))
        && cookie.path == path
        && cookie.name == name
}

/// Applies one Set-Cookie header to the jar; returns the cookie name when it changed.
pub(super) fn apply_set_cookie_header(cookies: &mut Vec<Cookie>, header: &str, url: &Url, now: i64) -> Option<String> {
    match parse_set_cookie(header, url, now)? {
        CookieChange::Set(cookie) => {
            if let Some(existing) = cookies.iter_mut().find(|c| same_key(c, &cookie.domain, &cookie.path, &cookie.name))
            {
                if *existing == cookie {
                    return None;
                }
                let name = cookie.name.clone();
                *existing = cookie;
                Some(name)
            } else {
                let name = cookie.name.clone();
                cookies.push(cookie);
                Some(name)
            }
        }
        CookieChange::Remove { domain, path, name } => {
            let before = cookies.len();
            cookies.retain(|c| !same_key(c, &domain, &path, &name));
            (cookies.len() != before).then_some(name)
        }
    }
}

fn parse_set_cookie(header: &str, url: &Url, now: i64) -> Option<CookieChange> {
    let mut parts = header.split(';');
    let first = parts.next()?.trim();
    let (name, value) = first.split_once('=')?;
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let value = value.trim();
    let mut domain: Option<String> = None;
    let mut path: Option<String> = None;
    let mut secure = false;
    let mut expires: Option<i64> = None;
    let mut max_age: Option<i64> = None;
    for attr in parts {
        let attr = attr.trim();
        if attr.is_empty() {
            continue;
        }
        let (key, val) = match attr.split_once('=') {
            Some((key, val)) => (key.trim(), Some(val.trim())),
            None => (attr, None),
        };
        match key.to_ascii_lowercase().as_str() {
            "domain" => {
                if let Some(val) = val
                    && !val.is_empty()
                {
                    domain = Some(val.to_ascii_lowercase());
                }
            }
            "path" => {
                if let Some(val) = val
                    && !val.is_empty()
                {
                    path = Some(val.to_owned());
                }
            }
            "secure" => secure = true,
            "max-age" => {
                if let Some(val) = val
                    && let Ok(seconds) = val.parse::<i64>()
                {
                    max_age = Some(seconds);
                }
            }
            "expires" => {
                if let Some(val) = val
                    && let Some(timestamp) = parse_http_date(val)
                {
                    expires = Some(timestamp);
                }
            }
            _ => {}
        }
    }
    let domain = match domain {
        Some(domain) => {
            let domain = domain.trim_start_matches('.').to_ascii_lowercase();
            if !is_youtube(&domain) {
                return None;
            }
            format!(".{domain}")
        }
        None => {
            let host = url.host_str()?.trim_start_matches('.').to_ascii_lowercase();
            if !is_youtube(&host) {
                return None;
            }
            format!(".{host}")
        }
    };
    let path = path.unwrap_or_else(|| default_cookie_path(url));
    let (remove, expires) = if value.is_empty() {
        (true, 0)
    } else if let Some(seconds) = max_age {
        if seconds <= 0 { (true, 0) } else { (false, now.saturating_add(seconds)) }
    } else if let Some(timestamp) = expires {
        if timestamp <= now { (true, 0) } else { (false, timestamp) }
    } else {
        (false, 0)
    };
    if remove {
        Some(CookieChange::Remove { domain, path, name: name.to_owned() })
    } else {
        Some(CookieChange::Set(Cookie {
            domain,
            path,
            secure,
            expires,
            name: name.to_owned(),
            value: value.to_owned(),
        }))
    }
}

fn default_cookie_path(url: &Url) -> String {
    let path = url.path();
    if path.is_empty() || !path.starts_with('/') || path == "/" {
        return "/".to_owned();
    }
    match path.rfind('/') {
        Some(0) | None => "/".to_owned(),
        Some(index) => path[..index].to_owned(),
    }
}

fn parse_http_date(value: &str) -> Option<i64> {
    let rest = match value.trim().split_once(',') {
        Some((_, rest)) => rest.trim(),
        None => value.trim(),
    };
    let mut parts = rest.split_whitespace();
    let day: i64 = parts.next()?.parse().ok()?;
    let month = match parts.next()?.to_ascii_lowercase().as_str() {
        "jan" => 1,
        "feb" => 2,
        "mar" => 3,
        "apr" => 4,
        "may" => 5,
        "jun" => 6,
        "jul" => 7,
        "aug" => 8,
        "sep" => 9,
        "oct" => 10,
        "nov" => 11,
        "dec" => 12,
        _ => return None,
    };
    let year: i64 = parts.next()?.parse().ok()?;
    let mut time = parts.next()?.split(':');
    let hour: i64 = time.next()?.parse().ok()?;
    let minute: i64 = time.next()?.parse().ok()?;
    let second: i64 = time.next()?.parse().ok()?;
    if !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_youtube_cookies() {
        let jar = "# Netscape HTTP Cookie File\n\
                   .youtube.com\tTRUE\t/\tTRUE\t0\tSID\ta\n\
                   #HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t0\tHSID\tb\n\
                   .google.com\tTRUE\t/\tTRUE\t0\tSID\tc\n\
                   .notyoutube.com\tTRUE\t/\tTRUE\t0\tX\td\n";
        let kept = youtube_only(jar);
        assert!(kept.contains("\tSID\ta") && kept.contains("HSID\tb"));
        assert!(!kept.contains("google.com") && !kept.contains("notyoutube"));
    }

    #[test]
    fn writes_cookies_txt_that_round_trips() {
        let cookie = Cookie {
            domain: "music.youtube.com".into(),
            path: "/".into(),
            secure: true,
            expires: 42,
            name: "SID".into(),
            value: "v".into(),
        };
        let txt = to_netscape(&[cookie]);
        assert_eq!(txt.lines().nth(1), Some(".music.youtube.com\tTRUE\t/\tTRUE\t42\tSID\tv"));
        assert_eq!(youtube_only(&txt), txt);
    }

    #[test]
    fn merges_set_cookie_updates_into_netscape_cookies() {
        let jar = "# Netscape HTTP Cookie File\n\
                   .youtube.com\tTRUE\t/\tTRUE\t0\tSID\told\n\
                   .youtube.com\tTRUE\t/\tFALSE\t0\tPREF\tkeep\n";
        let url = Url::parse("https://music.youtube.com/").unwrap();
        let mut cookies = parse_netscape(jar);
        assert_eq!(
            apply_set_cookie_header(
                &mut cookies,
                "__Secure-1PSIDTS=new; Domain=.youtube.com; Path=/; Secure; HttpOnly; Max-Age=3600",
                &url,
                1000,
            ),
            Some("__Secure-1PSIDTS".into())
        );
        assert_eq!(
            apply_set_cookie_header(&mut cookies, "SID=changed; Domain=.youtube.com; Path=/", &url, 1000),
            Some("SID".into())
        );
        let text = to_netscape(&cookies);
        assert!(text.contains(".youtube.com\tTRUE\t/\tTRUE\t4600\t__Secure-1PSIDTS\tnew"));
        assert!(text.contains(".youtube.com\tTRUE\t/\tFALSE\t0\tPREF\tkeep"));
        assert!(text.contains(".youtube.com\tTRUE\t/\tFALSE\t0\tSID\tchanged"));
        assert_eq!(
            apply_set_cookie_header(&mut cookies, "SID=other; Domain=.youtube.com; Path=/", &url, 1000),
            Some("SID".into())
        );
        assert!(to_netscape(&cookies).contains(".youtube.com\tTRUE\t/\tFALSE\t0\tSID\tother"));
        assert_eq!(apply_set_cookie_header(&mut cookies, "SID=other; Domain=.youtube.com; Path=/", &url, 1000), None);
    }

    #[test]
    fn deletes_cookies_that_expire_or_are_cleared() {
        let jar = "# Netscape HTTP Cookie File\n\
                   .youtube.com\tTRUE\t/\tTRUE\t0\tA\t1\n\
                   .youtube.com\tTRUE\t/\tTRUE\t0\tB\t2\n";
        let url = Url::parse("https://www.youtube.com/").unwrap();
        let mut cookies = parse_netscape(jar);
        assert_eq!(
            apply_set_cookie_header(&mut cookies, "A=; Domain=.youtube.com; Path=/; Max-Age=0", &url, 1000),
            Some("A".into())
        );
        assert_eq!(
            apply_set_cookie_header(
                &mut cookies,
                "B=x; Domain=.youtube.com; Path=/; Expires=Wed, 21 Oct 2015 07:28:00 GMT",
                &url,
                1_500_000_000
            ),
            Some("B".into())
        );
        let mut jar = parse_netscape("# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\tC\t1\n");
        assert_eq!(apply_set_cookie_header(&mut jar, "C=; Domain=.youtube.com; Path=/", &url, 1000), Some("C".into()));
        assert!(jar.is_empty());
        assert!(parse_netscape("# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\tEMPTY\t\n").is_empty());
        assert!(parse_netscape(&to_netscape(&cookies)).is_empty());
    }

    #[test]
    fn ignores_cookies_for_other_domains_and_parses_dates() {
        let url = Url::parse("https://music.youtube.com/watch").unwrap();
        let mut cookies = Vec::new();
        assert_eq!(apply_set_cookie_header(&mut cookies, "SID=secret; Domain=.google.com; Path=/", &url, 1000), None);
        assert_eq!(
            apply_set_cookie_header(
                &mut cookies,
                "C=1; Path=/; Expires=Sat, 01 Jan 2000 00:00:00 GMT",
                &url,
                946_684_800
            ),
            None
        );
        assert_eq!(
            apply_set_cookie_header(&mut cookies, "C=1; Path=/; Expires=Sat, 01 Jan 2000 00:00:00 GMT", &url, 1),
            Some("C".into())
        );
        assert_eq!(cookies[0].expires, 946_684_800);
        assert_eq!(cookies[0].domain, ".music.youtube.com");
        assert_eq!(cookies[0].path, "/");
    }

    #[test]
    fn request_cookie_matches_rustypipe_domain_and_path() {
        let cookies = parse_netscape(
            "# Netscape HTTP Cookie File\n\
             .youtube.com\tTRUE\t/\tTRUE\t0\tA\t1\n\
             .youtube.com\tTRUE\t/tv\tTRUE\t0\tB\t2\n\
             .google.com\tTRUE\t/\tTRUE\t0\tC\t3\n",
        );
        assert_eq!(request_cookie(&cookies), "A=1");
    }
}
