//! Statické čtení Gradle souborů: `gradle.properties`, wrapper, version catalog,
//! `settings.gradle(.kts)` a heuristické procházení `build.gradle(.kts)`.

pub mod buildscript;
pub mod catalog;
pub mod properties;
pub mod settings;

pub use buildscript::{BuildScript, DeclaredDependency, DependencyNotation};
pub use catalog::{CatalogLibrary, CatalogPlugin, VersionCatalog};
pub use properties::Properties;
pub use settings::Settings;

use crate::version::Version;

/// Z `distributionUrl` ve `gradle-wrapper.properties` vytáhne verzi Gradle.
pub fn wrapper_gradle_version(props: &Properties) -> Option<Version> {
    let url = props.get("distributionUrl")?;
    let file = url.rsplit('/').next()?;
    let rest = file.strip_prefix("gradle-")?;
    let ver = rest
        .strip_suffix("-bin.zip")
        .or_else(|| rest.strip_suffix("-all.zip"))?;
    Version::parse(ver)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapper_version() {
        let p = Properties::parse(
            "distributionUrl=https\\://services.gradle.org/distributions/gradle-8.10.2-bin.zip\n",
        );
        assert_eq!(wrapper_gradle_version(&p).unwrap().to_string(), "8.10.2");
    }
}
