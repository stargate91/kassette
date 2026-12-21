use crate::dsp::{ParametricBand, ParametricEqConfig, ParametricFilterKind};

/// Parses an AutoEQ / Peace / EqualizerAPO `.txt` parametric EQ preset file.
pub fn parse_autoeq_txt(raw: &str) -> Result<ParametricEqConfig, String> {
    let mut cfg = ParametricEqConfig {
        enabled: true,
        preamp_db: 0.0,
        bands: Vec::new(),
    };

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("preamp:") {
            let num_token = rest
                .split_whitespace()
                .next()
                .and_then(|tok| tok.trim_end_matches("db").parse::<f32>().ok());
            if let Some(db) = num_token {
                cfg.preamp_db = db.clamp(-24.0, 24.0);
            }
            continue;
        }

        if lower.starts_with("filter")
            && let Some((_, body)) = trimmed.split_once(':')
        {
            let tokens: Vec<&str> = body.split_whitespace().collect();
            if tokens.len() < 2 {
                continue;
            }
            let mut idx = 0;
            let enabled = match tokens[idx].to_ascii_uppercase().as_str() {
                "ON" => {
                    idx += 1;
                    true
                }
                "OFF" => {
                    idx += 1;
                    false
                }
                _ => true,
            };
            if idx >= tokens.len() {
                continue;
            }
            let kind = match tokens[idx].to_ascii_uppercase().as_str() {
                "PK" | "PEQ" => {
                    idx += 1;
                    ParametricFilterKind::Peaking
                }
                "LS" | "LSC" | "LOWSHELF" => {
                    idx += 1;
                    ParametricFilterKind::LowShelf
                }
                "HS" | "HSC" | "HIGHSHELF" => {
                    idx += 1;
                    ParametricFilterKind::HighShelf
                }
                _ => continue,
            };

            let mut freq_hz = None;
            let mut gain_db = None;
            let mut q = Some(1.41_f32);
            while idx < tokens.len() {
                let key = tokens[idx].to_ascii_uppercase();
                match key.as_str() {
                    "FC" if idx + 1 < tokens.len() => {
                        freq_hz = tokens[idx + 1]
                            .trim_end_matches("Hz")
                            .trim_end_matches("hz")
                            .parse::<f32>()
                            .ok();
                        idx += 2;
                    }
                    "GAIN" if idx + 1 < tokens.len() => {
                        gain_db = tokens[idx + 1]
                            .trim_end_matches("dB")
                            .trim_end_matches("db")
                            .parse::<f32>()
                            .ok();
                        idx += 2;
                    }
                    "Q" if idx + 1 < tokens.len() => {
                        if let Ok(parsed_q) = tokens[idx + 1].parse::<f32>() {
                            q = Some(parsed_q);
                        }
                        idx += 2;
                    }
                    _ => idx += 1,
                }
            }

            if let (Some(f), Some(g)) = (freq_hz, gain_db) {
                cfg.bands.push(ParametricBand {
                    enabled,
                    kind,
                    freq_hz: f.clamp(10.0, 22_000.0),
                    q: q.unwrap_or(1.41).clamp(0.1, 20.0),
                    gain_db: g.clamp(-24.0, 24.0),
                });
            }
        }
    }

    if cfg.bands.is_empty() {
        Err("No valid parametric filter bands found in AutoEQ preset.".into())
    } else {
        Ok(cfg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::ParametricEqDsp;

    #[test]
    fn autoeq_txt_parser_and_parametric_eq_behave_cleanly() {
        let sample = "\
Preamp: -6.4 dB
Filter 1: ON LSC Fc 105 Hz Gain 3.2 dB Q 0.71
Filter 2: ON PK Fc 2400 Hz Gain -4.5 dB Q 2.20
Filter 3: OFF PK Fc 5000 Hz Gain 2.0 dB Q 1.0
Filter 4: ON HSC Fc 9500 Hz Gain 1.8 dB Q 0.70
";
        let cfg = parse_autoeq_txt(sample).expect("parse autoeq");
        assert!((cfg.preamp_db + 6.4).abs() < 1e-4);
        assert_eq!(cfg.bands.len(), 4);
        assert_eq!(cfg.bands[0].kind, ParametricFilterKind::LowShelf);
        assert!(cfg.bands[0].enabled);
        assert!(!cfg.bands[2].enabled);
        assert_eq!(cfg.bands[3].kind, ParametricFilterKind::HighShelf);

        let mut peq = ParametricEqDsp::new(48000, cfg);
        let mut buf: Vec<f32> = (0..1024)
            .flat_map(|i| {
                let s = (i as f32 * 0.08).sin() * 0.4;
                [s, s]
            })
            .collect();
        peq.process_stereo_interleaved(&mut buf);
        assert!(buf.iter().all(|v| v.is_finite()));
    }
}

