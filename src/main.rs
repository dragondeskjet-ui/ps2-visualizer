use std::path::PathBuf;

use anyhow::Result;
use ps2_visualizer::viz::app::run_visualizer_app;

fn main() -> Result<()> {
    let initial_track = std::env::args().nth(1).map(|arg| clean_dragged_path(&arg));
    run_visualizer_app(initial_track)
}

fn clean_dragged_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim().trim_matches('\'').trim_matches('"');
    let unescaped = trimmed.replace("\\ ", " ");
    PathBuf::from(unescaped)
}
