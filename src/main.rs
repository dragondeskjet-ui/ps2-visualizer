use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;

use anyhow::Result;
use ps2_visualizer::audio::player::{HiFiPlayer, PlaybackSnapshot};

fn main() -> Result<()> {
    println!("==============================================================");
    println!("  PS2-Visualizer // Fase 1: Motor de Audio Hi-Fi (macOS)");
    println!("  Códecs: FLAC, ALAC, AAC, MP3, MP4/M4A, WAV, OGG");
    println!("==============================================================");
    println!("Comandos: [p] Pausa | [+] [-] Volumen | [s <seg>] Seek | [info] | [q] Salir");
    println!("También puedes arrastrar un archivo a la terminal y pulsar Enter.\n");

    let mut player: Option<HiFiPlayer> = None;
    let mut current_volume: f32 = 0.80;

    if let Some(arg) = std::env::args().nth(1) {
        let path = clean_dragged_path(&arg);
        match start_track(&path, current_volume) {
            Ok(p) => player = Some(p),
            Err(e) => eprintln!("Error al abrir '{}': {e:#}", path.display()),
        }
    } else {
        print!("Ruta del archivo de audio (o arrastra aquí): ");
        io::stdout().flush()?;
    }

    let (line_tx, line_rx) = mpsc::channel::<String>();
    thread::spawn(move || {
        let stdin = io::stdin();
        for line in stdin.lock().lines() {
            match line {
                Ok(text) => {
                    if line_tx.send(text).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });

    loop {
        if let Ok(raw_line) = line_rx.recv_timeout(std::time::Duration::from_millis(250)) {
            let cmd = raw_line.trim();
            if cmd.is_empty() {
                continue;
            }

            if cmd.eq_ignore_ascii_case("q") || cmd.eq_ignore_ascii_case("quit") {
                break;
            } else if cmd.eq_ignore_ascii_case("p") || cmd.eq_ignore_ascii_case("pause") {
                if let Some(p) = &player {
                    let paused = p.toggle_pause();
                    println!("{}", if paused { "[Pausado]" } else { "[Reproduciendo]" });
                } else {
                    println!("No hay ninguna pista cargada.");
                }
            } else if cmd == "+" {
                current_volume = (current_volume + 0.10).min(1.0);
                if let Some(p) = &player {
                    p.set_volume(current_volume);
                }
                println!("Volumen: {:.0}%", current_volume * 100.0);
            } else if cmd == "-" {
                current_volume = (current_volume - 0.10).max(0.0);
                if let Some(p) = &player {
                    p.set_volume(current_volume);
                }
                println!("Volumen: {:.0}%", current_volume * 100.0);
            } else if cmd.eq_ignore_ascii_case("info") {
                if let Some(p) = &player {
                    print_snapshot(&p.snapshot());
                } else {
                    println!("No hay ninguna pista cargada.");
                }
            } else if let Some(rest) = cmd.strip_prefix("s ") {
                if let (Some(p), Ok(secs)) = (&player, rest.trim().parse::<f64>()) {
                    p.seek(secs);
                    println!("Saltando a {secs:.1}s...");
                } else {
                    println!("Uso: s <segundos> (ej: s 45)");
                }
            } else {
                let candidate = cmd.strip_prefix("open ").unwrap_or(cmd);
                let path = clean_dragged_path(candidate);
                if let Some(mut old) = player.take() {
                    old.stop();
                }
                match start_track(&path, current_volume) {
                    Ok(p) => player = Some(p),
                    Err(e) => eprintln!("Error al abrir '{}': {e:#}", path.display()),
                }
            }
        }

        if let Some(p) = &player {
            let snap = p.snapshot();
            if let Some(err) = &snap.last_error {
                eprintln!("\n[Error de reproducción]: {err}");
                player = None;
            } else if snap.finished {
                println!("\n[Pista finalizada]. Arrastra otra canción o escribe 'q' para salir.");
                player = None;
            }
        }
    }

    if let Some(mut p) = player {
        p.stop();
    }
    println!("Hasta luego.");
    Ok(())
}

fn start_track(path: &Path, volume: f32) -> Result<HiFiPlayer> {
    let (player, _viz_tap) = HiFiPlayer::play_file(path, volume)?;
    print_snapshot(&player.snapshot());
    Ok(player)
}

fn print_snapshot(snap: &PlaybackSnapshot) {
    let title = snap.track.title.as_deref().unwrap_or(&snap.track.path);
    let artist = snap.track.artist.as_deref().unwrap_or("Artista desconocido");
    let duration = snap
        .track
        .duration_secs
        .map(format_time)
        .unwrap_or_else(|| "--:--".to_string());
    let pos = format_time(snap.position_secs);
    let rate_mode = if snap.track.sample_rate == snap.output_sample_rate {
        "Bit-Accurate"
    } else {
        "Resampled"
    };
    let bits = snap
        .track
        .bits_per_sample
        .map(|b| format!("{b}-bit"))
        .unwrap_or_else(|| "f32".to_string());

    println!("\n▶  {title} — {artist}");
    if let Some(album) = &snap.track.album {
        println!("   Álbum: {album}");
    }
    println!(
        "   Códec: {} | {} | {} Hz -> {} Hz ({}) | {} ch",
        snap.track.codec,
        bits,
        snap.track.sample_rate,
        snap.output_sample_rate,
        rate_mode,
        snap.track.channels
    );
    println!(
        "   DAC: {} | Tiempo: {pos} / {duration} | Volumen: {:.0}%",
        snap.output_device,
        snap.volume * 100.0
    );
}

fn format_time(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    format!("{:02}:{:02}", total / 60, total % 60)
}

/// Cleans quotes and backslash-escaped spaces from paths dragged into macOS Terminal.
fn clean_dragged_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim().trim_matches('\'').trim_matches('"');
    let unescaped = trimmed.replace("\\ ", " ");
    PathBuf::from(unescaped)
}
