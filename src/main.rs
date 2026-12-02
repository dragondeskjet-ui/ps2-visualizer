use std::path::PathBuf;

use anyhow::Result;
use ps2_visualizer::viz::{app::run_visualizer_app, screenshots};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    if let Some(first) = args.next() {
        if first == "--screenshots" {
            let out_dir = args
                .next()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("docs/screenshots"));
            return screenshots::capture_all(&out_dir);
        }
        return run_visualizer_app(Some(clean_dragged_path(&first)));
    }
    run_visualizer_app(None)
}

fn clean_dragged_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim().trim_matches('\'').trim_matches('"');
    let unescaped = trimmed.replace("\\ ", " ");
    PathBuf::from(unescaped)
}
