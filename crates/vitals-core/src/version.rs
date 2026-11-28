//! Jednoduché porovnávání verzí typu `2.0.21`, `8.7`, `1.7.0-rc01`.

use std::cmp::Ordering;
use std::fmt;

/// Verze rozdělená na číselné části a volitelný suffix (`-rc01`, `-Beta`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub parts: Vec<u64>,
    pub suffix: Option<String>,
    raw: String,
}

impl Version {
    /// Rozparsuje verzi. Vrátí `None`, když nezačíná číslem.
    pub fn parse(s: &str) -> Option<Version> {
        let raw = s.trim();
        let (nums, suffix) = match raw.find(|c: char| !(c.is_ascii_digit() || c == '.')) {
            Some(i) => (
                &raw[..i],
                Some(raw[i..].trim_start_matches(['-', '+', '_'])),
            ),
            None => (raw, None),
        };
        let parts: Vec<u64> = nums
            .split('.')
            .filter(|p| !p.is_empty())
            .map(|p| p.parse().ok())
            .collect::<Option<_>>()?;
        if parts.is_empty() {
            return None;
        }
        Some(Version {
            parts,
            suffix: suffix.filter(|s| !s.is_empty()).map(str::to_string),
            raw: raw.to_string(),
        })
    }

    pub fn major(&self) -> u64 {
        self.parts[0]
    }

    pub fn minor(&self) -> u64 {
        self.parts.get(1).copied().unwrap_or(0)
    }

    /// `true`, když je verze aspoň `other` (porovnává jen čísla, suffix bere jako předběžnou verzi).
    pub fn at_least(&self, other: &str) -> bool {
        match Version::parse(other) {
            Some(o) => self >= &o,
            None => false,
        }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.raw)
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        let len = self.parts.len().max(other.parts.len());
        for i in 0..len {
            let a = self.parts.get(i).copied().unwrap_or(0);
            let b = other.parts.get(i).copied().unwrap_or(0);
            match a.cmp(&b) {
                Ordering::Equal => continue,
                o => return o,
            }
        }
        // Předběžná verze (1.0.0-rc01) je menší než finální (1.0.0).
        match (&self.suffix, &other.suffix) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(a), Some(b)) => a.cmp(b),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_compares() {
        let v = Version::parse("2.0.21").unwrap();
        assert_eq!(v.parts, vec![2, 0, 21]);
        assert!(v.at_least("2.0"));
        assert!(!v.at_least("2.1.0"));
        assert!(Version::parse("1.7.0-rc01").unwrap() < Version::parse("1.7.0").unwrap());
        assert!(Version::parse("8.10").unwrap() > Version::parse("8.9.1").unwrap());
        assert_eq!(
            Version::parse("1.9.20-Beta").unwrap().suffix.as_deref(),
            Some("Beta")
        );
        assert!(Version::parse("latest").is_none());
    }
}
