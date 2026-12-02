# PS2-Visualizer — Reproductor Hi-Fi & Visualizador 3D Liquid Glass

Reproductor de audio de alta fidelidad y bajo consumo en **Rust** para macOS (optimizado para Mac Intel, incluida arquitectura Ivy Bridge / Intel HD Graphics 4000), con visualizador de partículas 3D estilo **Winamp / PlayStation 2** e interfaz **Liquid Glass**.

## Arquitectura del Plan

1. **Fase 1 — Motor de Audio Hi-Fi** ✅
   - Decodificación nativa en `f32` con **Symphonia** (`FLAC`, `ALAC`, `AAC`, `MP3`, `MP4/M4A`, `WAV`, `OGG`).
   - Salida **CoreAudio** (`cpal`) con **buffer circular SPSC sin bloqueos (`ringbuf`)**.
   - Ajuste automático de frecuencia de muestreo (**Bit-Accurate** cuando el DAC lo soporta), *fold-down* multicanal (5.1/7.1 → Estéreo) y limitador suave transparente.

2. **Fase 2 — Visualizador 3D PS2 + FFT** ✅
   - `wgpu` (Metal) con **12,000 partículas 3D instanciadas**, *additive blending* y brillo radial procedural (sin *blur* costoso).
   - Análisis espectral en tiempo real con **`realfft`** (ventana de Hann, 32 bandas logarítmicas, sub-bajos/bajos/medios/agudos y detección adaptativa de *beat*).

3. **Fase 3 — Interfaz Liquid Glass (Actual)** ✅
   - Ventana edge-to-edge en macOS con barra de título transparente.
   - Overlay **`egui-wgpu`** estilo **Liquid Glass** con cápsula superior de telemetría Hi-Fi, mini espectro en vivo, dock inferior flotante, *seek scrubber*, selector nativo `+ Abrir` (`NSOpenPanel`), **cola de reproducción** y auto-ocultamiento suave cuando no mueves el ratón.

4. **Fase 4 — Dolby Digital & Pulido**
   - Integración con **macOS AudioToolbox** para decodificación nativa de pistas **Dolby AC-3 / E-AC-3**.

## Controles (Fase 3)

Haz clic en **`+ Abrir`** o arrastra archivos o carpetas completas de música directamente sobre la ventana 3D:

- `1` / `2` / `3` — Cambiar preset 3D (*PS2 Nebula*, *Cyber Vortex*, *Aurora Ribbon*)
- `Espacio` — Pausar / Reanudar
- `Q` — Mostrar / Ocultar la cola de reproducción
- `↑` / `↓` o `+` / `-` — Subir / Bajar volumen
- `←` / `→` — Retroceder / Avanzar 5 segundos
- `Esc` — Salir
