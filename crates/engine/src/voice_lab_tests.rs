use serde_json::json;

use crate::Session;

/// Every hostile request is refused before anything is read, decoded or changed (with or without
/// the models in this build).
#[test]
fn hostile_voice_lab_parameters_are_refused() {
    let mut s = Session::default();
    let bad = [
        ("voice.findReferences", json!({})),
        ("voice.findReferences", json!({"voice": "kokoro-heart", "paths": ["/x"]})),
        ("voice.findReferences", json!({"voice": "clone:me"})),
        ("voice.findReferences", json!({"voice": "clone:me", "paths": []})),
        ("voice.findReferences", json!({"voice": "clone:me", "paths": [1, 2]})),
        ("voice.findReferences", json!({"voice": "clone:me", "paths": ["/x"], "maxMinutes": -1})),
        ("voice.findReferences", json!({"voice": "clone:me", "paths": ["/x"], "maxClipSeconds": f64::MAX})),
        ("voice.findReferences", json!({"voice": "clone:me", "paths": ["/x"], "minSimilarity": 1.5})),
        ("voice.findReferences", json!({"voice": "clone:me", "paths": ["/x"], "top": 0})),
        ("voice.findReferences", json!({"voice": "clone:me", "paths": ["/x"], "maxFiles": "lots"})),
        ("voice.findReferences", json!({"voice": format!("clone:{}", "a".repeat(500)), "paths": ["/x"]})),
        ("voice.audition", json!({"voice": "clone:me"})),
        ("voice.audition", json!({"report": "/x/refs.json"})),
        ("voice.audition", json!({"voice": "clone:me", "report": "/x", "engines": ["kokoro"]})),
        ("voice.audition", json!({"voice": "clone:me", "report": "/x", "engines": []})),
        ("voice.audition", json!({"voice": "clone:me", "report": "/x", "top": 99})),
        ("voice.audition", json!({"voice": "clone:me", "report": "/x", "takes": 0})),
        ("voice.audition", json!({"voice": "clone:me", "report": "/x", "takes": 50})),
        ("voice.audition", json!({"voice": "clone:me", "report": "/x", "variants": "yes"})),
        ("voice.promote", json!({"voice": "clone:me", "report": "/x"})),
        ("voice.promote", json!({"voice": "clone:me", "candidate": "voxcpm-1"})),
        ("voice.promote", json!({"voice": "clone:me", "report": "/x", "candidate": ""})),
        ("voice.promote", json!({"voice": "clone:me", "report": "/x", "candidate": "a", "minSimilarity": f64::NAN})),
        ("voice.versions", json!({})),
        ("voice.rollback", json!({"voice": "clone:me"})),
        ("voice.rollback", json!({"voice": "clone:me", "version": ""})),
        ("voice.mixCheck", json!({})),
        ("voice.mixCheck", json!({"takes": ["a.wav"]})),
        ("voice.mixCheck", json!({"takes": ["a.wav"], "genuine": ["b.wav"]})),
        ("voice.mixCheck", json!({"takes": ["a.wav"], "genuine": ["b.wav"], "chains": {}})),
        ("voice.mixCheck", json!({"takes": ["a.wav"], "genuine": ["b.wav"], "chains": {"x": [{"effect": "gaussian_blur"}]}})),
        ("voice.mixCheck", json!({"takes": ["a.wav"], "genuine": ["b.wav"], "chains": {"x": [{"params": {}}]}})),
        ("voice.mixCheck", json!({"takes": ["a.wav"], "genuine": ["b.wav"], "chains": {"x": "eq"}})),
        ("voice.mixCheck", json!({"takes": ["a.wav"], "genuine": ["b.wav"], "chains": {"x": [{"effect": "parametric_eq", "params": 3}]}})),
        ("voice.mixCheck", json!({"takes": ["a.wav"], "genuine": ["b.wav"], "chains": {"x": []}, "lufs": 10})),
        ("voice.mixCheck", json!({"takes": [], "genuine": ["b.wav"], "chains": {"x": []}})),
        ("voice.findStyles", json!({})),
        ("voice.findStyles", json!({"voice": "clone:me"})),
        ("voice.findStyles", json!({"voice": "kokoro-heart", "paths": ["/x"]})),
        ("voice.findStyles", json!({"voice": "clone:me", "paths": []})),
        ("voice.findStyles", json!({"voice": "clone:me", "items": [999_999]})),
        ("voice.findStyles", json!({"voice": "clone:me", "items": "5"})),
        ("voice.findStyles", json!({"voice": "clone:me", "items": [-1]})),
        ("voice.findStyles", json!({"voice": "clone:me", "paths": ["/x"], "top": 0})),
        ("voice.findStyles", json!({"voice": "clone:me", "paths": ["/x"], "top": 21})),
        ("voice.findStyles", json!({"voice": "clone:me", "paths": ["/x"], "top": "3"})),
        ("voice.findStyles", json!({"voice": "clone:me", "paths": ["/x"], "language": "en"})),
        ("voice.findStyles", json!({"voice": "clone:me", "paths": ["/x"], "hear": "yes"})),
        ("voice.findStyles", json!({"voice": "clone:me", "paths": ["/x"], "minSimilarity": 2})),
        ("voice.findStyles", json!({"voice": "clone:me", "paths": ["/x"], "maxMinutes": 0})),
        ("voice.findStyles", json!({"voice": "clone:me", "paths": ["/x"], "speakerRefs": "a.wav"})),
        ("voice.findStyles", json!({"voice": "clone:me", "paths": ["/x"], "speakerRefs": [3]})),
        ("voice.findStyles", json!({"voice": "clone:me", "paths": ["/x"], "speakerRefs": [{"path": "a.wav", "start": "1"}]})),
        ("voice.findStyles", json!({"voice": "clone:me", "paths": ["/x"], "speakerRefs": [{"path": "a.wav", "start": 4, "end": 2}]})),
        ("voice.findStyles", json!({"voice": "clone:me", "paths": ["/x"], "speakerRefs": vec!["a.wav"; 21]})),
        ("voice.prosody", json!({})),
        ("voice.prosody", json!({"paths": []})),
        ("voice.prosody", json!({"paths": [""]})),
        ("voice.prosody", json!({"paths": ["a.wav"], "shapes": [{"range": 1.3}]})),
        ("voice.prosody", json!({"paths": ["a.wav"], "out": "/tmp/x", "shapes": []})),
        ("voice.prosody", json!({"paths": ["a.wav"], "out": "/tmp/x", "shapes": [{"range": 3.0}]})),
        ("voice.prosody", json!({"paths": ["a.wav"], "out": "/tmp/x", "shapes": [{"range": "big"}]})),
        ("voice.prosody", json!({"paths": ["a.wav"], "out": "/tmp/x", "shapes": [{"emphasisDb": 9}]})),
        ("voice.prosody", json!({"paths": ["a.wav"], "out": "/tmp/x", "shapes": [{"wobble": 1}]})),
        ("voice.prosody", json!({"paths": ["a.wav"], "out": "/tmp/x", "shapes": [{"questionRise": 2, "questionEnd": -1}]})),
        ("voice.prosody", json!({"paths": ["a.wav"], "out": "/tmp/x", "shapes": vec![json!({"range": 1.2}); 9]})),
        ("voice.prosody", json!({"segments": [{"path": "a.wav", "start": 5, "end": 2}]})),
        ("voice.prosody", json!({"segments": [{"path": "a.wav", "start": -1}]})),
        ("voice.prosody", json!({"segments": [{"start": 0, "end": 2}]})),
        ("voice.prosody", json!({"segments": [{"path": "a.wav", "start": 0, "end": 4000}]})),
        ("voice.prosody", json!({"paths": ["a.wav"], "hear": 1})),
        ("voice.checkSeed", json!({})),
        ("voice.checkSeed", json!({"path": ""})),
        ("voice.checkSeed", json!({"path": 7})),
        ("voice.checkSeed", json!({"path": ["/a.wav"]})),
        ("voice.checkSeed", json!({"path": "a".repeat(5000)})),
        ("voice.checkSeed", json!({"path": "/a.wav", "script": 3})),
        ("voice.checkSeed", json!({"path": "/a.wav", "script": ""})),
        ("voice.checkSeed", json!({"path": "/a.wav", "voice": "kokoro-heart"})),
        ("voice.checkSeed", json!({"path": "/a.wav", "voice": 5})),
        ("voice.checkSeed", json!({"path": "/a.wav", "out": {}})),
        ("voice.checkSeed", json!({"path": "/a.wav", "hear": "no"})),
        ("voice.seed", json!({"path": "/a.wav"})),
        ("voice.seed", json!({"voice": "clone:me"})),
        ("voice.seed", json!({"path": "/a.wav", "voice": "kokoro-heart"})),
        ("voice.seed", json!({"path": "/a.wav", "voice": "clone:me", "top": 0})),
        ("voice.seed", json!({"path": "/a.wav", "voice": "clone:me", "takes": 9})),
        ("voice.seed", json!({"path": "/a.wav", "voice": "clone:me", "takes": "two"})),
        ("voice.seed", json!({"path": "/a.wav", "voice": "clone:me", "minSimilarity": 0.1})),
        ("voice.seed", json!({"path": "/a.wav", "voice": "clone:me", "minSimilarity": "high"})),
        ("voice.seed", json!({"path": "/a.wav", "voice": "clone:me", "force": "yes"})),
        ("voice.seed", json!({"path": "/a.wav", "voice": "clone:me", "audition": 1})),
        ("voice.seed", json!({"path": "/a.wav", "voice": "clone:me", "variants": "no"})),
    ];
    for (id, p) in bad {
        let r = s.execute(id, p.clone());
        assert!(r.is_err(), "{id} {p}: {r:?}");
    }
    // nothing was started
    assert!(s.jobs.is_empty());
}

#[test]
fn the_voice_lab_commands_are_registered() {
    let ids: Vec<&str> = crate::commands::command_specs().iter().map(|c| c.id).collect();
    for id in [
        "voice.findReferences",
        "voice.audition",
        "voice.promote",
        "voice.versions",
        "voice.rollback",
        "voice.mixCheck",
        "voice.findStyles",
        "voice.prosody",
        "voice.checkSeed",
        "voice.seed",
        "voice.seedScript",
    ] {
        assert!(ids.contains(&id), "{id}");
    }
}

#[test]
fn style_and_prosody_parameters_are_read() {
    let s = Session::default();
    let p = super::styles_params(&s, &json!({"voice": "clone:me", "paths": ["/a", "/b.mov"], "top": 5, "language": "any", "hear": false})).unwrap();
    assert_eq!((p.paths.len(), p.top, p.malayalam, p.hear), (2, 5, false, false));
    let p = super::styles_params(&s, &json!({"voice": "clone:me", "paths": "/a"})).unwrap();
    assert_eq!((p.top, p.malayalam, p.hear, p.min_similarity), (3, true, true, 0.85));
    assert!(p.speaker_refs.is_empty());
    let p =
        super::styles_params(&s, &json!({"voice": "clone:me", "paths": "/a", "speakerRefs": ["/r.mov", {"path": "/s.mov", "start": 2, "end": 30}]})).unwrap();
    assert_eq!(p.speaker_refs.len(), 2);
    assert_eq!((p.speaker_refs[1].start, p.speaker_refs[1].end), (2.0, Some(30.0)));
    let p = super::prosody_params(&json!({
        "paths": ["/a.wav"],
        "segments": [{"path": "/b.mov", "start": 3.5, "end": 12.0}],
        "shapes": [{"range": 1.3}, {"range": 1.6, "questionRise": 3, "questionEnd": null, "emphasisDb": 2}],
        "out": "/tmp/o",
        "hear": true
    }))
    .unwrap();
    assert_eq!(p.inputs.len(), 2);
    assert_eq!((p.inputs[1].start, p.inputs[1].end), (3.5, Some(12.0)));
    assert_eq!(p.shapes.len(), 2);
    assert_eq!((p.shapes[1].range, p.shapes[1].question_rise, p.shapes[1].emphasis_db), (1.6, 3.0, 2.0));
    assert!(p.hear);
}

#[test]
fn seed_parameters_are_read() {
    let p = super::seed_params("voice.checkSeed", &json!({"path": "/r/seed.m4a"}), false).unwrap();
    assert_eq!((p.path.as_str(), p.script, p.voice, p.out, p.hear), ("/r/seed.m4a", None, None, None, true));
    assert!(!super::seed_params("voice.checkSeed", &json!({"path": "/r/seed.m4a", "hear": false}), false).unwrap().hear);
    let p = super::seed_params("voice.checkSeed", &json!({"path": "/r/seed.m4a", "script": "builtin", "voice": "clone:me", "out": "/o"}), false).unwrap();
    assert_eq!((p.script.as_deref(), p.voice.as_deref(), p.out.as_deref()), (Some("builtin"), Some("clone:me"), Some("/o")));
    // the seed step: the audition's defaults, the speaker check chosen from the seed, no forcing
    let p = super::seed_params("voice.seed", &json!({"path": "/r/seed.m4a", "voice": "clone:me"}), true).unwrap();
    assert_eq!((p.top, p.takes, p.variants, p.m4a, p.min_similarity, p.force, p.audition), (3, 2, true, true, None, false, true));
    let p = super::seed_params(
        "voice.seed",
        &json!({"path": "/r/seed.m4a", "voice": "clone:me", "top": 2, "takes": 1, "variants": false, "minSimilarity": 0.7, "force": true, "audition": false}),
        true,
    )
    .unwrap();
    assert_eq!((p.top, p.takes, p.variants, p.min_similarity, p.force, p.audition), (2, 1, false, Some(0.7), true, false));
}

/// The reading script is the same for every caller, and in a build with the voices it is there.
#[cfg(feature = "neural-voices")]
#[test]
fn the_reading_script_is_a_command() {
    let mut s = Session::default();
    let v = s.execute("voice.seedScript", json!({})).unwrap();
    assert!(v["text"].as_str().unwrap().contains("[en warm]"));
    assert_eq!(v["passages"].as_array().unwrap().len(), 17);
    assert!(v["sentences"].as_u64().unwrap() > 40);
    assert!(s.jobs.is_empty());
}
