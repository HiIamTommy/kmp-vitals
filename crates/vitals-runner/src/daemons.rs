//! `vitals daemons`: běžící Gradle a Kotlin daemony.

use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DaemonKind {
    Gradle,
    Kotlin,
}

impl DaemonKind {
    pub fn label(self) -> &'static str {
        match self {
            DaemonKind::Gradle => "Gradle",
            DaemonKind::Kotlin => "Kotlin",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Daemon {
    pub pid: u32,
    pub kind: DaemonKind,
    pub version: Option<String>,
    /// Skutečně použitá paměť (RSS / working set) v MB, pokud ji systém řekl.
    pub memory_mb: Option<u64>,
    /// Maximální halda z `-Xmx` v MB.
    pub max_heap_mb: Option<u64>,
}

const GRADLE_MAIN: &str = "org.gradle.launcher.daemon.bootstrap.GradleDaemon";
const KOTLIN_MAIN: &str = "org.jetbrains.kotlin.daemon.KotlinCompileDaemon";

static XMX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-Xmx(\d+)([gGmMkK])\b").unwrap());
static GRADLE_VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"org\.gradle\.launcher\.daemon\.bootstrap\.GradleDaemon\s+(\d+\.\d+(?:\.\d+)?(?:-[\w.\-]+)?)").unwrap()
});
static GRADLE_VERSION_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"gradle-launcher-(\d+\.\d+(?:\.\d+)?)\.jar").unwrap());
static KOTLIN_VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"kotlin-(?:daemon|compiler-embeddable|compiler)-(\d+\.\d+\.\d+(?:-[\w.]+)?)\.jar")
        .unwrap()
});

fn xmx_mb(cmdline: &str) -> Option<u64> {
    let c = XMX.captures_iter(cmdline).last()?;
    let n: u64 = c[1].parse().ok()?;
    Some(match &c[2] {
        "g" | "G" => n * 1024,
        "m" | "M" => n,
        _ => n / 1024,
    })
}

/// Rozpozná daemon z příkazové řádky procesu.
pub fn classify(pid: u32, memory_mb: Option<u64>, cmdline: &str) -> Option<Daemon> {
    // Jen skutečné JVM procesy. Shell nebo grep, který má název třídy v argumentech,
    // nesmí skončit v seznamu (a hlavně ne v `daemons stop --all`).
    if !is_java_process(cmdline) || pid == std::process::id() {
        return None;
    }
    let kind = if cmdline.contains(GRADLE_MAIN) {
        DaemonKind::Gradle
    } else if cmdline.contains(KOTLIN_MAIN) {
        DaemonKind::Kotlin
    } else {
        return None;
    };
    let version = match kind {
        DaemonKind::Gradle => GRADLE_VERSION
            .captures(cmdline)
            .or_else(|| GRADLE_VERSION_PATH.captures(cmdline))
            .map(|c| c[1].to_string()),
        DaemonKind::Kotlin => KOTLIN_VERSION.captures(cmdline).map(|c| c[1].to_string()),
    };
    Some(Daemon {
        pid,
        kind,
        version,
        memory_mb,
        max_heap_mb: xmx_mb(cmdline),
    })
}

/// První token příkazové řádky je `java` / `java.exe` (případně s cestou, i v uvozovkách).
fn is_java_process(cmdline: &str) -> bool {
    let trimmed = cmdline.trim_start();
    let exe = if let Some(rest) = trimmed.strip_prefix('"') {
        rest.split('"').next().unwrap_or("")
    } else {
        trimmed.split_whitespace().next().unwrap_or("")
    };
    let name = exe
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(exe)
        .to_ascii_lowercase();
    matches!(name.as_str(), "java" | "java.exe" | "javaw.exe")
}

/// Rozparsuje výstup `ps -eo pid=,rss=,args=` (RSS v kB).
pub fn parse_ps(output: &str) -> Vec<Daemon> {
    output
        .lines()
        .filter_map(|line| {
            let mut it = line.split_whitespace();
            let pid: u32 = it.next()?.parse().ok()?;
            let rss_kb: Option<u64> = it.next()?.parse().ok();
            let rest = it.collect::<Vec<_>>().join(" ");
            classify(pid, rss_kb.map(|k| k / 1024), &rest)
        })
        .collect()
}

/// Rozparsuje CSV z PowerShellu: `"ProcessId","WorkingSetSize","CommandLine"` (bajty).
pub fn parse_windows_csv(output: &str) -> Vec<Daemon> {
    output
        .lines()
        .filter_map(|line| {
            let fields = split_csv_line(line);
            if fields.len() < 3 {
                return None;
            }
            let pid: u32 = fields[0].parse().ok()?;
            let ws: Option<u64> = fields[1].parse().ok();
            classify(pid, ws.map(|b| b / 1024 / 1024), &fields[2])
        })
        .collect()
}

fn split_csv_line(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

/// Najde běžící Gradle a Kotlin daemony na tomto počítači.
pub fn list_daemons() -> Result<Vec<Daemon>, String> {
    if cfg!(windows) {
        let out = Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Get-CimInstance Win32_Process -Filter \"Name like 'java%'\" | Select-Object ProcessId,WorkingSetSize,CommandLine | ConvertTo-Csv -NoTypeInformation",
            ])
            .output()
            .map_err(|e| format!("nejde spustit powershell: {e}"))?;
        Ok(parse_windows_csv(&String::from_utf8_lossy(&out.stdout)))
    } else {
        let out = Command::new("ps")
            .args(["-eo", "pid=,rss=,args="])
            .output()
            .map_err(|e| format!("nejde spustit ps: {e}"))?;
        Ok(parse_ps(&String::from_utf8_lossy(&out.stdout)))
    }
}

/// Ukončí proces daemonu natvrdo (po `gradlew --stop` zbývají jen daemony jiných verzí Gradle).
pub fn kill(pid: u32) -> Result<(), String> {
    let status = if cfg!(windows) {
        Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/F"])
            .output()
    } else {
        Command::new("kill").arg(pid.to_string()).output()
    }
    .map_err(|e| format!("nejde ukončit proces {pid}: {e}"))?;
    if status.status.success() {
        Ok(())
    } else {
        Err(format!(
            "proces {pid} nejde ukončit: {}",
            String::from_utf8_lossy(&status.stderr).trim()
        ))
    }
}

/// `gradlew --stop` v projektu (zastaví daemony stejné verze Gradle jako wrapper).
pub fn gradle_stop(root: &Path) -> Result<bool, crate::RunError> {
    let mut cmd = crate::gradle::gradle_command(root, &["--stop".to_string()])?;
    let out = cmd.output().map_err(|source| crate::RunError::Spawn {
        cmd: "gradlew".into(),
        source,
    })?;
    Ok(out.status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ps_output() {
        let ps = "\
  101  2048 /usr/bin/zsh
  102  2048 bash -c grep org.gradle.launcher.daemon.bootstrap.GradleDaemon 8.10.2
 4242 812000 /opt/jdk/bin/java -XX:MaxMetaspaceSize=384m -Xmx4g -Dfile.encoding=UTF-8 -cp /home/me/.gradle/wrapper/dists/gradle-8.10.2-bin/x/gradle-8.10.2/lib/gradle-launcher-8.10.2.jar org.gradle.launcher.daemon.bootstrap.GradleDaemon 8.10.2
 5151 400000 /opt/jdk/bin/java -cp /home/me/.gradle/caches/modules-2/kotlin-compiler-embeddable-2.1.0.jar:/x/kotlin-daemon-2.1.0.jar -Xmx2048m org.jetbrains.kotlin.daemon.KotlinCompileDaemon --daemon-runFilesPath /tmp
";
        let d = parse_ps(ps);
        assert_eq!(d.len(), 2, "{d:?}");
        assert_eq!(d[0].pid, 4242);
        assert_eq!(d[0].kind, DaemonKind::Gradle);
        assert_eq!(d[0].version.as_deref(), Some("8.10.2"));
        assert_eq!(d[0].memory_mb, Some(792));
        assert_eq!(d[0].max_heap_mb, Some(4096));
        assert_eq!(d[1].kind, DaemonKind::Kotlin);
        assert_eq!(d[1].version.as_deref(), Some("2.1.0"));
        assert_eq!(d[1].max_heap_mb, Some(2048));
    }

    #[test]
    fn parses_windows_csv() {
        let csv = r#""ProcessId","WorkingSetSize","CommandLine"
"9000","1073741824","""C:\Program Files\Java\bin\java.exe"" -Xmx2g org.gradle.launcher.daemon.bootstrap.GradleDaemon 8.11.1"
"9100","1000",""
"#;
        let d = parse_windows_csv(csv);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].pid, 9000);
        assert_eq!(d[0].memory_mb, Some(1024));
        assert_eq!(d[0].version.as_deref(), Some("8.11.1"));
    }
}
