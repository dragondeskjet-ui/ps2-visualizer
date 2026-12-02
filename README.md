# PS2-Visualizer — Reproductor Hi-Fi & Visualizador 3D Liquid Glass

Reproductor de audio de alta fidelidad y bajo consumo en **Rust** para macOS (optimizado para Mac Intel, incluida arquitectura Ivy Bridge / Intel HD Graphics 4000), con visualizador de partículas 3D estilo **Winamp / PlayStation 2** e interfaz **Liquid Glass**.

## Capturas de Pantalla

### 1. PS2 Nebula Core + Dock Liquid Glass (FLAC 96 kHz Bit-Accurate)
![PS2 Nebula Core y HUD Liquid Glass](docs/screenshots/01-ps2-nebula-hud.png)

### 2. Cyber Vortex + Ecualizador Hi-Fi de 10 Bandas (`f32`)
![Cyber Vortex con Ecualizador Hi-Fi 10 bandas](docs/screenshots/02-cyber-vortex-eq.png)

### 3. Aurora Ribbon + Cola de Reproducción (Dolby Digital AC-3)
![Aurora Ribbon con Cola de reproducción y Dolby AC-3](docs/screenshots/03-aurora-ribbon-queue.png)

### 4. Quantum Galaxy (Modo Inmersivo sin HUD)
![Quantum Galaxy modo inmersivo](docs/screenshots/04-quantum-galaxy-immersive.png)

## Características Completas (Fases 1–5)

1. **Motor de Audio Hi-Fi Universal**
   - **Symphonia (puro Rust, `f32`):** `FLAC`, `ALAC`, `AAC`, `MP3`, `MP4/M4A`, `WAV`, `OGG`, `Vorbis`.
   - **Dolby nativo (`AudioToolbox / ExtAudioFile`):** Soporte directo en macOS para **Dolby Digital (`AC-3`)** y **Dolby Digital Plus (`E-AC-3`)** con *fold-down* multicanal 5.1/7.1 → Estéreo (ITU-R BS.775).
   - **Salida CoreAudio (`cpal`) + `ringbuf` sin bloqueos:** Ajuste **Bit-Accurate** de frecuencia de muestreo y limitador suave transparente.
   - **Ecualizador Hi-Fi de 10 bandas (`31 Hz – 16 kHz`):** Bypass *bit-accurate* en modo *Flat*, más presets (*PS2 Bass*, *Warm Vinyl*, *Vocal*, *Electronic*).

2. **Visualizador 3D PS2 + FFT**
   - **Metal (`wgpu`):** 12,000 partículas instanciadas con *additive blending*, brillo radial procedural y 4 modos visuales (*PS2 Nebula*, *Cyber Vortex*, *Aurora Ribbon*, *Quantum Galaxy*).
   - **Cámara 3D interactiva:** Arrastra con el ratón para orbitar y usa la rueda para hacer zoom (`R` o `0` para centrar).
   - **Ahorro térmico inteligente:** Reduce la tasa de refresco en pausa y detiene el renderizado cuando la ventana está minimizada/oculta.

3. **Interfaz Liquid Glass & Bundle `.app`**
   - Ventana edge-to-edge en macOS con barra transparente, carátula de álbum incrustada, *seek scrubber*, cola de reproducción, selector `+ Abrir`, *drag & drop* y auto-ocultamiento suave.
   - Compilación automática en **GitHub Actions** para Intel Mac (`x86_64-apple-darwin`) con paquete listo **`PS2 Visualizer.app`**.

## Controles

- `+ Abrir` o arrastrar archivos / carpetas de música sobre la ventana
- `1` / `2` / `3` / `4` — Cambiar preset 3D
- Arrastrar ratón / Rueda — Orbitar cámara 3D y Zoom (`R` para reiniciar)
- `Espacio` — Pausar / Reanudar
- `E` — Mostrar / Ocultar Ecualizador de 10 bandas
- `Q` — Mostrar / Ocultar Cola de reproducción
- `↑` / `↓` o `+` / `-` — Volumen
- `←` / `→` — Retroceder / Avanzar 5 segundos
- `Esc` — Salir
