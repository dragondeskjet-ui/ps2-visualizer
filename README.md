# PS2-Visualizer — Reproductor Hi-Fi & Visualizador 3D Liquid Glass

Reproductor de audio de alta fidelidad y bajo consumo en **Rust** para macOS (optimizado para Mac Intel, incluida arquitectura Ivy Bridge / Intel HD Graphics 4000), con visualizador de partículas 3D estilo **Winamp / PlayStation 2** e interfaz **Liquid Glass**.

## Arquitectura del Plan

1. **Fase 1 — Motor de Audio Hi-Fi (Actual)**
   - Decodificación nativa en `f32` con **Symphonia** (`FLAC`, `ALAC`, `AAC`, `MP3`, `MP4/M4A`, `WAV`, `OGG`).
   - Salida **CoreAudio** (`cpal`) con **buffer circular SPSC sin bloqueos (`ringbuf`)**.
   - Ajuste automático de frecuencia de muestreo (**Bit-Accurate** cuando el DAC lo soporta), *fold-down* multicanal (5.1/7.1 → Estéreo) y limitador suave transparente.
   - *Tap* lock-free de PCM preparado para el analizador espectral de la Fase 2.

2. **Fase 2 — Visualizador 3D PS2 + FFT**
   - `wgpu` (backend Metal) con *GPU Instancing* + *additive blending* y brillo radial procedural.
   - Análisis espectral en tiempo real con `realfft` (sub-bajos, bajos, medios, agudos y detección de *beat*).

3. **Fase 3 — Interfaz Liquid Glass**
   - Ventana translúcida nativa de macOS (`NSVisualEffectView`) + overlay `egui-wgpu` con controles flotantes auto-ocultables y *drag & drop*.

4. **Fase 4 — Dolby Digital & Pulido**
   - Integración con **macOS AudioToolbox** para decodificación nativa de pistas **Dolby AC-3 / E-AC-3**.

## Uso rápido (Fase 1)

```bash
cargo run -- /ruta/a/tu/cancion.flac
```

Comandos interactivos en terminal:
- `p` — Pausar / Reanudar
- `+` / `-` — Subir / Bajar volumen
- `s <segundos>` — Saltar a un segundo exacto (ej. `s 45`)
- `info` — Ver telemetría del stream (códec, sample rate, DAC, tiempo)
- `q` — Salir

## Pruebas

```bash
cargo test
```
