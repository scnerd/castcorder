//! The update track (docs/release.md, "Beta track"): stable releases only,
//! or nightly betas too. The choice is saved in the app's data folder; with
//! betas on, the app reads the stable and the beta manifest and takes the
//! newer of the two, so a beta user moves on to a stable release once it
//! passes their beta (`0.1.4-beta.N` < `0.1.4`).

use std::io;
use std::path::Path;

use semver::Version;

/// The file in the app's data folder; it holds `beta` while betas are on.
pub const FILE: &str = "update-track";

/// Whether beta updates are on (off when never chosen or unreadable).
pub fn beta_on(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join(FILE)).is_ok_and(|t| t.trim() == "beta")
}

/// Save the choice.
pub fn save(dir: &Path, beta: bool) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{FILE}.tmp"));
    std::fs::write(&tmp, if beta { "beta\n" } else { "stable\n" })?;
    std::fs::rename(tmp, dir.join(FILE))
}

/// Whether `version` is a pre-release (a beta), e.g. `0.1.4-beta.202612060300`.
pub fn is_beta(version: &str) -> bool {
    Version::parse(version).is_ok_and(|v| !v.pre.is_empty())
}

/// Of two updates found (by version), the one to take: the newer by semver,
/// the stable one on a tie; one whose version does not parse loses.
pub fn newer<T>(stable: Option<(String, T)>, beta: Option<(String, T)>) -> Option<(String, T)> {
    match (stable, beta) {
        (Some(s), Some(b)) => match (Version::parse(&s.0), Version::parse(&b.0)) {
            (Ok(sv), Ok(bv)) if bv > sv => Some(b),
            (Err(_), Ok(_)) => Some(b),
            _ => Some(s),
        },
        (s, b) => s.or(b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_is_saved_and_defaults_to_stable() {
        let dir = std::env::temp_dir().join(format!("castcorder-track-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!beta_on(&dir), "stable until chosen");
        save(&dir, true).unwrap();
        assert!(beta_on(&dir));
        save(&dir, false).unwrap();
        assert!(!beta_on(&dir));
        std::fs::write(dir.join(FILE), "garbage").unwrap();
        assert!(!beta_on(&dir), "unreadable is stable");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn betas_sort_between_releases() {
        let v = |s: &str| Version::parse(s).unwrap();
        assert!(v("0.1.3") < v("0.1.4-beta.202612060300"));
        assert!(v("0.1.4-beta.202612060300") < v("0.1.4-beta.202612070300"));
        assert!(v("0.1.4-beta.202612070300") < v("0.1.4"));
        assert!(is_beta("0.1.4-beta.202612060300"));
        assert!(!is_beta("0.1.4"));
        assert!(!is_beta("nonsense"));
    }

    #[test]
    fn the_newer_update_wins() {
        let s = |v: &str| Some((v.to_string(), "stable"));
        let b = |v: &str| Some((v.to_string(), "beta"));
        let pick = |x, y| newer(x, y).map(|(_, which)| which);
        // A beta past the last release.
        assert_eq!(pick(s("0.1.3"), b("0.1.4-beta.202612060300")), Some("beta"));
        // The release that follows a beta.
        assert_eq!(
            pick(s("0.1.4"), b("0.1.4-beta.202612060300")),
            Some("stable")
        );
        assert_eq!(pick(None, b("0.1.4-beta.1")), Some("beta"));
        assert_eq!(pick(s("0.1.4"), None), Some("stable"));
        assert_eq!(pick(s("0.1.4"), b("not a version")), Some("stable"));
        assert_eq!(pick(None, None), None);
    }
}
