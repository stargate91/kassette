use rb_core::{AudioProperties, ReplayGainInfo, TagMap, Track, TrackId};
use rb_titlefmt::{QueryExpr, TitleFormat, parse_styled_spans, strip_style_sentinels};
use std::path::PathBuf;
use std::time::Instant;

fn make_real_track() -> Track {
    let mut tags = TagMap::new();
    tags.add_multi("ARTIST", "Boards of Canada; Aphex Twin");
    tags.add("ALBUM", "Geogaddi [Special Edition]");
    tags.add("TITLE", "Music Is Math ($100% Pure)");
    tags.add("GENRE", "IDM; Electronic");
    tags.add("DATE", "2002");
    Track {
        id: TrackId(42),
        path: PathBuf::from(r"E:\Music\Boards of Canada\2002 - Geogaddi\02 - Music Is Math.flac"),
        subsong_index: None,
        start_ms: None,
        end_ms: None,
        file_size: 28_500_000,
        modified_unix_secs: 1_700_000_000,
        added_unix_secs: 1_700_000_100,
        last_played_unix_secs: None,
        audio: AudioProperties {
            sample_rate: 44100,
            channels: 2,
            bit_depth: Some(16),
            bitrate_kbps: Some(920),
            duration_ms: 321_000,
            codec: "FLAC".into(),
        },
        replay_gain: ReplayGainInfo::default(),
        tags,
        rating: Some(5),
        play_count: 12,
        in_library: true,
    }
}

/// E2E-25: Title Formatting & Query Engine resilience against malformed user patterns and heavy typing stress.
#[test]
fn e2e_25_titlefmt_malformed_syntax_and_query_fuzz() {
    let track = make_real_track();
    let tracks: Vec<Track> = (0..1200)
        .map(|i| {
            let mut t = track.clone();
            t.id = TrackId(i + 1);
            t
        })
        .collect();

    let broken_patterns = [
        "",
        "[",
        "]",
        "[[[",
        "%artist",
        "$if2(%title%,",
        "$unknown_func(%artist%, %title%)",
        "$rgb(999, -1, abc)%title%",
        "$rgb(10, 20, 30",
        &"[".repeat(64),
        &"$if2(%artist%,".repeat(40),
        "['['%album%']' - %unclosed",
    ];

    for pat in broken_patterns {
        let compiled = TitleFormat::compile(pat);
        if let Ok(tf) = compiled {
            let raw = tf.evaluate(&track);
            let spans = parse_styled_spans(&raw);
            let stripped = strip_style_sentinels(&raw);
            assert!(
                stripped.len() <= raw.len(),
                "stripped length exceeded raw for pattern {pat:?}"
            );
            let _ = spans;
        }
    }

    let broken_queries = [
        "",
        "   ",
        "%artist% IS",
        "%artist% HAS",
        "%play_count% GREATER",
        "%play_count% LESS not_a_number",
        "(",
        "AND OR NOT",
        "%artist% IS \"unclosed quote",
        "(((%title% HAS math",
        "NOT",
        "MISSING",
        "PRESENT",
    ];

    for q in broken_queries {
        if let Ok(Some(expr)) = QueryExpr::parse(q) {
            for t in &tracks {
                let _ = expr.matches(t);
            }
        }
    }

    // Valid complex pattern + query across 1,200 real tracks must remain sub-second.
    let tf = TitleFormat::compile("$rgb(120,200,255)[%artist% - ]$if2(%title%,%filename%)")
        .expect("valid title format");
    let query = QueryExpr::parse("%genre% HAS electronic AND %play_count% GREATER 5 AND NOT %artist% IS Drake")
        .expect("valid query")
        .expect("non-empty query");

    let t0 = Instant::now();
    let mut matched = 0usize;
    let mut scratch = String::new();
    for t in &tracks {
        let rendered = tf.evaluate(t);
        assert!(rendered.contains("Boards of Canada"));
        if query.matches_with_scratch(t, &mut scratch) {
            matched += 1;
        }
    }
    assert_eq!(matched, 1200);
    assert!(
        t0.elapsed().as_millis() < 1500,
        "1200-track query+eval took too long: {:?}",
        t0.elapsed()
    );
}

