//! Parser `.properties` souborů (podmnožina formátu Java Properties, která v Gradle stačí).

use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Properties {
    entries: BTreeMap<String, Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    value: String,
    line: u32,
}

impl Properties {
    pub fn parse(text: &str) -> Properties {
        let mut entries = BTreeMap::new();
        let mut lines = text.lines().enumerate().peekable();
        while let Some((idx, line)) = lines.next() {
            let mut logical = line.trim_start().to_string();
            if logical.is_empty() || logical.starts_with('#') || logical.starts_with('!') {
                continue;
            }
            // Pokračování na dalším řádku přes `\` na konci.
            while ends_with_continuation(&logical) {
                logical.pop();
                match lines.next() {
                    Some((_, next)) => logical.push_str(next.trim_start()),
                    None => break,
                }
            }
            let split = logical.find(['=', ':']).unwrap_or(logical.len());
            let key = unescape(logical[..split].trim());
            let value = if split < logical.len() {
                unescape(logical[split + 1..].trim())
            } else {
                String::new()
            };
            entries.insert(
                key,
                Entry {
                    value,
                    line: idx as u32 + 1,
                },
            );
        }
        Properties { entries }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(|e| e.value.as_str())
    }

    /// Číslo řádku (od 1), na kterém je klíč definovaný.
    pub fn line_of(&self, key: &str) -> Option<u32> {
        self.entries.get(key).map(|e| e.line)
    }

    pub fn get_bool(&self, key: &str) -> Option<bool> {
        match self.get(key)?.trim().to_ascii_lowercase().as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }
}

fn ends_with_continuation(s: &str) -> bool {
    let backslashes = s.chars().rev().take_while(|c| *c == '\\').count();
    backslashes % 2 == 1
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Z JVM argumentů (`-Xmx4g -XX:...`) vytáhne velikost haldy v MB.
pub fn xmx_megabytes(jvmargs: &str) -> Option<u64> {
    let arg = jvmargs
        .split_whitespace()
        .rev()
        .find_map(|a| a.strip_prefix("-Xmx"))?;
    let (num, unit) = arg.split_at(arg.find(|c: char| !c.is_ascii_digit())?.min(arg.len()));
    let n: u64 = num.parse().ok()?;
    match unit.to_ascii_lowercase().as_str() {
        "g" => Some(n * 1024),
        "m" => Some(n),
        "k" => Some(n / 1024),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_properties() {
        let p = Properties::parse(
            "# komentář\norg.gradle.jvmargs=-Xmx4g \\\n  -Dfile.encoding=UTF-8\nkotlin.code.style = official\nflag: true\n",
        );
        assert_eq!(
            p.get("org.gradle.jvmargs"),
            Some("-Xmx4g -Dfile.encoding=UTF-8")
        );
        assert_eq!(p.get("kotlin.code.style"), Some("official"));
        assert_eq!(p.get_bool("flag"), Some(true));
        assert_eq!(p.line_of("kotlin.code.style"), Some(4));
    }

    #[test]
    fn xmx() {
        assert_eq!(xmx_megabytes("-Xmx4g -Dfile.encoding=UTF-8"), Some(4096));
        assert_eq!(xmx_megabytes("-Xmx2048M"), Some(2048));
        assert_eq!(xmx_megabytes("-Dfoo"), None);
    }
}
