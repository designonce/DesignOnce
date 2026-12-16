/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The address the user's browser uses for the live page when a forwarder passes another host and
//! port on to the page server on 127.0.0.1.

/// A checked `--public-url`: http or https, a host and maybe a port, at the root of the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PublicUrl {
    /// The URL as the user opens it, ending with `/`.
    url: String,
    /// The Host header a browser sends for it: the host, and the port when it is not the scheme's
    /// default.
    host: String,
    /// The Origin header a browser sends for it.
    origin: String,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub(crate) enum PublicUrlError {
    #[error("--public-url is not a URL: {0}")]
    Unparsed(#[from] url::ParseError),
    #[error("--public-url must start with http:// or https://")]
    Scheme,
    #[error("--public-url must name a host")]
    NoHost,
    #[error("--public-url must not contain a user name or password")]
    UserInfo,
    #[error("--public-url must not contain a query or fragment")]
    QueryOrFragment,
    #[error(
        "--public-url must be the root of its host, such as https://host/: the page uses paths \
         from the root, so forward the port to a host of its own"
    )]
    Path,
}

impl PublicUrl {
    pub(crate) fn parse(text: &str) -> Result<Self, PublicUrlError> {
        let url = url::Url::parse(text.trim())?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(PublicUrlError::Scheme);
        }
        let host = url.host_str().ok_or(PublicUrlError::NoHost)?;
        if !url.username().is_empty() || url.password().is_some() {
            return Err(PublicUrlError::UserInfo);
        }
        if url.query().is_some() || url.fragment().is_some() {
            return Err(PublicUrlError::QueryOrFragment);
        }
        if url.path() != "/" {
            return Err(PublicUrlError::Path);
        }
        let host = match url.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_owned(),
        };
        Ok(Self {
            origin: url.origin().ascii_serialization(),
            url: url.into(),
            host,
        })
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.url
    }

    /// Whether `host` is the Host header a browser sends for this URL; hosts ignore case.
    pub(crate) fn is_host(&self, host: &str) -> bool {
        host.eq_ignore_ascii_case(&self.host)
    }

    /// Whether `origin` is the Origin header a browser sends for this URL.
    pub(crate) fn is_origin(&self, origin: &str) -> bool {
        origin.eq_ignore_ascii_case(&self.origin)
    }
}

impl std::str::FromStr for PublicUrl {
    type Err = PublicUrlError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::parse(text)
    }
}

impl serde::Serialize for PublicUrl {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.url)
    }
}

impl<'de> serde::Deserialize<'de> for PublicUrl {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_root_url_gives_the_host_and_origin_a_browser_sends() {
        let cases = [
            (
                "https://XYZ.preview.example/",
                "https://xyz.preview.example/",
                "xyz.preview.example",
                "https://xyz.preview.example",
            ),
            (
                "http://localhost:41234",
                "http://localhost:41234/",
                "localhost:41234",
                "http://localhost:41234",
            ),
            (
                "https://host.example:443/",
                "https://host.example/",
                "host.example",
                "https://host.example",
            ),
            (
                "https://host.example:8443/",
                "https://host.example:8443/",
                "host.example:8443",
                "https://host.example:8443",
            ),
            (
                "http://[::1]:9000/",
                "http://[::1]:9000/",
                "[::1]:9000",
                "http://[::1]:9000",
            ),
        ];
        for (given, url, host, origin) in cases {
            let public = PublicUrl::parse(given).expect(given);
            assert_eq!(
                (
                    public.as_str(),
                    public.host.as_str(),
                    public.origin.as_str()
                ),
                (url, host, origin),
                "{given}"
            );
        }
        let public = PublicUrl::parse("https://xyz.preview.example/").expect("public URL");
        assert!(public.is_host("XYZ.preview.example"));
        assert!(public.is_origin("https://xyz.preview.example"));
        assert!(!public.is_host("xyz.preview.example:443"));
        assert!(!public.is_origin("http://xyz.preview.example"));
        assert!(!public.is_origin("https://xyz.preview.example.evil"));
    }

    #[test]
    fn other_urls_are_refused_with_the_reason() {
        let cases = [
            (
                "not a url",
                PublicUrlError::Unparsed(url::ParseError::RelativeUrlWithoutBase),
            ),
            ("ftp://host.example/", PublicUrlError::Scheme),
            ("file:///tmp/", PublicUrlError::Scheme),
            ("https://user:pass@host.example/", PublicUrlError::UserInfo),
            ("https://user@host.example/", PublicUrlError::UserInfo),
            ("https://host.example/?a=1", PublicUrlError::QueryOrFragment),
            ("https://host.example/#top", PublicUrlError::QueryOrFragment),
            ("https://host.example/golf/", PublicUrlError::Path),
            ("https://host.example/index.html", PublicUrlError::Path),
        ];
        for (given, error) in cases {
            assert_eq!(PublicUrl::parse(given), Err(error), "{given}");
        }
    }

    #[test]
    fn a_public_url_round_trips_through_json() {
        let public = PublicUrl::parse("https://xyz.preview.example").expect("public URL");
        let text = serde_json::to_string(&public).expect("serialize");
        assert_eq!(text, "\"https://xyz.preview.example/\"");
        assert_eq!(
            serde_json::from_str::<PublicUrl>(&text).expect("deserialize"),
            public
        );
        assert!(serde_json::from_str::<PublicUrl>("\"https://host.example/path\"").is_err());
    }
}
