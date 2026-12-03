//! Background jobs (exports, the export queue, Render Previews, proxies) run on threads of their
//! own (ADR 0002, upstream `background_job_threads.rs` and `queued_media_jobs.rs`, one binary here).
//!
//! The monitors render their frames on the global rayon pool: an export sharing it kept every
//! thread busy, so the frames of a scrub or a play during an export queued behind the export's
//! work. With every thread of the global pool held, an export started in the background must still
//! finish.
//!
//! Background jobs hold no more pool threads than the machine has cores: an export and Render
//! Previews at once each made a pool of their own. Its own test binary: the start hook it installs
//! counts every background pool's threads in the process. (Each export still renders its frames on
//! a render pool of its own, `filmcraft-export-render-N`, gone with the export, and may decode ahead
//! on a thread of its own: those are not the shared pool and are not counted.)

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, Once, PoisonError};
use std::time::{Duration, Instant};

use filmcraft_engine::Session;
use serde_json::{Value, json};

/// Threads of the background pools (`filmcraft-export-N`) started in this process.
static STARTED: AtomicUsize = AtomicUsize::new(0);

fn count() {
    let name = std::thread::current().name().map(str::to_owned).unwrap_or_default();
    if name.strip_prefix("filmcraft-export-").is_some_and(|n| n.parse::<usize>().is_ok()) {
        STARTED.fetch_add(1, Ordering::SeqCst);
    }
}

/// Installs the counting hook before any job of this binary can make a pool.
fn counting() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| filmcraft_export::register_background_thread_start(count));
}

/// Holds every thread of the global rayon pool until dropped.
struct GlobalPoolHeld(Arc<(Mutex<bool>, Condvar)>);

impl GlobalPoolHeld {
    fn new() -> Self {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        // made first, so a failed start below unwinds through its drop and lets the threads go
        let held = Self(gate.clone());
        let started = Arc::new(AtomicUsize::new(0));
        let (g, n) = (gate.clone(), started.clone());
        rayon::spawn_broadcast(move |_| {
            n.fetch_add(1, Ordering::SeqCst);
            let (open, cv) = &*g;
            let mut open = open.lock().unwrap_or_else(PoisonError::into_inner);
            while !*open {
                open = cv.wait(open).unwrap_or_else(PoisonError::into_inner);
            }
        });
        let t0 = Instant::now();
        while started.load(Ordering::SeqCst) < rayon::current_num_threads() {
            assert!(t0.elapsed() < Duration::from_secs(10), "the global pool's threads did not all start");
            std::thread::sleep(Duration::from_millis(1));
        }
        held
    }
}

impl Drop for GlobalPoolHeld {
    fn drop(&mut self) {
        let (open, cv) = &*self.0;
        *open.lock().unwrap_or_else(PoisonError::into_inner) = true;
        cv.notify_all();
    }
}

fn scratch(name: &str) -> std::path::PathBuf {
    let d = filmcraft_testkit::workspace_root().join("target").join("export-tests").join(format!("engine-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Poll `jobs.list` until every job in `ids` has finished (or `limit` passes); their entries.
fn wait_for(s: &mut Session, ids: &[u64], limit: Duration) -> Vec<Value> {
    let t0 = Instant::now();
    loop {
        let jobs = s.execute("jobs.list", json!({})).unwrap();
        let mine: Vec<Value> = jobs.as_array().unwrap().iter().filter(|j| ids.iter().any(|id| j["id"] == json!(id))).cloned().collect();
        if (mine.len() == ids.len() && mine.iter().all(|j| j["finished"] == true)) || t0.elapsed() > limit {
            return mine;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_background_export_does_not_wait_for_the_global_pool() {
    counting();
    let mut s = Session::default();
    s.execute("file.openDemoProject", json!({})).unwrap();
    let dir = scratch("own-threads");
    let out = dir.join("Demo.mov").to_string_lossy().to_string();
    let held = GlobalPoolHeld::new();
    let r = s.execute("file.exportMedia", json!({"path": out, "format": "mjpeg", "range": "custom", "startSeconds": 0, "endSeconds": 0.25})).unwrap();
    let id = r["job"].as_u64().unwrap();
    let job = wait_for(&mut s, &[id], Duration::from_secs(60)).pop().unwrap_or(Value::Null);
    drop(held);
    assert_eq!(job["finished"], json!(true), "the export waited for the global pool: {job}");
    assert!(job["result"]["error"].is_null(), "{job}");
    assert!(std::fs::metadata(&out).is_ok_and(|m| m.len() > 0), "no file written");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn background_jobs_never_start_more_threads_than_cores() {
    counting();
    let dir = scratch("queued");
    let mut s = Session::default();
    s.execute("file.openDemoProject", json!({})).unwrap();
    let clip = dir.join("clip.mov").to_string_lossy().to_string();
    let r = s.execute("file.exportMedia", json!({"path": clip, "format": "mjpeg", "range": "custom", "startSeconds": 0, "endSeconds": 0.25})).unwrap();
    let made = wait_for(&mut s, &[r["job"].as_u64().unwrap()], Duration::from_secs(60));
    assert!(made.iter().all(|j| j["result"]["error"].is_null()), "{made:?}");

    let r = s.execute("file.import", json!({"paths": [clip]})).unwrap();
    let item = r["items"][0].as_u64().unwrap();
    let jobs: Vec<u64> = (0..3)
        .map(|_| {
            let r = s.execute("media.createProxies", json!({"items": [item], "preset": "prores_proxy_half"})).unwrap();
            r["job"]["job"].as_u64().or_else(|| r["job"].as_u64()).unwrap_or_else(|| panic!("{r}"))
        })
        .collect();
    let done = wait_for(&mut s, &jobs, Duration::from_secs(120));
    assert!(done.len() == 3 && done.iter().all(|j| j["finished"] == true && j["result"]["error"].is_null()), "{done:?}");
    let started = STARTED.load(Ordering::SeqCst);
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    assert!(started >= 1, "the jobs started no pool threads");
    assert!(started <= cores, "{started} pool threads for an export and three proxy jobs ({cores} cores)");
    let _ = std::fs::remove_dir_all(&dir);
}
