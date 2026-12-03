//! Threads of background jobs (exports, the export queue, Render Previews, proxies; ADR 0002).
//!
//! A job runs its exports through [`on_own_threads`]: on the background pool, one thread per core
//! made the first time a job needs it and shared by every background job, so two jobs at once
//! split the cores instead of each taking them all, and the monitors, which render their frames on
//! rayon's global pool, never queue behind a job's work. A job capped below the cores
//! (`max_threads`) gets a pool of that many threads of its own.
//!
//! Every thread of those pools runs the hook of [`register_background_thread_start`] as it starts
//! (the platform layer lowers its scheduling priority there), and so do the threads an export makes
//! for such a job: its render pool ([`crate::Exporter`] renders its frames on a pool of its own,
//! as many threads as the pool it runs on, so the encoding side keeps the job's pool) and its
//! decode-ahead thread. An export called from any other thread (a test, a benchmark, an
//! interchange mixdown) keeps the priority it had.

use std::cell::Cell;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};

fn background_thread_hook() -> &'static RwLock<Option<fn()>> {
    static H: OnceLock<RwLock<Option<fn()>>> = OnceLock::new();
    H.get_or_init(|| RwLock::new(None))
}

/// Say what to run on each thread of a background job's pool as it starts ([`on_own_threads`]):
/// the platform layer lowers the thread's scheduling priority, so the monitors and the UI come
/// first while an export runs. A second registration replaces the first.
pub fn register_background_thread_start(f: fn()) {
    *background_thread_hook().write().unwrap_or_else(PoisonError::into_inner) = Some(f);
}

thread_local! {
    /// The calling thread works for a background job (see the module docs).
    static BACKGROUND: Cell<bool> = const { Cell::new(false) };
}

/// Mark the calling thread as a background job's and run the registered hook, if any, on it.
pub(crate) fn enter_background_thread() {
    BACKGROUND.with(|b| b.set(true));
    let hook = *background_thread_hook().read().unwrap_or_else(PoisonError::into_inner);
    if let Some(f) = hook {
        f();
    }
}

/// Whether the calling thread works for a background job: a thread of a pool of
/// [`on_own_threads`], or one an export made for it. The threads an export makes take this from
/// the thread that makes them.
pub(crate) fn on_background_thread() -> bool {
    BACKGROUND.with(Cell::get)
}

/// Run `f`, a background job's exports, on the background pool: one thread per core, shared by
/// every background job, so two at once (an export and Render Previews) split the cores instead
/// of each taking them all. A job capped below the cores (`max_threads`, 0 = no cap) gets a pool
/// of that many threads of its own. From a plain thread an export renders on the global pool,
/// where the monitors render their frames: those then queue behind the export's work for as long
/// as it runs. Each thread runs the hook of [`register_background_thread_start`] as it starts
/// (the platform layer lowers its priority). Runs `f` where it is called in the browser, or when
/// no pool can be made.
pub fn on_own_threads<T: Send>(max_threads: u32, f: impl FnOnce() -> T + Send) -> T {
    static SHARED: Mutex<Option<Arc<rayon::ThreadPool>>> = Mutex::new(None);
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    let pool = match usize::try_from(max_threads) {
        Ok(cap) if cap > 0 && cap < cores => background_pool(cap).map(Arc::new),
        _ => made_once(&SHARED, || background_pool(cores)),
    };
    match pool {
        Some(pool) => pool.install(f),
        None => f(),
    }
}

/// What `slot` holds, or what `make` makes, kept in `slot`. A `make` that fails (no threads to be
/// had for now) leaves the slot empty, so the next call tries again.
pub(crate) fn made_once<T>(slot: &Mutex<Option<Arc<T>>>, make: impl FnOnce() -> Option<T>) -> Option<Arc<T>> {
    let mut held = slot.lock().unwrap_or_else(PoisonError::into_inner);
    if held.is_none() {
        *held = make().map(Arc::new);
    }
    held.clone()
}

/// A pool of `threads` background threads; `None` in the browser or when the system refuses.
fn background_pool(threads: usize) -> Option<rayon::ThreadPool> {
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|i| format!("filmcraft-export-{i}"))
        .start_handler(|_| enter_background_thread())
        .build()
        .ok()
}
