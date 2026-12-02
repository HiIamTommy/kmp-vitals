//! `vitals logs` a `vitals crash`: logy a pády jen pro aplikaci projektu.
//!
//! Android: `adb logcat` filtrovaný podle PID aplikace (PID se sleduje i po restartu)
//! a crash buffer (`logcat -b crash`). iOS simulátor: `log stream` pro proces aplikace,
//! nebo stdout přes `simctl launch --console-pty`, a crash reporty `.ips`.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use vitals_core::Project;

/// Úroveň logcatu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Verbose,
    Debug,
    Info,
    Warn,
    Error,
    Fatal,
}

impl Level {
    pub fn from_char(c: char) -> Option<Level> {
        Some(match c.to_ascii_uppercase() {
            'V' => Level::Verbose,
            'D' => Level::Debug,
            'I' => Level::Info,
            'W' => Level::Warn,
            'E' => Level::Error,
            'F' | 'A' => Level::Fatal,
            _ => return None,
        })
    }

    pub fn parse(s: &str) -> Result<Level, String> {
        let s = s.trim().to_ascii_lowercase();
        let l = match s.as_str() {
            "verbose" => Some(Level::Verbose),
            "debug" => Some(Level::Debug),
            "info" => Some(Level::Info),
            "warn" | "warning" => Some(Level::Warn),
            "error" => Some(Level::Error),
            "fatal" | "assert" => Some(Level::Fatal),
            _ if s.len() == 1 => Level::from_char(s.chars().next().unwrap()),
            _ => None,
        };
        l.ok_or_else(|| format!("neznámá úroveň `{s}` (v, d, i, w, e)"))
    }

    pub fn letter(self) -> char {
        match self {
            Level::Verbose => 'V',
            Level::Debug => 'D',
            Level::Info => 'I',
            Level::Warn => 'W',
            Level::Error => 'E',
            Level::Fatal => 'F',
        }
    }
}

/// Řádek `adb logcat -v threadtime`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogcatLine {
    pub date: String,
    pub time: String,
    pub pid: u32,
    pub tid: u32,
    pub level: Level,
    pub tag: String,
    pub message: String,
}

static THREADTIME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(\d\d-\d\d)\s+(\d\d:\d\d:\d\d\.\d+)\s+(\d+)\s+(\d+)\s+([VDIWEFA])\s+(.*?)\s*:\s?(.*)$",
    )
    .unwrap()
});

impl LogcatLine {
    pub fn parse(line: &str) -> Option<LogcatLine> {
        let c = THREADTIME.captures(line.trim_end_matches(['\r', '\n']))?;
        Some(LogcatLine {
            date: c[1].to_string(),
            time: c[2].to_string(),
            pid: c[3].parse().ok()?,
            tid: c[4].parse().ok()?,
            level: Level::from_char(c[5].chars().next()?)?,
            tag: c[6].trim().to_string(),
            message: c[7].to_string(),
        })
    }

    /// Začátek pádu v Javě/Kotlinu (`FATAL EXCEPTION`) nebo nativního pádu.
    pub fn starts_crash(&self) -> bool {
        (self.tag == "AndroidRuntime" && self.message.starts_with("FATAL EXCEPTION"))
            || (self.tag == "DEBUG" && self.message.contains("*** *** ***"))
            || (self.tag == "libc" && self.message.starts_with("Fatal signal"))
    }
}

/// Systémový řádek o procesu aplikace (smrt, ANR), který nemá PID aplikace.
pub fn is_system_line_about(line: &LogcatLine, app_id: &str) -> bool {
    if !line.message.contains(app_id) {
        return false;
    }
    let m = &line.message;
    matches!(
        line.tag.as_str(),
        "ActivityManager" | "ActivityTaskManager" | "libprocessgroup" | "Zygote"
    ) && (m.contains("has died")
        || m.contains("ANR in")
        || m.contains("Force finishing")
        || m.contains("Process ") && m.contains("died")
        || m.starts_with("Start proc") && m.contains(app_id))
}

/// Pád aplikace z crash bufferu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AndroidCrash {
    pub time: String,
    pub pid: u32,
    pub native: bool,
    /// První řádek výjimky (`java.lang.IllegalStateException: ...`) nebo signál.
    pub title: String,
    pub lines: Vec<String>,
}

/// Pády aplikace `app_id` z výstupu `adb logcat -d -b crash -v threadtime` (od nejstaršího).
pub fn parse_android_crashes(text: &str, app_id: &str) -> Vec<AndroidCrash> {
    let mut crashes: Vec<AndroidCrash> = Vec::new();
    let mut current: Option<(AndroidCrash, bool)> = None;
    for raw in text.lines() {
        let Some(l) = LogcatLine::parse(raw) else {
            continue;
        };
        let continues = current.as_ref().is_some_and(|(c, _)| {
            c.pid == l.pid
                && !l.starts_crash()
                && (l.tag == "AndroidRuntime"
                    || l.tag == "DEBUG"
                    || l.tag == "libc"
                    || l.tag == "crash_dump64"
                    || l.tag == "crash_dump32")
        });
        if continues {
            let (c, matches) = current.as_mut().unwrap();
            if l.message.contains(app_id) {
                *matches = true;
            }
            if c.title.is_empty()
                && !c.native
                && !l.message.starts_with("Process:")
                && !l.message.trim().is_empty()
            {
                c.title = l.message.trim().to_string();
            }
            c.lines.push(l.message);
            continue;
        }
        if let Some((c, matches)) = current.take() {
            if matches {
                crashes.push(c);
            }
        }
        if l.starts_crash() {
            let native = l.tag != "AndroidRuntime";
            let title = if native && l.tag == "libc" {
                l.message.clone()
            } else {
                String::new()
            };
            current = Some((
                AndroidCrash {
                    time: format!("{} {}", l.date, l.time),
                    pid: l.pid,
                    native,
                    title,
                    lines: vec![l.message.clone()],
                },
                l.message.contains(app_id),
            ));
        }
    }
    if let Some((c, matches)) = current {
        if matches {
            crashes.push(c);
        }
    }
    for c in &mut crashes {
        if c.native && c.title.is_empty() {
            c.title = c
                .lines
                .iter()
                .find(|l| l.starts_with("signal ") || l.contains("Abort message"))
                .cloned()
                .unwrap_or_else(|| "nativní pád".into());
        }
    }
    crashes
}

/// Je řádek stack trace z vlastního kódu (balíček aplikace)?
pub fn is_own_frame(line: &str, packages: &[String]) -> bool {
    let t = line.trim_start();
    let Some(frame) = t.strip_prefix("at ") else {
        return false;
    };
    packages.iter().any(|p| frame.starts_with(p.as_str()))
}

/// Balíčky, které patří aplikaci: applicationId bez suffixu a namespace modulů.
pub fn own_packages(project: &Project, app_id: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |s: &str| {
        // com.example.app.debug → com.example.app
        let mut parts: Vec<&str> = s.split('.').collect();
        if parts.len() > 2 && matches!(*parts.last().unwrap(), "debug" | "dev" | "staging" | "beta")
        {
            parts.pop();
        }
        let p = format!("{}.", parts.join("."));
        if !out.contains(&p) {
            out.push(p);
        }
    };
    push(app_id);
    for m in &project.modules {
        if let Some(ns) = m.namespace() {
            push(&ns);
        }
    }
    out
}

// ---------- iOS ----------

/// Typ řádku `log stream --style compact` (`Df`, `E`, `F`, `I`, `Db`).
pub fn ios_log_level(line: &str) -> Option<Level> {
    // 2025-01-01 12:00:00.123 E  App[123:4567] [com.x:net] zpráva
    let mut it = line.split_whitespace();
    let (_date, _time, kind) = (it.next()?, it.next()?, it.next()?);
    Some(match kind {
        "F" | "Fa" => Level::Fatal,
        "E" => Level::Error,
        "Df" | "I" | "A" => Level::Info,
        "Db" => Level::Debug,
        _ => return None,
    })
}

/// Řádek, který na iOS znamená pád (Kotlin/Native i Swift).
pub fn is_ios_crash_line(line: &str) -> bool {
    line.contains("Uncaught Kotlin exception")
        || line.contains("Fatal error:")
        || line.contains("Terminating app due to uncaught exception")
        || line.contains("EXC_BAD_ACCESS")
        || line.contains("SIGABRT")
}

static XCCONFIG_VAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\$[({]([A-Za-z_][A-Za-z0-9_]*)(?::[^)}]*)?[)}]").unwrap());

/// Bundle ID aplikace ze statických souborů: PRODUCT_BUNDLE_IDENTIFIER z project.pbxproj,
/// s dosazenými proměnnými z `.xcconfig` (KMP šablona: `$(BUNDLE_ID)$(TEAM_ID)`).
pub fn static_bundle_id(project: &Project) -> Option<String> {
    for app in &project.ios_apps {
        let Some(x) = &app.pbxproj else { continue };
        let mut vars: std::collections::BTreeMap<String, String> = Default::default();
        let mut xcconfigs = Vec::new();
        vitals_core::project::walk_files(&project.root, &app.dir, &mut |rel| {
            if rel.extension().is_some_and(|e| e == "xcconfig") {
                xcconfigs.push(rel.to_path_buf());
            }
        });
        for f in xcconfigs {
            if let Some(text) = project.read_to_string(&f) {
                for l in text.lines() {
                    let l = l.split("//").next().unwrap_or("").trim();
                    if let Some((k, v)) = l.split_once('=') {
                        vars.insert(k.trim().to_string(), v.trim().to_string());
                    }
                }
            }
        }
        for s in x.setting_values("PRODUCT_BUNDLE_IDENTIFIER") {
            let v = s.value.trim_matches('"');
            if v.to_ascii_lowercase().contains("test") {
                continue;
            }
            let mut resolved = v.to_string();
            for _ in 0..3 {
                resolved = XCCONFIG_VAR
                    .replace_all(&resolved, |c: &regex::Captures| {
                        vars.get(&c[1]).cloned().unwrap_or_default()
                    })
                    .into_owned();
            }
            let resolved = resolved.trim_end_matches('.').to_string();
            if !resolved.is_empty() && !resolved.contains('$') {
                return Some(resolved);
            }
        }
    }
    None
}

/// Crash report z iOS (`.ips`, formát z iOS 15+/macOS 12+).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IosCrash {
    pub file: PathBuf,
    pub app: String,
    pub bundle_id: Option<String>,
    pub time: String,
    pub exception: String,
    pub reason: Option<String>,
    pub frames: Vec<IosFrame>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IosFrame {
    pub image: String,
    pub symbol: String,
    /// Kód aplikace (hlavní binárka nebo KMP framework).
    pub own: bool,
}

/// Rozparsuje `.ips`: první řádek je JSON hlavička, zbytek JSON tělo.
pub fn parse_ips(path: &Path, text: &str, own_images: &[String]) -> Option<IosCrash> {
    let (head, body) = text.split_once('\n')?;
    let head: serde_json::Value = serde_json::from_str(head).ok()?;
    let body: serde_json::Value = serde_json::from_str(body).ok()?;
    let app = head
        .get("app_name")
        .or_else(|| body.get("procName"))
        .and_then(|v| v.as_str())
        .unwrap_or("?")
        .to_string();
    let bundle_id = head
        .get("bundleID")
        .or_else(|| {
            body.get("bundleInfo")
                .and_then(|b| b.get("CFBundleIdentifier"))
        })
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let time = head
        .get("timestamp")
        .or_else(|| body.get("captureTime"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let exc = body.get("exception");
    let exception = [
        exc.and_then(|e| e.get("type")).and_then(|v| v.as_str()),
        exc.and_then(|e| e.get("signal")).and_then(|v| v.as_str()),
    ]
    .iter()
    .flatten()
    .copied()
    .collect::<Vec<_>>()
    .join(" ");
    let reason = body
        .get("termination")
        .and_then(|t| {
            t.get("indicator")
                .or_else(|| t.get("reasons").and_then(|r| r.get(0)))
        })
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or_else(|| {
            // Kotlin/Native a Swift fatalError: zpráva v asi (application specific info).
            body.get("asi").and_then(|a| a.as_object()).and_then(|o| {
                o.values()
                    .filter_map(|v| v.as_array())
                    .flatten()
                    .filter_map(|v| v.as_str())
                    .next()
                    .map(str::to_string)
            })
        });
    let images: Vec<String> = body
        .get("usedImages")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .map(|i| {
                    i.get("name")
                        .and_then(|n| n.as_str())
                        .unwrap_or("?")
                        .to_string()
                })
                .collect()
        })
        .unwrap_or_default();
    let frames_json = body
        .get("lastExceptionBacktrace")
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty())
        .cloned()
        .or_else(|| {
            let idx = body
                .get("faultingThread")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            body.get("threads")
                .and_then(|t| t.get(idx))
                .and_then(|t| t.get("frames"))
                .and_then(|f| f.as_array())
                .cloned()
        })
        .unwrap_or_default();
    let frames = frames_json
        .iter()
        .map(|f| {
            let image = f
                .get("imageIndex")
                .and_then(|i| i.as_u64())
                .and_then(|i| images.get(i as usize))
                .cloned()
                .unwrap_or_else(|| "?".into());
            let symbol = f
                .get("symbol")
                .and_then(|s| s.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| {
                    format!(
                        "+{}",
                        f.get("imageOffset").and_then(|o| o.as_u64()).unwrap_or(0)
                    )
                });
            // Debug build z Xcode 16+ má kód aplikace v `<App>.debug.dylib` (ENABLE_DEBUG_DYLIB).
            let base = image.strip_suffix(".debug.dylib").unwrap_or(&image);
            let own = own_images.iter().any(|o| o == base) || base == app;
            IosFrame { image, symbol, own }
        })
        .collect();
    Some(IosCrash {
        file: path.to_path_buf(),
        app,
        bundle_id,
        time,
        exception,
        reason,
        frames,
    })
}

/// Složka s crash reporty (simulátor je ukládá na Macu).
pub fn diagnostic_reports_dir() -> Option<PathBuf> {
    std::env::var_os("VITALS_DIAGNOSTIC_REPORTS")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .map(|h| PathBuf::from(h).join("Library/Logs/DiagnosticReports"))
        })
}

/// Crash reporty aplikace (od nejnovějšího).
pub fn ios_crashes(
    dir: &Path,
    app_name: Option<&str>,
    bundle_id: Option<&str>,
    own_images: &[String],
) -> Vec<IosCrash> {
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "ips"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    files
        .into_iter()
        .take(200)
        .filter_map(|(_, f)| {
            let text = std::fs::read_to_string(&f).ok()?;
            let c = parse_ips(&f, &text, own_images)?;
            let by_bundle = bundle_id.is_some() && c.bundle_id.as_deref() == bundle_id;
            let by_name = app_name.is_some_and(|n| c.app == n);
            (by_bundle || by_name).then_some(c)
        })
        .collect()
}

/// Názvy frameworků z KMP modulů (`baseName = "Shared"`), aby se jejich rámce zvýraznily.
pub fn kmp_framework_names(project: &Project) -> Vec<String> {
    static BASE_NAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"\bbaseName\s*=\s*"([^"]+)""#).unwrap());
    let mut out = Vec::new();
    for m in project.multiplatform_modules() {
        if let Some(s) = &m.script {
            for c in BASE_NAME.captures_iter(&s.code) {
                out.push(c[1].to_string());
            }
        }
        if let Some(last) = m.path.rsplit(':').next() {
            if !last.is_empty() {
                out.push(last.to_string());
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_threadtime() {
        let l = LogcatLine::parse(
            "12-01 19:45:01.123  4321  4321 E AndroidRuntime: FATAL EXCEPTION: main",
        )
        .unwrap();
        assert_eq!(l.pid, 4321);
        assert_eq!(l.level, Level::Error);
        assert_eq!(l.tag, "AndroidRuntime");
        assert!(l.starts_crash());
        let l = LogcatLine::parse("12-01 19:45:01.123  1000  1200 I ActivityManager: Process com.example.app (pid 4321) has died: fg TOP").unwrap();
        assert!(is_system_line_about(&l, "com.example.app"));
        assert!(LogcatLine::parse("--------- beginning of crash").is_none());
    }

    const CRASH: &str = "--------- beginning of crash
12-01 19:40:00.000  1111  1111 E AndroidRuntime: FATAL EXCEPTION: main
12-01 19:40:00.000  1111  1111 E AndroidRuntime: Process: com.other.app, PID: 1111
12-01 19:40:00.000  1111  1111 E AndroidRuntime: java.lang.RuntimeException: cizí
12-01 19:45:01.123  4321  4321 E AndroidRuntime: FATAL EXCEPTION: main
12-01 19:45:01.123  4321  4321 E AndroidRuntime: Process: com.example.app.debug, PID: 4321
12-01 19:45:01.123  4321  4321 E AndroidRuntime: java.lang.IllegalStateException: Boom
12-01 19:45:01.123  4321  4321 E AndroidRuntime: \tat com.example.app.MainViewModel.load(MainViewModel.kt:42)
12-01 19:45:01.123  4321  4321 E AndroidRuntime: \tat android.os.Handler.dispatchMessage(Handler.java:106)
12-01 19:45:01.123  4321  4321 E AndroidRuntime: Caused by: java.io.IOException: offline
";

    #[test]
    fn android_crash_buffer() {
        let c = parse_android_crashes(CRASH, "com.example.app.debug");
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].title, "java.lang.IllegalStateException: Boom");
        assert_eq!(c[0].lines.len(), 6);
        assert!(!c[0].native);
        let pk = vec!["com.example.app.".to_string()];
        assert!(is_own_frame(&c[0].lines[3], &pk));
        assert!(!is_own_frame(&c[0].lines[4], &pk));
    }

    #[test]
    fn levels() {
        assert_eq!(Level::parse("w").unwrap(), Level::Warn);
        assert_eq!(Level::parse("error").unwrap(), Level::Error);
        assert!(Level::parse("x").is_err());
        assert_eq!(
            ios_log_level("2025-01-01 12:00:00.123 E  App[1:2] x"),
            Some(Level::Error)
        );
        assert_eq!(
            ios_log_level("2025-01-01 12:00:00.123 Df App[1:2] x"),
            Some(Level::Info)
        );
    }

    #[test]
    fn ips_report() {
        let head = r#"{"app_name":"iosApp","timestamp":"2026-12-01 19:45:01.00 +0100","bundleID":"com.example.iosApp","name":"iosApp"}"#;
        let body = r#"{"procName":"iosApp","exception":{"type":"EXC_CRASH","signal":"SIGABRT"},"asi":{"libsystem_c.dylib":["abort() called"]},"faultingThread":0,"usedImages":[{"name":"libsystem_kernel.dylib"},{"name":"ComposeApp"},{"name":"iosApp"}],"threads":[{"frames":[{"imageIndex":0,"symbol":"__pthread_kill"},{"imageIndex":1,"symbol":"kfun:com.example.Greeting#greet(){}kotlin.String"},{"imageIndex":2,"imageOffset":1234}]}]}"#;
        let text = format!("{head}\n{body}");
        let c = parse_ips(Path::new("x.ips"), &text, &["ComposeApp".to_string()]).unwrap();
        assert_eq!(c.app, "iosApp");
        assert_eq!(c.exception, "EXC_CRASH SIGABRT");
        assert_eq!(c.reason.as_deref(), Some("abort() called"));
        assert_eq!(c.frames.len(), 3);
        assert!(!c.frames[0].own);
        assert!(c.frames[1].own);
        assert!(c.frames[2].own);
    }

    /// Skutečný pád z e2e (Xcode 16, debug build): kód aplikace je ve `VitalsE2E.debug.dylib`.
    #[test]
    fn ips_debug_dylib_frames_are_own() {
        let head = r#"{"app_name":"VitalsE2E","timestamp":"2026-12-01 20:22:33.00 +0000","bundleID":"dev.vitals.e2e.ios","name":"VitalsE2E"}"#;
        let body = r#"{"procName":"VitalsE2E","exception":{"type":"EXC_BREAKPOINT","signal":"SIGTRAP"},"faultingThread":0,"usedImages":[{"name":"libswiftCore.dylib"},{"name":"VitalsE2E.debug.dylib"},{"name":"SwiftUI"}],"threads":[{"frames":[{"imageIndex":0,"symbol":"_assertionFailure(_:_:file:line:flags:)"},{"imageIndex":1,"symbol":"static Crasher.crash()"},{"imageIndex":2,"symbol":"static App.main()"}]}]}"#;
        let text = format!("{head}\n{body}");
        let c = parse_ips(Path::new("x.ips"), &text, &["VitalsE2E".to_string()]).unwrap();
        let own: Vec<bool> = c.frames.iter().map(|f| f.own).collect();
        assert_eq!(own, [false, true, false]);
        // Bez názvu procesu v own_images rozhodne název aplikace z reportu.
        let c = parse_ips(Path::new("x.ips"), &text, &[]).unwrap();
        assert!(c.frames[1].own);
    }
}
