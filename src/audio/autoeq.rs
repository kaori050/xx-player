use super::eq::{BAND_COUNT, Filter, FilterKind, graphic_filters};
use anyhow::{Context, Result, bail, ensure};

pub const PROFILES: &[(&str, &str)] = &[
    ("Sennheiser HD 600", include_str!("../../profiles/autoeq/hd600.txt")),
    (
        "Beyerdynamic DT 770 Pro",
        include_str!("../../profiles/autoeq/dt770.txt"),
    ),
    ("Sony WH-1000XM4", include_str!("../../profiles/autoeq/wh1000xm4.txt")),
];

pub fn parse(text: &str) -> Result<([Filter; BAND_COUNT], f32)> {
    let mut bands = graphic_filters(&[0.0; BAND_COUNT]);
    let mut preamp = 0.0;
    let mut count = 0;
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(value) = line.strip_prefix("Preamp:") {
            preamp = value
                .trim()
                .strip_suffix(" dB")
                .context("Expected preamp in dB")?
                .parse::<f32>()?;
            ensure!((-24.0..=12.0).contains(&preamp), "Preamp out of range");
            continue;
        }
        let (index, fields) = line.split_once(':').context("Expected an AutoEQ filter")?;
        ensure!(
            index
                .strip_prefix("Filter ")
                .is_some_and(|n| n.parse::<usize>().is_ok()),
            "Expected a numbered filter"
        );
        let parts = fields.split_whitespace().collect::<Vec<_>>();
        if parts.first() == Some(&"OFF") {
            continue;
        }
        let ["ON", kind, "Fc", hz, "Hz", "Gain", gain, "dB", "Q", q] = parts.as_slice() else {
            bail!("Expected filter type, frequency, gain and Q");
        };
        ensure!(count < BAND_COUNT, "Profile has more than {BAND_COUNT} enabled filters");
        let kind = match *kind {
            "PK" => FilterKind::Peak,
            "LS" | "LSC" => FilterKind::LowShelf,
            "HS" | "HSC" => FilterKind::HighShelf,
            _ => bail!("Unsupported filter type {kind}"),
        };
        let band = Filter {
            hz: hz.parse()?,
            gain: gain.parse()?,
            q: q.parse()?,
            kind,
        };
        let mut checked = band;
        checked.sanitize();
        ensure!(checked == band, "Filter is outside the supported range");
        bands[count] = band;
        count += 1;
    }
    ensure!(count > 0, "No enabled filters found");
    Ok((bands, preamp))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bundled_profiles_are_valid_and_have_shelves() {
        for (name, profile) in PROFILES {
            let (bands, preamp) = parse(profile).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(preamp < 0.0);
            assert_eq!(bands[0].kind, FilterKind::LowShelf);
            assert!(bands.iter().any(|b| b.kind == FilterKind::HighShelf));
        }
        assert!(parse("Filter 1: ON PK Fc NaN Hz Gain 0 dB Q 1").is_err());
    }
}
