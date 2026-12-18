//! How the app's version reads to a person (Settings, Updates).

/// A version as Settings shows it: a release as is, a nightly beta
/// (`X.Y.Z-beta.YYYYMMDDHHMM`, docs/release.md "Beta track") as
/// "X.Y.Z beta, built YYYY-MM-DD".
pub fn label(v: &str) -> String {
    match v.split_once("-beta.") {
        Some((base, stamp)) if stamp.len() >= 8 && stamp.bytes().all(|b| b.is_ascii_digit()) => {
            format!(
                "{base} beta, built {}-{}-{}",
                &stamp[..4],
                &stamp[4..6],
                &stamp[6..8]
            )
        }
        _ => v.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::label;

    #[test]
    fn a_release_reads_as_is() {
        assert_eq!(label("0.1.5"), "0.1.5");
    }

    #[test]
    fn a_nightly_beta_reads_with_its_build_date() {
        assert_eq!(
            label("0.1.6-beta.202612140433"),
            "0.1.6 beta, built 2026-12-14"
        );
    }

    #[test]
    fn an_unexpected_suffix_is_shown_unchanged() {
        assert_eq!(label("0.1.6-beta.x"), "0.1.6-beta.x");
        assert_eq!(label("0.2.0-rc.1"), "0.2.0-rc.1");
    }
}
