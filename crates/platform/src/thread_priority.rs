//! Scheduling priority of background work (ADR 0002): the threads of an export, Render Previews or
//! proxy job ([`filmcraft_export::on_own_threads`], and the render pool and decode-ahead thread an
//! export makes for such a job) run at the default quality-of-service class with the lowest
//! relative priority, below the monitors' frame workers (the default class at 0) and the
//! user-interactive main thread, so editing stays responsive while an export runs. Not the utility
//! class: macOS runs utility threads on the efficiency cores first, and an export of a sequence
//! with effects took 15 % longer on an idle M4 Max. A thread these threads create starts at the
//! default class at 0 again (macOS does not pass the class on), so decoders an export opens keep
//! their priority.

/// The relative priority of background job threads within the default class: the lowest
/// (`QOS_MIN_RELATIVE_PRIORITY`).
const RELATIVE_PRIORITY: i32 = -15;

/// Lower the calling thread below the default class's other threads. A thread the system refuses
/// stays as it was, and the error says why.
pub fn lower_current_thread() -> std::io::Result<()> {
    // SAFETY: `pthread_set_qos_class_self_np` changes only the calling thread's own scheduling
    // class; it takes two plain integers and has no memory-safety preconditions.
    let r = unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_DEFAULT, RELATIVE_PRIORITY) };
    if r == 0 { Ok(()) } else { Err(std::io::Error::from_raw_os_error(r)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The calling thread's QoS class (as its raw value) and relative priority.
    fn class() -> (u32, i32) {
        let mut class = libc::qos_class_t::QOS_CLASS_UNSPECIFIED;
        let mut relative = 0;
        // SAFETY: `pthread_self` is the calling thread, alive for the call; both out-pointers are
        // valid, writable locals.
        let r = unsafe { libc::pthread_get_qos_class_np(libc::pthread_self(), &mut class, &mut relative) };
        assert_eq!(r, 0);
        (class as u32, relative)
    }

    #[test]
    fn lowers_only_the_calling_thread() {
        let default = libc::qos_class_t::QOS_CLASS_DEFAULT as u32;
        std::thread::spawn(move || {
            assert_eq!(class(), (default, 0));
            lower_current_thread().unwrap();
            assert_eq!(class(), (default, RELATIVE_PRIORITY));
            // a thread it creates is not lowered with it
            let child = std::thread::spawn(class).join().unwrap();
            assert_eq!(child, (default, 0));
        })
        .join()
        .unwrap();
    }

    /// What `register` installs: an export run as a background job renders on threads of the
    /// default class at the lowest relative priority, its render pool's included, while an export
    /// called from a plain thread keeps the default priority (ADR 0002).
    #[test]
    fn a_background_exports_threads_run_at_the_lowest_relative_priority() {
        use std::collections::BTreeSet;
        use std::sync::{Arc, Mutex};

        use filmcraft_export::{ExportSettings, Format, Progress};
        use filmcraft_media::generators::GeneratorSource;
        use filmcraft_media::{DemoScene, Generator, MediaSource, SharedSource};
        use filmcraft_project::{ItemId, ItemKind, Label, MediaClip, MediaRef, Project, SequenceSettings, TrackKind};
        use filmcraft_time::{FrameRate, Tick, TimeRange};

        /// Notes the class and relative priority of every thread that asks for a source.
        struct Noting(SharedSource, ItemId, Mutex<BTreeSet<(String, u32, i32)>>);
        impl filmcraft_render::SourceProvider for Noting {
            fn source(&self, item: ItemId) -> Option<SharedSource> {
                let (c, r) = class();
                self.2.lock().unwrap().insert((std::thread::current().name().unwrap_or("").to_string(), c, r));
                (item == self.1).then(|| self.0.clone())
            }
        }

        crate::register();
        let (w, h, rate) = (64, 36, FrameRate::FPS_24);
        let dur = rate.tick_of(48);
        let scene = Generator::Demo(DemoScene::CityNight);
        let src = GeneratorSource::new(scene.clone(), w, h, rate, dur);
        let mut p = Project::new("qos");
        let clip = MediaClip {
            media: MediaRef::Generator(scene),
            info: src.info().clone(),
            interpret: Default::default(),
            mark_in: None,
            mark_out: None,
            markers: vec![],
            offline: false,
            proxy: None,
            identity: None,
        };
        let item = p.add_item("scene", Label::Iris, ItemKind::Media(clip), None);
        let seq = p.new_sequence("s", SequenceSettings { width: w, height: h, frame_rate: rate, ..Default::default() }, 1, 0, None);
        let v = p.make_track_item(item, TrackKind::Video, Tick::ZERO, TimeRange::new(Tick::ZERO, dur), rate).unwrap();
        p.sequence_mut(seq).unwrap().video_tracks[0].items.push(v);
        let p = Arc::new(p);
        let dir = filmcraft_testkit::workspace_root().join("target").join("export-tests").join(format!("platform-qos-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src: SharedSource = Arc::new(src);
        let run = |background: bool| {
            let noting = Noting(src.clone(), item, Mutex::default());
            let path = dir.join(format!("qos-{background}.mov")).to_string_lossy().into_owned();
            let settings =
                ExportSettings { format: Format::Mjpeg, path, include_audio: false, gpu_rendering: filmcraft_export::GpuRendering::Off, ..Default::default() };
            let export = || filmcraft_export::export(&p, seq, &settings, &noting, &Progress::default());
            // from a thread of its own, as the engine runs a job
            std::thread::scope(|s| s.spawn(|| if background { filmcraft_export::on_own_threads(0, export) } else { export() }).join().unwrap()).unwrap();
            noting.2.into_inner().unwrap()
        };
        let default = libc::qos_class_t::QOS_CLASS_DEFAULT as u32;
        let lowered = run(true);
        let rendered: Vec<_> = lowered.iter().filter(|(name, ..)| name.starts_with("filmcraft-export-render-")).collect();
        assert!(!rendered.is_empty(), "frames rendered on {lowered:?}");
        assert!(lowered.iter().all(|(_, c, r)| (*c, *r) == (default, RELATIVE_PRIORITY)), "a background export's threads: {lowered:?}");
        let plain = run(false);
        assert!(plain.iter().all(|(_, c, r)| (*c, *r) == (default, 0)), "an export from a plain thread: {plain:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
