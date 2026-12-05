//! Camera raw Source Settings (`clip.sourceSettings`, `media.rawInfo`): CinemaDNG folders, DNG
//! stills and CinemaDNG in MXF developed with the item's settings, one undo step, saved in the
//! project; hostile parameters change nothing; refreshed and relinked files keep their settings.

use std::path::Path;

use filmcraft_media::FrameRequest;
use filmcraft_media::raw::{DemosaicQuality, RawSettings, WhiteBalance};
use filmcraft_project::ItemId;
use filmcraft_time::FrameRate;
use serde_json::{Value, json};

use crate::Session;
use crate::media_test_util::tmp_dir;

const W: usize = 24;
const H: usize = 16;

/// The sRGB matrix from CIE XYZ (D65) to linear Rec. 709 (IEC 61966-2-1): as a DNG ColorMatrix
/// with calibration illuminant D65 it makes the camera's values linear Rec. 709.
const XYZ_TO_709: [f64; 9] = [3.2406, -1.5372, -0.4986, -0.9689, 1.8758, 0.0415, 0.0557, -0.2040, 1.0570];

/// A CinemaDNG frame: 24 × 16 RGGB, 12-bit lossless JPEG, a flat neutral grey at `level` shot
/// under D65 (as-shot neutral 1, 1, 1), 24 fps.
fn frame(level: f64) -> Vec<u8> {
    use filmcraft_dng::tiff::tags;
    use filmcraft_dng::writer::{Compression, Options, Value, write};
    let px: Vec<u16> = (0..W * H).map(|_| (level * 4095.0).round() as u16).collect();
    let o = Options {
        width: W,
        height: H,
        bits: 12,
        compression: Compression::LosslessJpeg { predictor: 1, components: 2, restart_lines: 0, pt: 0 },
        raw_tags: vec![(tags::WHITE_LEVEL, Value::Short(vec![4095]))],
        main_tags: vec![
            (tags::COLOR_MATRIX_1, Value::srationals(&XYZ_TO_709)),
            (tags::CALIBRATION_ILLUMINANT_1, Value::Short(vec![21])),
            (tags::AS_SHOT_NEUTRAL, Value::rationals(&[1.0, 1.0, 1.0])),
            (tags::FRAME_RATE, Value::SRational(vec![(24, 1)])),
        ],
        ..Default::default()
    };
    write(&px, &o)
}

fn level(i: usize) -> f64 {
    0.1 + 0.15 * i as f64
}

fn demo() -> Session {
    let mut s = Session::default();
    s.execute("file.openDemoProject", json!({})).unwrap();
    s
}

fn item_of(r: &Value) -> ItemId {
    ItemId(r["items"][0].as_u64().unwrap_or_else(|| panic!("{r}")))
}

/// Import a three-frame CinemaDNG folder.
fn import_folder(s: &mut Session, dir: &Path) -> ItemId {
    let paths: Vec<String> = (0..3)
        .map(|i| {
            let p = dir.join(format!("A001_C003_{i:06}.dng"));
            std::fs::write(&p, frame(level(i))).unwrap();
            p.to_string_lossy().to_string()
        })
        .collect();
    item_of(&s.execute("file.import", json!({"paths": [paths[0]], "imageSequence": true})).unwrap())
}

fn centre(src: &filmcraft_media::SharedSource, i: i64) -> [f32; 3] {
    let f = src.video_frame(FrameRequest::full(FrameRate::FPS_24.tick_of(i))).unwrap();
    let filmcraft_frame::PixelData::RgbaF32(px) = &f.data else { panic!("linear float frames") };
    let at = ((H / 2) * f.width as usize + W / 2) * 4;
    [px[at], px[at + 1], px[at + 2]]
}

/// The (red, green, blue) at the centre of frame `i`, through the media pool as the renderer
/// reads it.
fn rgb(s: &Session, item: ItemId, i: i64) -> [f32; 3] {
    centre(&s.media.source_for(&s.project, item, &*s.services).unwrap(), i)
}

fn full_res_rgb(s: &Session, item: ItemId, i: i64) -> [f32; 3] {
    centre(&s.media.full_res_source(&s.project, item, &*s.services).unwrap(), i)
}

/// The frame as export reads it: through a full-resolution provider over a project snapshot.
fn export_rgb(s: &Session, item: ItemId, i: i64) -> [f32; 3] {
    use filmcraft_render::SourceProvider;
    let job = s.media.full_res_provider(s.project.clone(), s.services.clone());
    centre(&job.source(item).unwrap(), i)
}

fn raw_of(s: &Session, item: ItemId) -> Option<RawSettings> {
    s.project.item(item).unwrap().as_media().unwrap().interpret.raw
}

fn same(a: [f32; 3], b: [f32; 3], what: &str) {
    for k in 0..3 {
        assert!((a[k] - b[k]).abs() < 1e-6, "{what}: channel {k}: {a:?} vs {b:?}");
    }
}

/// A three-frame CinemaDNG MXF (CinemaDNG specification §7, written by our MXF writer) whose
/// frame `i` is a grey of `level(i) + lift`.
fn write_mxf(path: &Path, seed: &str, lift: f64) {
    let rate = filmcraft_mxf::Rational::new(24, 1);
    let mut cfg = filmcraft_mxf::WriterConfig::new(filmcraft_mxf::Pattern::Op1a, rate, filmcraft_mxf::PackageIds::from_seed("raw", seed));
    cfg.picture = Some(filmcraft_mxf::PictureDesc::new(filmcraft_mxf::PictureCoding::CinemaDng { linear_raw: false }, W as u32, H as u32));
    let mut w = filmcraft_mxf::MxfWriter::new(std::io::Cursor::new(Vec::new()), cfg).unwrap();
    for i in 0..3 {
        w.push_picture(&frame(level(i) + lift), filmcraft_mxf::FrameInfo::intra()).unwrap();
    }
    std::fs::write(path, w.finish().unwrap().into_inner()).unwrap();
}

#[test]
fn exposure_changes_every_frame_and_is_one_undo_step() {
    let dir = tmp_dir("raw-exposure");
    let mut s = demo();
    let id = import_folder(&mut s, &dir);
    let before: Vec<[f32; 3]> = (0..3).map(|i| rgb(&s, id, i)).collect();
    for (i, c) in before.iter().enumerate() {
        assert!((c[0] - level(i) as f32).abs() < 2e-3 && (c[2] - level(i) as f32).abs() < 2e-3, "frame {i}: {c:?}");
    }
    let undo_depth = s.history.undo.len();
    let r = s.execute("clip.sourceSettings", json!({"items": [id.0], "exposure": 1.0})).unwrap();
    assert_eq!(r["settings"]["exposure"], 1.0);
    assert_eq!(s.history.undo.len(), undo_depth + 1);
    assert_eq!(s.history.undo.last().unwrap().0, "Source Settings");
    assert_eq!(raw_of(&s, id).unwrap().exposure, 1.0);
    for (i, c) in before.iter().enumerate() {
        let now = rgb(&s, id, i as i64);
        for k in 0..3 {
            assert!((now[k] - 2.0 * c[k]).abs() < 3e-3, "frame {i} channel {k}: {} vs {}", now[k], c[k]);
        }
    }
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(raw_of(&s, id), None);
    assert!((rgb(&s, id, 2)[1] - before[2][1]).abs() < 1e-6, "undo develops as the file says again");
    s.execute("edit.redo", json!({})).unwrap();
    assert!((rgb(&s, id, 2)[1] - 2.0 * before[2][1]).abs() < 3e-3);
    // reset goes back to the file's development and stores nothing
    s.execute("clip.sourceSettings", json!({"items": [id.0], "reset": true})).unwrap();
    assert_eq!(raw_of(&s, id), None);
    assert!((rgb(&s, id, 1)[1] - before[1][1]).abs() < 1e-6);
}

#[test]
fn an_edit_that_changes_nothing_records_no_undo_step() {
    let dir = tmp_dir("raw-noop");
    let mut s = demo();
    let id = import_folder(&mut s, &dir);
    let depth = s.history.undo.len();
    // null and `reset: false` are unset: the command only describes the item
    let r = s.execute("clip.sourceSettings", json!({"items": [id.0], "whiteBalance": null, "reset": false})).unwrap();
    assert_eq!(r["raw"], true);
    // the settings the item already has, and a reset of an item without settings
    s.execute("clip.sourceSettings", json!({"items": [id.0], "exposure": 0.0, "demosaic": "high"})).unwrap();
    s.execute("clip.sourceSettings", json!({"items": [id.0], "reset": true})).unwrap();
    assert_eq!(s.history.undo.len(), depth);
    assert_eq!(raw_of(&s, id), None);
    // a real change is still one step, and repeating it is not another
    s.execute("clip.sourceSettings", json!({"items": [id.0], "exposure": 1.0})).unwrap();
    s.execute("clip.sourceSettings", json!({"items": [id.0], "exposure": 1.0})).unwrap();
    assert_eq!(s.history.undo.len(), depth + 1);
}

#[test]
fn false_is_not_unset_for_value_parameters() {
    let dir = tmp_dir("raw-false");
    let mut s = demo();
    let id = import_folder(&mut s, &dir);
    let depth = s.history.undo.len();
    for k in ["exposure", "temperature", "tint", "whiteBalance", "highlights", "demosaic", "output"] {
        assert!(s.execute("clip.sourceSettings", json!({"items": [id.0], k: false})).is_err(), "{k}: false");
    }
    assert_eq!(s.history.undo.len(), depth);
}

#[test]
fn an_item_that_already_has_the_settings_is_left_alone_in_a_multi_item_edit() {
    let dir = tmp_dir("raw-multi");
    let mut s = demo();
    let a = import_folder(&mut s, &dir);
    let dir2 = tmp_dir("raw-multi2");
    let b = import_folder(&mut s, &dir2);
    s.execute("clip.sourceSettings", json!({"items": [a.0], "exposure": 1.0})).unwrap();
    let depth = s.history.undo.len();
    // `a` already has this exposure, `b` does not: one step, and only `b` changes
    s.execute("clip.sourceSettings", json!({"items": [a.0, b.0], "exposure": 1.0})).unwrap();
    assert_eq!(s.history.undo.len(), depth + 1);
    assert_eq!(raw_of(&s, a).unwrap().exposure, 1.0);
    assert_eq!(raw_of(&s, b).unwrap().exposure, 1.0);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(raw_of(&s, a).unwrap().exposure, 1.0);
    assert_eq!(raw_of(&s, b), None);
}

/// With Reduce Noise on, the source is wrapped by the noise reduction, which did not pass the
/// file's raw info on: Source Settings showed no as-shot temperature and tint.
#[test]
fn reduce_noise_keeps_the_as_shot_white_balance_in_source_settings() {
    let dir = tmp_dir("raw-denoise");
    let mut s = demo();
    let id = import_folder(&mut s, &dir);
    let plain = s.execute("media.rawInfo", json!({"item": id.0})).unwrap()["asShot"].clone();
    assert!(plain["temperature"].is_number(), "{plain}");
    s.execute("media.denoise", json!({"items": [id.0], "strength": 0.5})).unwrap();
    assert!(s.project.item(id).unwrap().as_media().unwrap().interpret.denoise.is_some());
    assert_eq!(s.execute("media.rawInfo", json!({"item": id.0})).unwrap()["asShot"], plain);
    assert_eq!(s.execute("clip.sourceSettings", json!({"item": id.0})).unwrap()["asShot"], plain);
}

#[test]
fn white_balance_from_the_as_shot_temperature() {
    let dir = tmp_dir("raw-wb");
    let mut s = demo();
    let id = import_folder(&mut s, &dir);
    let info = s.execute("media.rawInfo", json!({"item": id.0})).unwrap();
    assert_eq!(info["raw"], true);
    assert_eq!(info["settings"]["whiteBalance"], "asShot");
    // shot under D65: about 6500 K; D65 is slightly green of the Planckian locus (Δuv +0.003), so
    // the as-shot tint compensates with magenta (positive tint = a more magenta picture)
    let t = info["asShot"]["temperature"].as_f64().unwrap();
    let tint = info["asShot"]["tint"].as_f64().unwrap();
    assert!((t - 6504.0).abs() < 60.0 && (7.0..12.0).contains(&tint), "{t} K, tint {tint}");
    // the dialog's description is the same
    let d = s.execute("clip.sourceSettings", json!({"item": id.0})).unwrap();
    assert_eq!((d["raw"].clone(), d["asShot"].clone(), d["codec"].clone()), (json!(true), info["asShot"].clone(), json!("DNG sequence")));
    assert_eq!(d["pixelFormat"], "Bayer 12-bit raw (lossless JPEG)");
    let grey = rgb(&s, id, 1);
    // the as-shot values as a custom white balance develop the same picture
    s.execute("clip.sourceSettings", json!({"items": [id.0], "temperature": t, "tint": tint})).unwrap();
    assert!(matches!(raw_of(&s, id).unwrap().white_balance, WhiteBalance::Custom { .. }));
    let same_wb = rgb(&s, id, 1);
    for k in 0..3 {
        assert!((same_wb[k] - grey[k]).abs() < 0.01 * grey[k].max(0.01), "channel {k}: {same_wb:?} vs {grey:?}");
    }
    // a tungsten white balance on daylight footage: the grey turns blue
    s.execute("clip.sourceSettings", json!({"items": [id.0], "whiteBalance": "custom", "temperature": 3200})).unwrap();
    let warm = rgb(&s, id, 1);
    assert!(warm[2] > 1.3 * warm[0], "3200 K on D65 footage: {warm:?}");
    // tint towards magenta lowers green
    s.execute("clip.sourceSettings", json!({"items": [id.0], "temperature": t, "tint": 60})).unwrap();
    let magenta = rgb(&s, id, 1);
    assert!(magenta[1] < 0.95 * magenta[0] && magenta[1] < 0.95 * magenta[2], "{magenta:?}");
    // back to the camera's
    s.execute("clip.sourceSettings", json!({"items": [id.0], "whiteBalance": "asShot"})).unwrap();
    assert_eq!(raw_of(&s, id), None);
    same(rgb(&s, id, 1), grey, "as shot again");
}

#[test]
fn demosaic_quality_and_reduced_resolution_requests() {
    let dir = tmp_dir("raw-demosaic");
    let mut s = demo();
    let id = import_folder(&mut s, &dir);
    let high = rgb(&s, id, 0);
    s.execute("clip.sourceSettings", json!({"items": [id.0], "demosaic": "fast"})).unwrap();
    assert_eq!(raw_of(&s, id).unwrap().demosaic, DemosaicQuality::Fast);
    let fast = rgb(&s, id, 0);
    for k in 0..3 {
        assert!((fast[k] - high[k]).abs() < 2e-3, "a flat field is the same with either demosaic");
    }
    // half-resolution playback asks the source for a smaller picture; it is never smaller than asked
    let src = s.media.source_for(&s.project, id, &*s.services).unwrap();
    let half = src.video_frame(FrameRequest { time: filmcraft_time::Tick::ZERO, scale: 0.5 }).unwrap();
    assert!((12..24).contains(&half.width) && (8..16).contains(&half.height), "{}x{}", half.width, half.height);
}

#[test]
fn settings_apply_to_dng_stills_and_cinemadng_mxf() {
    let dir = tmp_dir("raw-still-mxf");
    let mut s = demo();
    // a single DNG is a still
    let still = dir.join("still.dng");
    std::fs::write(&still, frame(0.25)).unwrap();
    let sid = item_of(&s.execute("file.import", json!({"paths": [still.to_string_lossy()]})).unwrap());
    let mxf = dir.join("A001_C004.mxf");
    write_mxf(&mxf, "A001_C004", 0.0);
    let mid = item_of(&s.execute("file.import", json!({"paths": [mxf.to_string_lossy()]})).unwrap());
    assert_eq!(s.project.item(mid).unwrap().as_media().unwrap().info.video.as_ref().unwrap().codec, "CinemaDNG");
    assert_eq!(s.project.item(sid).unwrap().as_media().unwrap().info.video.as_ref().unwrap().codec, "DNG");
    let (s0, m0) = (rgb(&s, sid, 0), rgb(&s, mid, 2));
    assert!((m0[1] - level(2) as f32).abs() < 2e-3, "{m0:?}");
    // both in one command: one undo step
    s.execute("clip.sourceSettings", json!({"items": [sid.0, mid.0], "exposure": -1.0})).unwrap();
    assert!((rgb(&s, sid, 0)[1] - 0.5 * s0[1]).abs() < 2e-3);
    assert!((rgb(&s, mid, 2)[1] - 0.5 * m0[1]).abs() < 2e-3);
    assert_eq!(s.execute("media.rawInfo", json!({"item": mid.0})).unwrap()["settings"]["exposure"], -1.0);
    s.execute("edit.undo", json!({})).unwrap();
    assert!((rgb(&s, sid, 0)[1] - s0[1]).abs() < 1e-6 && (rgb(&s, mid, 2)[1] - m0[1]).abs() < 1e-6);
}

#[test]
fn settings_are_saved_with_the_project() {
    let dir = tmp_dir("raw-save");
    let mut s = demo();
    let id = import_folder(&mut s, &dir);
    s.execute("clip.sourceSettings", json!({"items": [id.0], "exposure": 0.5, "temperature": 5000, "tint": -10, "demosaic": "fast"})).unwrap();
    let want = raw_of(&s, id).unwrap();
    assert_eq!(
        want,
        RawSettings {
            white_balance: WhiteBalance::Custom { temperature: 5000.0, tint: -10.0 },
            exposure: 0.5,
            demosaic: DemosaicQuality::Fast,
            ..Default::default()
        }
    );
    let bright = rgb(&s, id, 1);
    let path = dir.join("raw.fcproj").to_string_lossy().to_string();
    s.execute("file.saveAs", json!({"path": path})).unwrap();
    let mut t = Session::default();
    t.execute("file.open", json!({"path": path})).unwrap();
    assert_eq!(raw_of(&t, id), Some(want));
    same(rgb(&t, id, 1), bright, "reopened");
}

/// Saving keeps the settings whether the project was opened at the schema before camera raw
/// settings or at the current one (the RAW half of upstream's project-save coverage, #1078).
#[test]
fn saving_current_and_older_projects_preserves_raw_settings() {
    let dir = tmp_dir("raw-schema-save");
    let mut source = demo();
    let media = import_folder(&mut source, &dir);
    source.execute("clip.sourceSettings", json!({"items": [media.0], "exposure": 0.5, "temperature": 5000.5, "tint": -10.25, "demosaic": "fast"})).unwrap();
    let raw_params = json!({"item": media.0});
    let settings = source.execute("media.rawInfo", raw_params.clone()).unwrap()["settings"].clone();
    assert_eq!(settings["exposure"], 0.5);
    assert_eq!((settings["temperature"].as_f64(), settings["tint"].as_f64()), (Some(5000.5), Some(-10.25)));

    let older = filmcraft_format::RAW_SCHEMA - 1;
    for schema in [older, filmcraft_format::RAW_SCHEMA] {
        let path = dir.join(format!("raw-v{schema}.fcproj"));
        source.execute("file.saveCopy", json!({"path": path})).unwrap();
        if schema < filmcraft_format::RAW_SCHEMA {
            // a document that says it is from the schema before camera raw settings
            let mut document: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            document["schema_version"] = json!(schema);
            std::fs::write(&path, serde_json::to_vec(&document).unwrap()).unwrap();
        }

        let mut session = Session::default();
        let opened = session.execute("file.open", json!({"path": path})).unwrap();
        assert_eq!(opened["schemaVersion"], schema);
        session.execute("file.save", json!({})).unwrap();

        let mut reopened = Session::default();
        let opened = reopened.execute("file.open", json!({"path": path})).unwrap();
        assert_eq!(opened["schemaVersion"], filmcraft_format::RAW_SCHEMA);
        assert_eq!(reopened.execute("media.rawInfo", raw_params.clone()).unwrap()["settings"], settings);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn hostile_parameters_change_nothing() {
    let dir = tmp_dir("raw-hostile");
    let mut s = demo();
    let id = import_folder(&mut s, &dir);
    s.execute("clip.sourceSettings", json!({"items": [id.0], "exposure": 0.25})).unwrap();
    let project = s.project.clone();
    let undo = s.history.undo.len();
    let too_many: Vec<u64> = vec![id.0; 10_001];
    let bad = [
        json!({"items": [id.0], "exposure": 9.0}),
        json!({"items": [id.0], "exposure": -1e308}),
        json!({"items": [id.0], "exposure": "bright"}),
        json!({"items": [id.0], "temperature": 100}),
        json!({"items": [id.0], "temperature": 1e9}),
        json!({"items": [id.0], "temperature": 5000, "tint": 151}),
        json!({"items": [id.0], "tint": 10}),
        json!({"items": [id.0], "whiteBalance": "custom"}),
        json!({"items": [id.0], "whiteBalance": "asShot", "temperature": 5000}),
        json!({"items": [id.0], "whiteBalance": "daylight"}),
        json!({"items": [id.0], "whiteBalance": 7}),
        json!({"items": [id.0], "highlights": "recover"}),
        json!({"items": [id.0], "highlights": 3}),
        json!({"items": [id.0], "demosaic": "ultra"}),
        json!({"items": [id.0], "output": "rec2020"}),
        json!({"items": [999_999], "exposure": 1.0}),
        json!({"items": "all", "exposure": 1.0}),
        json!({"items": {"a": 1}, "exposure": 1.0}),
        json!({"items": too_many, "exposure": 1.0}),
        json!({"items": [-1, 1.5, "x", null], "exposure": 1.0}),
        json!({"items": [id.0], "reset": "yes"}),
        json!([1, 2]),
        json!("exposure"),
    ];
    for p in bad {
        assert!(s.execute("clip.sourceSettings", p.clone()).is_err(), "{p} was accepted");
        assert!(std::sync::Arc::ptr_eq(&project, &s.project) || *project == *s.project, "{p} changed the project");
        assert_eq!(s.history.undo.len(), undo, "{p} added an undo step");
    }
    assert!(s.execute("media.rawInfo", json!({})).is_err());
    assert!(s.execute("media.rawInfo", json!({"item": 999_999})).is_err());
    assert!(s.execute("media.rawInfo", json!({"item": "x"})).is_err());
    assert!(s.execute("media.rawInfo", json!({"item": -3})).is_err());
}

#[test]
fn only_camera_raw_footage_has_source_settings() {
    let mut s = demo();
    // the demo's footage is generated, not camera raw: the dialog says why, settings are refused
    let demo_item = s.project.items.values().find(|i| i.as_media().is_some()).unwrap().id;
    let info = s.execute("media.rawInfo", json!({"item": demo_item.0})).unwrap();
    assert_eq!((info["raw"].clone(), info["settings"].clone()), (json!(false), Value::Null));
    assert!(info["message"].as_str().unwrap().contains("no source settings"), "{info}");
    let undo = s.history.undo.len();
    assert!(s.execute("clip.sourceSettings", json!({"items": [demo_item.0], "exposure": 1.0})).is_err());
    assert_eq!(s.history.undo.len(), undo);
    let c = crate::find_command("clip.sourceSettings").unwrap();
    s.state.project_selection = vec![];
    s.state.selection.clear();
    assert!((c.enabled)(&s).is_err(), "nothing selected");
    s.state.project_selection = vec![demo_item];
    assert!((c.enabled)(&s).is_ok());
    assert_eq!(c.menu, &["Clip"]);
    // selected raw footage enables it, and the selection is the default target
    let dir = tmp_dir("raw-enabled");
    let id = import_folder(&mut s, &dir);
    s.state.project_selection = vec![id];
    assert!((c.enabled)(&s).is_ok());
    s.execute("clip.sourceSettings", json!({"exposure": 0.5})).unwrap();
    assert_eq!(raw_of(&s, id).unwrap().exposure, 0.5);
    // `items` that is not a list of ids is refused, not taken as "the selection"
    for items in [json!("all"), json!({"a": 1}), json!(7)] {
        assert!(s.execute("clip.sourceSettings", json!({"items": items, "exposure": 2.0})).is_err(), "{items}");
    }
    assert_eq!(raw_of(&s, id).unwrap().exposure, 0.5);
}

/// A host that reads no file: resolving a source must reuse what is already open.
struct NoFileReads;

impl crate::Services for NoFileReads {
    fn read_file(&self, path: &str) -> std::io::Result<Vec<u8>> {
        panic!("the RAW clip reopened {path}");
    }

    fn write_file(&self, _path: &str, _data: &[u8]) -> std::io::Result<()> {
        panic!("resolving a source must not write a file");
    }
}

fn assert_cached_raw_development(s: &Session, id: ItemId, expected: f32) {
    let source = s.media.full_res_source(&s.project, id, &NoFileReads).unwrap();
    for channel in centre(&source, 0) {
        assert!((channel - expected).abs() < 3e-3, "developed frame: {channel}, expected {expected}");
    }
}

/// AV213's report: a CinemaDNG folder is stored by its first frame, so when that frame changed,
/// Refresh opened the one frame and the item became a still (one picture, a still's duration).
#[test]
fn a_cinemadng_folder_whose_first_frame_changed_is_refreshed_as_a_sequence() {
    let dir = tmp_dir("raw-folder-refresh");
    let mut s = demo();
    let id = import_folder(&mut s, &dir);
    let info = |s: &Session| s.project.item(id).unwrap().as_media().unwrap().info.clone();
    let before = info(&s);
    assert_eq!(before.kind, filmcraft_media::MediaKind::ImageSequence);
    s.execute("clip.sourceSettings", json!({"items": [id.0], "exposure": 1.0})).unwrap();
    assert_eq!(s.execute("media.refreshChanged", json!({})).unwrap()["refreshed"], json!([]));
    std::thread::sleep(std::time::Duration::from_millis(30));
    std::fs::write(dir.join("A001_C003_000000.dng"), frame(0.05)).unwrap();
    assert_eq!(s.execute("media.refreshChanged", json!({})).unwrap()["refreshed"], json!([id.0]));
    let after = info(&s);
    assert_eq!(after.kind, filmcraft_media::MediaKind::ImageSequence, "the folder stays a clip, not a still");
    assert_eq!((after.duration, after.frame_rate()), (before.duration, before.frame_rate()));
    // the new first frame, the folder's other frames, still developed with the item's settings
    for (i, want) in [(0, 0.05), (1, level(1)), (2, level(2))] {
        let c = full_res_rgb(&s, id, i);
        assert!((c[0] - 2.0 * want as f32).abs() < 3e-3, "frame {i}: {c:?}");
    }
    assert_eq!(raw_of(&s, id).unwrap().exposure, 1.0);
}

#[test]
fn refreshed_raw_clip_reuses_the_open_source_with_its_development_settings() {
    let dir = tmp_dir("raw-refresh");
    let path = dir.join("A001_C007.mxf");
    write_mxf(&path, "A001_C007", 0.0);
    let mut s = demo();
    let id = item_of(&s.execute("file.import", json!({"paths": [path.to_string_lossy()]})).unwrap());
    s.execute("clip.sourceSettings", json!({"items": [id.0], "exposure": 1.0})).unwrap();
    assert_eq!(s.execute("media.refreshChanged", json!({})).unwrap()["refreshed"], json!([]));
    std::thread::sleep(std::time::Duration::from_millis(30));
    write_mxf(&path, "A001_C007", 0.1);
    assert_eq!(s.execute("media.refreshChanged", json!({})).unwrap()["refreshed"], json!([id.0]));

    assert_cached_raw_development(&s, id, (2.0 * (level(0) + 0.1)) as f32);
    // the settings are still the item's, and export develops with them too
    assert_eq!(raw_of(&s, id).unwrap().exposure, 1.0);
    same(export_rgb(&s, id, 0), full_res_rgb(&s, id, 0), "export after refresh");
}

#[test]
fn relinked_raw_clip_reuses_the_open_source_with_its_development_settings() {
    let dir = tmp_dir("raw-relink");
    let old = dir.join("A001_C008.mxf");
    let replacement = dir.join("A001_C009.mxf");
    write_mxf(&old, "A001_C008", 0.0);
    write_mxf(&replacement, "A001_C009", 0.2);
    let mut s = demo();
    let id = item_of(&s.execute("file.import", json!({"paths": [old.to_string_lossy()]})).unwrap());
    s.execute("clip.sourceSettings", json!({"items": [id.0], "exposure": 1.0})).unwrap();
    s.execute("media.relink", json!({"item": id.0, "path": replacement.to_string_lossy(), "force": true, "relinkOthers": false})).unwrap();

    assert_cached_raw_development(&s, id, (2.0 * (level(0) + 0.2)) as f32);
    assert_eq!(raw_of(&s, id).unwrap().exposure, 1.0);
    // undoing the relink goes back to the old file, still developed with the settings
    s.execute("edit.undo", json!({})).unwrap();
    for channel in full_res_rgb(&s, id, 0) {
        assert!((channel - (2.0 * level(0)) as f32).abs() < 3e-3, "{channel}");
    }
}

#[test]
fn export_develops_the_mxf_with_its_source_settings() {
    let dir = tmp_dir("raw-export");
    let mut s = demo();
    let mxf = dir.join("A001_C005.mxf");
    write_mxf(&mxf, "A001_C005", 0.0);
    let id = item_of(&s.execute("file.import", json!({"paths": [mxf.to_string_lossy()]})).unwrap());
    let base = full_res_rgb(&s, id, 2);
    same(export_rgb(&s, id, 2), base, "as shot");
    s.execute("clip.sourceSettings", json!({"items": [id.0], "exposure": 1.0})).unwrap();
    let bright = full_res_rgb(&s, id, 2);
    assert!((bright[1] - 2.0 * base[1]).abs() < 3e-3, "{bright:?} vs {base:?}");
    same(export_rgb(&s, id, 2), bright, "exposure +1");
    s.execute("edit.undo", json!({})).unwrap();
    same(export_rgb(&s, id, 2), base, "undo");
    s.execute("edit.redo", json!({})).unwrap();
    same(export_rgb(&s, id, 2), bright, "redo");
    s.execute("clip.sourceSettings", json!({"items": [id.0], "reset": true})).unwrap();
    same(export_rgb(&s, id, 2), base, "reset");
    s.execute("clip.sourceSettings", json!({"items": [id.0], "whiteBalance": "custom", "temperature": 3200})).unwrap();
    let warm = export_rgb(&s, id, 1);
    assert!(warm[2] > 1.3 * warm[0], "3200 K on D65 footage: {warm:?}");
    same(warm, full_res_rgb(&s, id, 1), "custom white balance");
}

#[test]
fn a_proxy_does_not_stand_in_for_camera_raw_footage() {
    let dir = tmp_dir("raw-proxy");
    let mut s = demo();
    let mxf = dir.join("A001_C006.mxf");
    write_mxf(&mxf, "A001_C006", 0.0);
    let proxy = dir.join("A001_C006_proxy.mxf");
    write_mxf(&proxy, "A001_C006_proxy", 0.4);
    let id = item_of(&s.execute("file.import", json!({"paths": [mxf.to_string_lossy()]})).unwrap());
    let base = rgb(&s, id, 2);
    crate::proxies::attach(&mut s, &[(id, proxy.to_string_lossy().to_string())], true).unwrap();
    s.media.set_use_proxies(true);
    same(rgb(&s, id, 2), base, "proxies on");
    s.execute("clip.sourceSettings", json!({"items": [id.0], "exposure": 1.0})).unwrap();
    let bright = rgb(&s, id, 2);
    assert!((bright[1] - 2.0 * base[1]).abs() < 3e-3, "{bright:?} vs {base:?}");
    s.execute("clip.sourceSettings", json!({"items": [id.0], "whiteBalance": "custom", "temperature": 3200})).unwrap();
    let warm = rgb(&s, id, 2);
    assert!(warm[2] > 1.3 * warm[0], "3200 K on D65 footage: {warm:?}");
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    same(rgb(&s, id, 2), base, "undo");
}

/// A project file whose camera raw settings were edited by hand (out of range, not finite) opens,
/// and the footage develops within range instead of failing or panicking.
#[test]
fn hostile_settings_in_a_project_file_develop_within_range() {
    let dir = tmp_dir("raw-hostile-file");
    let mut s = demo();
    let id = import_folder(&mut s, &dir);
    let base = rgb(&s, id, 1);
    s.execute("clip.sourceSettings", json!({"items": [id.0], "exposure": 1.0})).unwrap();
    let path = dir.join("hostile.fcproj");
    s.execute("file.saveAs", json!({"path": path})).unwrap();
    // out-of-range exposure and white balance, as a hand-edited file could have them
    fn edit(v: &mut Value, n: &mut usize) {
        match v {
            Value::Object(o) => {
                if let Some(raw) = o.get_mut("raw").filter(|r| r.get("exposure").is_some()) {
                    raw["exposure"] = json!(1e300);
                    raw["white_balance"] = json!({"Custom": {"temperature": -5.0, "tint": 1e200}});
                    *n += 1;
                }
                o.values_mut().for_each(|v| edit(v, n));
            }
            Value::Array(a) => a.iter_mut().for_each(|v| edit(v, n)),
            _ => {}
        }
    }
    let mut document: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let mut n = 0;
    edit(&mut document, &mut n);
    assert_eq!(n, 1, "the settings are in the file once");
    std::fs::write(&path, serde_json::to_vec(&document).unwrap()).unwrap();
    let mut t = Session::default();
    t.execute("file.open", json!({"path": path})).unwrap();
    let r = raw_of(&t, id).unwrap();
    assert_eq!(r.exposure, 1e300);
    // the exposure is held at +8 stops, the white balance is the camera's
    let now = rgb(&t, id, 1);
    assert!(now.iter().all(|v| v.is_finite()), "{now:?}");
    assert!((now[1] - 256.0 * base[1]).abs() < 0.05 * 256.0 * base[1], "{now:?} vs {base:?}");
    // the dialog's description still works, and a new valid setting replaces the bad ones
    assert_eq!(t.execute("media.rawInfo", json!({"item": id.0})).unwrap()["raw"], true);
    t.execute("clip.sourceSettings", json!({"items": [id.0], "reset": true})).unwrap();
    same(rgb(&t, id, 1), base, "reset");
}
