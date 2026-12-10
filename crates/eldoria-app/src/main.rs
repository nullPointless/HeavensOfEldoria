//! Heavens of Eldoria — an open-source voxel world in pure Rust.

use winit::event_loop::EventLoop;

fn main() -> anyhow::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .format_timestamp_millis()
        .init();

    let config = eldoria::config::Config::from_env();
    log::info!("starting Heavens of Eldoria (seed {})", config.seed);

    // Warm up the rayon pool: leave one core for the main thread.
    let threads = std::thread::available_parallelism()
        .map(|n| n.get().saturating_sub(1).max(1))
        .unwrap_or(2);
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build_global()
        .ok();

    let event_loop = EventLoop::with_user_event().build()?;
    let mut eldoria = eldoria::app::Eldoria::new(config);
    event_loop.run_app(&mut eldoria)?;
    Ok(())
}
