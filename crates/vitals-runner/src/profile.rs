//! `vitals build --profile`: kolik trvaly jednotlivé tasky a co build zpomaluje.
//!
//! Do Gradle se přidá init skript, který přes `BuildEventsListenerRegistry` (funguje
//! i s configuration cache) zapíše každý dokončený task: cestu, začátek, konec a výsledek.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use vitals_core::Project;

/// Init skript pro Gradle 6.1+ (Groovy, aby nepotřeboval kompilaci Kotlin DSL).
pub const INIT_SCRIPT: &str = r#"// Vytvořeno nástrojem Vitals (vitals build --profile).
import javax.inject.Inject
import org.gradle.api.provider.Property
import org.gradle.api.services.BuildService
import org.gradle.api.services.BuildServiceParameters
import org.gradle.build.event.BuildEventsListenerRegistry
import org.gradle.tooling.events.FinishEvent
import org.gradle.tooling.events.OperationCompletionListener
import org.gradle.tooling.events.task.TaskFailureResult
import org.gradle.tooling.events.task.TaskFinishEvent
import org.gradle.tooling.events.task.TaskSkippedResult
import org.gradle.tooling.events.task.TaskSuccessResult

abstract class VitalsProfileService implements BuildService<VitalsProfileService.Params>, OperationCompletionListener {
    interface Params extends BuildServiceParameters {
        Property<String> getOut()
    }

    @Override
    void onFinish(FinishEvent event) {
        if (!(event instanceof TaskFinishEvent)) return
        def r = event.result
        String outcome
        if (r instanceof TaskSkippedResult) outcome = "SKIPPED"
        else if (r instanceof TaskFailureResult) outcome = "FAILED"
        else if (r instanceof TaskSuccessResult) outcome = r.fromCache ? "FROM-CACHE" : (r.upToDate ? "UP-TO-DATE" : "EXECUTED")
        else outcome = "UNKNOWN"
        def line = "${event.descriptor.taskPath}\t${r.startTime}\t${r.endTime}\t${outcome}\n"
        synchronized (VitalsProfileService) {
            new File(parameters.out.get()).append(line)
        }
    }
}

abstract class VitalsProfilePlugin implements Plugin<Gradle> {
    @Inject
    abstract BuildEventsListenerRegistry getRegistry()

    void apply(Gradle gradle) {
        def out = System.getenv("VITALS_PROFILE_OUT")
        if (out == null) return
        def service = gradle.sharedServices.registerIfAbsent("vitalsProfile", VitalsProfileService) {
            it.parameters.out.set(out)
        }
        registry.onTaskCompletion(service)
    }
}

apply plugin: VitalsProfilePlugin
"#;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskTiming {
    pub path: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub outcome: String,
}

impl TaskTiming {
    pub fn duration_ms(&self) -> u64 {
        self.end_ms.saturating_sub(self.start_ms)
    }

    /// Název tasku bez modulu (`:shared:compileKotlinIosArm64` → `compileKotlinIosArm64`).
    pub fn name(&self) -> &str {
        self.path.rsplit(':').next().unwrap_or(&self.path)
    }

    pub fn executed(&self) -> bool {
        self.outcome == "EXECUTED" || self.outcome == "FAILED"
    }
}

pub fn parse_timings(text: &str) -> Vec<TaskTiming> {
    text.lines()
        .filter_map(|l| {
            let mut p = l.split('\t');
            Some(TaskTiming {
                path: p.next()?.to_string(),
                start_ms: p.next()?.trim().parse().ok()?,
                end_ms: p.next()?.trim().parse().ok()?,
                outcome: p.next()?.trim().to_string(),
            })
        })
        .collect()
}

/// Druh práce, podle kterého se tasky sčítají.
pub fn category(name: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    if n.starts_with("kapt") || n.contains("kaptgenerate") {
        "kapt"
    } else if n.starts_with("ksp") {
        "KSP"
    } else if n.starts_with("link")
        && (n.contains("framework") || n.contains("executable") || n.contains("test"))
    {
        "linkování Kotlin/Native"
    } else if n.starts_with("compilekotlinios")
        || n.starts_with("compilekotlinmacos")
        || n.starts_with("compilekotlinwatchos")
        || n.starts_with("compilekotlintvos")
        || n.contains("klibrary")
    {
        "kompilace Kotlin/Native"
    } else if n.starts_with("compile") && n.contains("kotlin") {
        "kompilace Kotlin (JVM/Android)"
    } else if n.starts_with("compile") && n.contains("java") {
        "kompilace Java"
    } else if n.contains("lint") {
        "Android Lint"
    } else if n.contains("dex") || n.contains("minify") || n.contains("r8") {
        "dex a R8"
    } else if n.contains("resources")
        || n.contains("res") && n.starts_with("merge")
        || n.starts_with("process") && n.contains("res")
    {
        "resources"
    } else if n.starts_with("test") || n.ends_with("test") || n.contains("unittest") {
        "testy"
    } else if n.contains("cinterop") || n.contains("commonize") {
        "cinterop a commonizer"
    } else if n.contains("syncframework")
        || n.contains("embedandsign")
        || n.contains("xcframework")
        || n.contains("podinstall")
        || n.contains("podgen")
    {
        "iOS framework a CocoaPods"
    } else if n.contains("compose") && n.contains("resource") {
        "Compose resources"
    } else {
        "ostatní"
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    /// Čas od spuštění Gradle do konce (ms).
    pub total_ms: u64,
    /// Od spuštění do prvního tasku: start daemonu a konfigurace (ms).
    pub configuration_ms: u64,
    pub tasks: Vec<TaskTiming>,
    pub label: String,
    pub timestamp: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Tip {
    pub message: String,
    pub fix: String,
}

impl Profile {
    pub fn new(tasks: Vec<TaskTiming>, launched_ms: u64, total_ms: u64, label: &str) -> Profile {
        let first = tasks.iter().map(|t| t.start_ms).min();
        let configuration_ms = first
            .map(|f| f.saturating_sub(launched_ms))
            .unwrap_or(total_ms)
            .min(total_ms);
        Profile {
            total_ms,
            configuration_ms,
            tasks,
            label: label.to_string(),
            timestamp: launched_ms / 1000,
        }
    }

    pub fn count(&self, outcome: &str) -> usize {
        self.tasks.iter().filter(|t| t.outcome == outcome).count()
    }

    /// Nejpomalejší provedené tasky.
    pub fn slowest(&self, n: usize) -> Vec<&TaskTiming> {
        let mut v: Vec<&TaskTiming> = self
            .tasks
            .iter()
            .filter(|t| t.executed() && t.duration_ms() >= 10)
            .collect();
        v.sort_by_key(|t| std::cmp::Reverse(t.duration_ms()));
        v.truncate(n);
        v
    }

    /// Součet času provedených tasků podle druhu práce (od největšího).
    pub fn by_category(&self) -> Vec<(&'static str, u64, usize)> {
        let mut map: BTreeMap<&'static str, (u64, usize)> = BTreeMap::new();
        for t in self.tasks.iter().filter(|t| t.executed()) {
            let e = map.entry(category(t.name())).or_default();
            e.0 += t.duration_ms();
            e.1 += 1;
        }
        let mut v: Vec<_> = map.into_iter().map(|(k, (ms, n))| (k, ms, n)).collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1));
        v
    }

    fn category_ms(&self, cat: &str) -> u64 {
        self.by_category()
            .iter()
            .find(|c| c.0 == cat)
            .map(|c| c.1)
            .unwrap_or(0)
    }

    /// Celkový čas práce tasků (součet, při paralelním buildu víc než wall time).
    pub fn work_ms(&self) -> u64 {
        self.tasks
            .iter()
            .filter(|t| t.executed())
            .map(|t| t.duration_ms())
            .sum()
    }

    /// Rady, jak build zrychlit.
    pub fn tips(&self, project: &Project) -> Vec<Tip> {
        let mut tips = Vec::new();
        let props = project.gradle_properties.as_ref().map(|p| &p.value);
        let flag = |k: &str| props.and_then(|p| p.get_bool(k));
        let work = self.work_ms().max(1);
        let executed = self.tasks.iter().filter(|t| t.executed()).count();
        let secs = |ms: u64| format!("{:.1} s", ms as f64 / 1000.0);

        let cc = flag("org.gradle.configuration-cache") == Some(true)
            || flag("org.gradle.unsafe.configuration-cache") == Some(true);
        if !cc && self.configuration_ms >= 3000 && self.configuration_ms * 4 >= self.total_ms {
            tips.push(Tip {
                message: format!(
                    "Start a konfigurace trvaly {} ({} % buildu).",
                    secs(self.configuration_ms),
                    self.configuration_ms * 100 / self.total_ms.max(1)
                ),
                fix: "Zapni configuration cache (`org.gradle.configuration-cache=true`, umí to `vitals check --fix`). Další buildy pak konfiguraci přeskočí.".into(),
            });
        }
        if flag("org.gradle.caching") != Some(true) && executed >= 10 {
            tips.push(Tip {
                message: format!("Build cache je vypnutá a provedlo se {executed} tasků."),
                fix: "Zapni `org.gradle.caching=true`: výstupy tasků se pak znovu použijí i po `clean` nebo přepnutí větve.".into(),
            });
        }
        let modules_with_work = {
            let mut m: Vec<&str> = self
                .tasks
                .iter()
                .filter(|t| t.executed())
                .map(|t| t.path.rsplit_once(':').map(|x| x.0).unwrap_or(""))
                .collect();
            m.sort();
            m.dedup();
            m.len()
        };
        if flag("org.gradle.parallel") != Some(true) && modules_with_work >= 3 {
            tips.push(Tip {
                message: format!(
                    "Pracovalo se v {modules_with_work} modulech, ale paralelní build je vypnutý."
                ),
                fix: "Zapni `org.gradle.parallel=true`, nezávislé moduly se pak staví současně."
                    .into(),
            });
        }
        let kapt = self.category_ms("kapt");
        if kapt * 10 >= work && kapt >= 2000 {
            tips.push(Tip {
                message: format!("kapt zabral {} ({} % práce).", secs(kapt), kapt * 100 / work),
                fix: "Přejdi na KSP (Room, Hilt, Moshi, Glide ho podporují): bývá až 2× rychlejší a nepotřebuje generovat Java stuby.".into(),
            });
        }
        let link = self.category_ms("linkování Kotlin/Native");
        if link * 4 >= work && link >= 5000 {
            let release_link = self
                .tasks
                .iter()
                .any(|t| t.executed() && t.name().starts_with("linkRelease"));
            let mut fix = String::from("Pro vývoj stav jen framework pro simulátor: `vitals run ios` linkuje jen debug pro jednu architekturu, kdežto `assemble` linkuje všechny iOS targety v debug i release.");
            if release_link {
                fix.push_str(" Build linkoval i release frameworky, ty jsou výrazně pomalejší a při vývoji nejsou potřeba.");
            }
            tips.push(Tip {
                message: format!(
                    "Linkování Kotlin/Native frameworků trvalo {} ({} % práce).",
                    secs(link),
                    link * 100 / work
                ),
                fix,
            });
        }
        let x64 = self
            .tasks
            .iter()
            .filter(|t| t.executed() && t.name().to_ascii_lowercase().contains("iosx64"))
            .map(|t| t.duration_ms())
            .sum::<u64>();
        if x64 >= 3000 {
            tips.push(Tip {
                message: format!("Target iosX64 (Intel simulátor) stál {}.", secs(x64)),
                fix: "Na Macu s Apple Silicon ho nepotřebuješ: odeber `iosX64()` z build skriptu, pokud ho nevyžaduje CI na Intelu.".into(),
            });
        }
        let lint = self.category_ms("Android Lint");
        if lint >= 5000 && lint * 5 >= work {
            tips.push(Tip {
                message: format!("Android Lint v buildu zabral {}.", secs(lint)),
                fix: "Release build spouští lintVital. Lint pouštěj zvlášť (`vitals lint android`, v CI), v buildu ho vypneš přes `lint { checkReleaseBuilds = false }`.".into(),
            });
        }
        if flag("android.enableJetifier") == Some(true) {
            tips.push(Tip {
                message: "Jetifier je zapnutý (android.enableJetifier=true).".into(),
                fix: "Jetifier přepisuje každou knihovnu při změně závislostí. Když ho žádná závislost nepotřebuje, smaž ho.".into(),
            });
        }
        if let Some(mb) = props
            .and_then(|p| p.get("org.gradle.jvmargs"))
            .and_then(vitals_core::gradle::properties::xmx_megabytes)
        {
            if mb < 2048 {
                tips.push(Tip {
                    message: format!("Gradle daemon má jen {mb} MB haldy."),
                    fix: "Nastav `org.gradle.jvmargs=-Xmx4g` (umí `vitals check --fix`), s malou haldou Gradle často uklízí paměť.".into(),
                });
            }
        } else if props.and_then(|p| p.get("org.gradle.jvmargs")).is_none() {
            tips.push(Tip {
                message: "Gradle daemon běží s výchozí haldou 512 MB.".into(),
                fix: "Nastav `org.gradle.jvmargs=-Xmx4g` (umí `vitals check --fix`).".into(),
            });
        }
        let up = self.count("UP-TO-DATE") + self.count("FROM-CACHE");
        if executed > 20 && up * 10 < executed {
            tips.push(Tip {
                message: "Skoro všechny tasky se provedly znovu.".into(),
                fix: "To je normální po `clean` nebo změně verzí. Pusť `vitals build --profile` ještě jednou: druhý běh ukáže, jak rychlý je inkrementální build.".into(),
            });
        }
        tips
    }
}

/// Uloží profil a vrátí předchozí profil se stejným příkazem (pro srovnání).
pub fn save(root: &Path, profile: &Profile) -> Option<Profile> {
    let dir = crate::gradle::vitals_dir(root, "profile").ok()?;
    let mut previous: Vec<(u64, std::path::PathBuf)> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| {
            let stem = e
                .path()
                .file_stem()?
                .to_string_lossy()
                .parse::<u64>()
                .ok()?;
            Some((stem, e.path()))
        })
        .collect();
    previous.sort();
    let prev = previous
        .iter()
        .rev()
        .filter_map(|(_, p)| std::fs::read_to_string(p).ok())
        .filter_map(|t| serde_json::from_str::<Profile>(&t).ok())
        .find(|p| p.label == profile.label);
    // Nech posledních 20 profilů.
    for (_, p) in previous.iter().rev().skip(19) {
        let _ = std::fs::remove_file(p);
    }
    if let Ok(t) = serde_json::to_string(profile) {
        let _ = std::fs::write(dir.join(format!("{}.json", profile.timestamp)), t);
    }
    prev
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(path: &str, start: u64, end: u64, outcome: &str) -> TaskTiming {
        TaskTiming {
            path: path.into(),
            start_ms: start,
            end_ms: end,
            outcome: outcome.into(),
        }
    }

    #[test]
    fn parses_tsv() {
        let v = parse_timings(":app:compileDebugKotlin\t1000\t4000\tEXECUTED\n:app:preBuild\t900\t901\tUP-TO-DATE\nnesmysl\n");
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].duration_ms(), 3000);
        assert_eq!(v[0].name(), "compileDebugKotlin");
    }

    #[test]
    fn categories() {
        assert_eq!(category("kaptDebugKotlin"), "kapt");
        assert_eq!(category("kspDebugKotlin"), "KSP");
        assert_eq!(
            category("linkDebugFrameworkIosArm64"),
            "linkování Kotlin/Native"
        );
        assert_eq!(
            category("compileKotlinIosSimulatorArm64"),
            "kompilace Kotlin/Native"
        );
        assert_eq!(
            category("compileDebugKotlinAndroid"),
            "kompilace Kotlin (JVM/Android)"
        );
        assert_eq!(category("lintVitalAnalyzeRelease"), "Android Lint");
        assert_eq!(category("mergeDebugResources"), "resources");
        assert_eq!(category("testDebugUnitTest"), "testy");
    }

    #[test]
    fn profile_and_tips() {
        let tasks = vec![
            t(
                ":shared:linkReleaseFrameworkIosArm64",
                10_000,
                40_000,
                "EXECUTED",
            ),
            t(":shared:compileKotlinIosX64", 10_000, 15_000, "EXECUTED"),
            t(":app:kaptDebugKotlin", 10_000, 14_000, "EXECUTED"),
            t(":app:preBuild", 10_000, 10_001, "UP-TO-DATE"),
        ];
        let p = Profile::new(tasks, 0, 45_000, "build");
        assert_eq!(p.configuration_ms, 10_000);
        assert_eq!(p.slowest(1)[0].name(), "linkReleaseFrameworkIosArm64");
        assert_eq!(p.by_category()[0].0, "linkování Kotlin/Native");
        let project = Project::load(
            &std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/no-ui"),
        )
        .unwrap();
        let tips = p.tips(&project);
        let text: Vec<&str> = tips.iter().map(|t| t.message.as_str()).collect();
        assert!(text.iter().any(|m| m.contains("Linkování")), "{text:?}");
        assert!(text.iter().any(|m| m.contains("iosX64")), "{text:?}");
        assert!(text.iter().any(|m| m.contains("kapt")), "{text:?}");
    }
}
