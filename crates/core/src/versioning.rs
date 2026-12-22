//! Versioning: which version a route answers, and how the version of a request is found.

use std::borrow::Cow;

use http::header::{ACCEPT, HeaderName};
use pravel_common::ArgumentsHost;

use crate::{AppError, adapter::Candidate};

/// A route's or controller's version (`version` option, `@Version()`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Version {
    /// One version, such as `"1"`.
    One(Cow<'static, str>),
    /// Several versions (`['1', '2']`). With `neutral`, it also matches requests without a version
    /// (`['1', VERSION_NEUTRAL]`).
    List {
        /// The versions it answers.
        versions: Vec<Cow<'static, str>>,
        /// Whether it also answers a request without a version.
        neutral: bool,
    },
    /// Matches every request, and has no URI segment (`VERSION_NEUTRAL`).
    Neutral,
}

/// `VERSION_NEUTRAL`.
pub const VERSION_NEUTRAL: Version = Version::Neutral;

impl From<&'static str> for Version {
    /// Creates a single version.
    fn from(version: &'static str) -> Self {
        Self::One(Cow::Borrowed(version))
    }
}

impl<const N: usize> From<[&'static str; N]> for Version {
    /// Creates a list of versions that does not match a request without one.
    fn from(versions: [&'static str; N]) -> Self {
        Self::List {
            versions: versions.into_iter().map(Cow::Borrowed).collect(),
            neutral: false,
        }
    }
}

impl Version {
    /// Creates a list that also matches requests without a version (`['1', VERSION_NEUTRAL]`).
    pub fn with_neutral(self) -> Self {
        match self {
            Self::One(version) => Self::List {
                versions: vec![version],
                neutral: true,
            },
            Self::List { versions, .. } => Self::List {
                versions,
                neutral: true,
            },
            Self::Neutral => Self::Neutral,
        }
    }

    /// Returns the URI segments of the version, without the prefix: one per version, `None` for no segment.
    pub(crate) fn segments(&self) -> Vec<Option<&str>> {
        match self {
            Self::One(version) => vec![Some(version)],
            Self::List { versions, neutral } => {
                let listed = versions.iter().map(|version| Some(version.as_ref()));
                listed.chain(neutral.then_some(None)).collect()
            }
            Self::Neutral => vec![None],
        }
    }

    /// The versions it names, not counting neutral.
    fn listed(&self) -> &[Cow<'static, str>] {
        match self {
            Self::One(version) => std::slice::from_ref(version),
            Self::List { versions, .. } => versions,
            Self::Neutral => &[],
        }
    }

    /// Tells whether the version names `requested` itself.
    fn names(&self, requested: &str) -> bool {
        self.listed().iter().any(|version| version == requested)
    }
}

/// Tells whether two handlers of one method and path overlap: they name a common version, both answer whatever no one
/// names (unversioned and `VERSION_NEUTRAL` are the same here), or both answer a request without a version.
/// Lists that only partly overlap (`["1", "2"]` and `["2", "3"]`) are refused as well, since which handler answers
/// version 2 would depend on the order of registration.
pub(crate) fn clash(first: Option<&Version>, second: Option<&Version>) -> bool {
    let rest =
        |version: Option<&Version>| version.is_none_or(|version| *version == Version::Neutral);
    let missing =
        |version: Option<&Version>| matches!(version, Some(Version::List { neutral: true, .. }));
    let shared = match (first, second) {
        (Some(first), Some(second)) => first.listed().iter().any(|v| second.names(v)),
        _ => false,
    };
    shared || (rest(first) && rest(second)) || (missing(first) && missing(second))
}

/// Describes the versions of a handler for an error message (`versions 1, 2`, `no version`).
pub(crate) fn describe_version(version: Option<&Version>) -> String {
    let (listed, neutral) = match version {
        None => return "no version".to_owned(),
        Some(Version::Neutral) => return "VERSION_NEUTRAL".to_owned(),
        Some(Version::One(version)) => return format!("version {version}"),
        Some(Version::List { versions, neutral }) => (versions, *neutral),
    };
    let mut names: Vec<&str> = listed.iter().map(AsRef::as_ref).collect();
    if neutral {
        names.push("VERSION_NEUTRAL");
    }
    format!("versions {}", names.join(", "))
}

/// Where the version of a request is read.
#[derive(Clone, Copy, Debug)]
enum Kind {
    Uri,
    Header(&'static str),
    MediaType(&'static str),
}

/// How the version of a request is found (`VersioningOptions`).
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct VersioningOptions {
    kind: Kind,
    default_version: Option<Version>,
    prefix: &'static str,
}

impl VersioningOptions {
    /// Creates options of one kind, with the prefix `v` and no default version.
    fn of(kind: Kind) -> Self {
        Self {
            kind,
            default_version: None,
            prefix: "v",
        }
    }

    /// Versions in the path: `/v1/cats` (`VersioningType.URI`). The prefix is `v`.
    pub fn uri() -> Self {
        Self::of(Kind::Uri)
    }

    /// Versions in a request header, such as `X-API-Version` (`VersioningType.HEADER`).
    pub fn header(name: &'static str) -> Self {
        Self::of(Kind::Header(name))
    }

    /// Versions as a parameter of `Accept`, such as `v` in `application/json;v=2` (`VersioningType.MEDIA_TYPE`).
    pub fn media_type(key: &'static str) -> Self {
        Self::of(Kind::MediaType(key))
    }

    /// The version of controllers and routes that declare none (`defaultVersion`).
    pub fn default_version(mut self, version: impl Into<Version>) -> Self {
        self.default_version = Some(version.into());
        self
    }

    /// Changes the URI prefix (`prefix`); `""` means none. Has no effect on the other kinds.
    pub fn prefix(mut self, prefix: &'static str) -> Self {
        self.prefix = prefix;
        self
    }

    /// Returns the version of a route that has `own` or whose controller has `controller`: the nearest declared one,
    /// else the default.
    pub(crate) fn effective(
        &self,
        own: Option<&Version>,
        controller: Option<&Version>,
    ) -> Option<Version> {
        own.or(controller)
            .or(self.default_version.as_ref())
            .cloned()
    }

    /// Returns the URI segment of `version`, such as `v1`.
    pub(crate) fn uri_segment(&self, version: &str) -> String {
        format!("{}{version}", self.prefix)
    }

    /// Checks that a request can carry the version where the options look for it: a valid header name, or a key
    /// that is a token (the NestJS spelling `v=` is accepted). Fails with `InvalidVersioning`.
    pub(crate) fn check(&self) -> Result<(), AppError> {
        let reason = match self.kind {
            Kind::Header(name) if HeaderName::from_bytes(name.as_bytes()).is_err() => {
                format!("`{name}` is not a header name")
            }
            Kind::MediaType(key) => {
                let key = key.strip_suffix('=').unwrap_or(key);
                match key.is_empty()
                    || key.contains(|c: char| c.is_whitespace() || ";,=\"".contains(c))
                {
                    true => format!("`{key}` is not a parameter name of `Accept`"),
                    false => return Ok(()),
                }
            }
            _ => return Ok(()),
        };
        Err(AppError::InvalidVersioning { reason })
    }

    /// Returns where a request carries its version, or `None` for URI versioning.
    pub(crate) fn source(&self) -> Option<VersionSource> {
        match self.kind {
            Kind::Uri => None,
            Kind::Header(name) => Some(VersionSource::Header(name)),
            Kind::MediaType(key) => Some(VersionSource::MediaType(
                key.strip_suffix('=').unwrap_or(key),
            )),
        }
    }
}

/// Where a request carries its version, for the kinds that do not put it in the path.
#[derive(Clone, Copy, Debug)]
pub(crate) enum VersionSource {
    Header(&'static str),
    MediaType(&'static str),
}

impl VersionSource {
    /// Returns the version the request asks for, trimmed, or `None` when it names none.
    fn requested<'a>(&self, host: &'a ArgumentsHost) -> Option<&'a str> {
        let request = host.switch_to_http().ok()?.get_request();
        match self {
            Self::Header(name) => Some(request.headers().get(*name)?.to_str().ok()?.trim()),
            Self::MediaType(key) => {
                let accept = request.headers().get(ACCEPT)?.to_str().ok()?;
                let mut parameters = accept.split(',').flat_map(|range| range.split(';').skip(1));
                let found = parameters
                    .find_map(|parameter| parameter.trim().strip_prefix(*key)?.strip_prefix('='));
                Some(found?.trim().trim_matches('"'))
            }
        }
    }

    /// Picks the candidate that answers the request: one that names the requested version; else, when the request
    /// has none, one whose list has neutral; else one that is neutral or has no version.
    pub(crate) fn choose<'a>(
        &self,
        candidates: &'a [Candidate],
        host: &ArgumentsHost,
    ) -> Option<&'a Candidate> {
        let requested = self.requested(host);
        let version = |candidate: &'a Candidate| candidate.description.version.as_ref();
        let named = requested.and_then(|requested| {
            candidates
                .iter()
                .find(|candidate| version(candidate).is_some_and(|v| v.names(requested)))
        });
        let listed = || {
            let accepts_missing =
                |version: &Version| matches!(version, Version::List { neutral: true, .. });
            let found = candidates.iter();
            found
                .filter(|_| requested.is_none())
                .find(|c| version(c).is_some_and(accepts_missing))
        };
        let neutral = || {
            let is_neutral = |version: &Version| *version == Version::Neutral;
            candidates
                .iter()
                .find(|c| version(c).is_none_or(is_neutral))
        };
        named.or_else(listed).or_else(neutral)
    }
}
