//! Minimal semantic-version parsing and ordering for npm versions.
//!
//! Supports `major.minor.patch[-prerelease][+build]`, including numeric and
//! textual prerelease identifiers. Build metadata is ignored, as in semver.

use std::cmp::Ordering;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Vec<Identifier>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Identifier {
    Numeric(u64),
    Text(String),
}

pub fn parse(input: &str) -> Option<Version> {
    let input = input.trim().trim_start_matches('v');
    let without_build = input.split('+').next().unwrap_or(input);
    let (core, prerelease) = match without_build.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }

    let mut identifiers = Vec::new();
    if let Some(prerelease) = prerelease {
        if prerelease.is_empty() {
            return None;
        }
        for value in prerelease.split('.') {
            if value.is_empty() {
                return None;
            }
            if value.chars().all(|ch| ch.is_ascii_digit()) {
                identifiers.push(Identifier::Numeric(value.parse().ok()?));
            } else {
                identifiers.push(Identifier::Text(value.to_string()));
            }
        }
    }

    Some(Version {
        major,
        minor,
        patch,
        prerelease: identifiers,
    })
}

pub fn compare(left: &str, right: &str) -> Option<Ordering> {
    Some(parse(left)?.cmp(&parse(right)?))
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    compare(candidate, current) == Some(Ordering::Greater)
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| compare_prerelease(&self.prerelease, &other.prerelease))
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease(left: &[Identifier], right: &[Identifier]) -> Ordering {
    match (left.is_empty(), right.is_empty()) {
        (true, true) => return Ordering::Equal,
        // A release outranks any prerelease of the same core version.
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        (false, false) => {}
    }
    for (left, right) in left.iter().zip(right) {
        let ordering = match (left, right) {
            (Identifier::Numeric(left), Identifier::Numeric(right)) => left.cmp(right),
            (Identifier::Numeric(_), Identifier::Text(_)) => Ordering::Less,
            (Identifier::Text(_), Identifier::Numeric(_)) => Ordering::Greater,
            (Identifier::Text(left), Identifier::Text(right)) => left.cmp(right),
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    left.len().cmp(&right.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_releases_and_prereleases() {
        assert!(is_newer("0.2.1", "0.2.1-rc.2"));
        assert!(is_newer("0.2.1-rc.2", "0.2.1-alpha.5"));
        assert!(is_newer("0.2.1-rc.10", "0.2.1-rc.2"));
        assert!(is_newer("0.3.0", "0.2.9"));
        assert!(!is_newer("0.2.1-rc.2", "0.2.1-rc.2"));
        assert!(!is_newer("0.2.0", "0.2.1"));
    }

    #[test]
    fn ignores_build_metadata() {
        assert_eq!(compare("1.2.3+build.1", "1.2.3"), Some(Ordering::Equal));
        assert_eq!(parse("v1.2.3"), parse("1.2.3"));
        assert_eq!(parse("1.2"), None);
        assert_eq!(parse("1.2.3.4"), None);
    }
}
