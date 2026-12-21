//! YouTube cookies and the Netscape cookies.txt format that yt-dlp and rustypipe read.

/// youtube.com sets this when a Google sign-in hands over to YouTube.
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

/// Keeps only the youtube.com lines of a cookies.txt file, so ytm never stores other sites'
/// cookies.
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
}
