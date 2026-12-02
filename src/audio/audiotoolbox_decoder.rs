#[cfg(not(target_os = "macos"))]
use std::path::Path;

#[cfg(not(target_os = "macos"))]
use anyhow::Result;

use super::{AudioDecoder, TrackInfo};

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::c_void;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    use anyhow::{Result, anyhow, bail};

    use super::{AudioDecoder, TrackInfo};

    type OSStatus = i32;
    type ExtAudioFileRef = *mut c_void;
    type CFURLRef = *const c_void;
    type CFAllocatorRef = *const c_void;

    const K_AUDIO_FORMAT_LINEAR_PCM: u32 = u32::from_be_bytes(*b"lpcm");
    const K_AUDIO_FORMAT_FLAG_IS_FLOAT: u32 = 1 << 0;
    const K_AUDIO_FORMAT_FLAG_IS_PACKED: u32 = 1 << 3;

    const K_EXT_AUDIO_FILE_PROP_FILE_DATA_FORMAT: u32 = u32::from_be_bytes(*b"ffmt");
    const K_EXT_AUDIO_FILE_PROP_FILE_LENGTH_FRAMES: u32 = u32::from_be_bytes(*b"#frm");
    const K_EXT_AUDIO_FILE_PROP_CLIENT_DATA_FORMAT: u32 = u32::from_be_bytes(*b"cfmt");

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct AudioStreamBasicDescription {
        m_sample_rate: f64,
        m_format_id: u32,
        m_format_flags: u32,
        m_bytes_per_packet: u32,
        m_frames_per_packet: u32,
        m_bytes_per_frame: u32,
        m_channels_per_frame: u32,
        m_bits_per_channel: u32,
        m_reserved: u32,
    }

    #[repr(C)]
    struct AudioBuffer {
        m_number_channels: u32,
        m_data_byte_size: u32,
        m_data: *mut c_void,
    }

    #[repr(C)]
    struct AudioBufferList {
        m_number_buffers: u32,
        m_buffers: [AudioBuffer; 1],
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFURLCreateFromFileSystemRepresentation(
            allocator: CFAllocatorRef,
            buffer: *const u8,
            buf_len: isize,
            is_directory: u8,
        ) -> CFURLRef;
        fn CFRelease(cf: *const c_void);
    }

    #[link(name = "AudioToolbox", kind = "framework")]
    unsafe extern "C" {
        fn ExtAudioFileOpenURL(in_url: CFURLRef, out_ext_audio_file: *mut ExtAudioFileRef)
            -> OSStatus;
        fn ExtAudioFileGetProperty(
            in_ext_audio_file: ExtAudioFileRef,
            in_property_id: u32,
            io_property_data_size: *mut u32,
            out_property_data: *mut c_void,
        ) -> OSStatus;
        fn ExtAudioFileSetProperty(
            in_ext_audio_file: ExtAudioFileRef,
            in_property_id: u32,
            in_property_data_size: u32,
            in_property_data: *const c_void,
        ) -> OSStatus;
        fn ExtAudioFileRead(
            in_ext_audio_file: ExtAudioFileRef,
            io_number_frames: *mut u32,
            io_data: *mut AudioBufferList,
        ) -> OSStatus;
        fn ExtAudioFileSeek(in_ext_audio_file: ExtAudioFileRef, in_frame_offset: i64) -> OSStatus;
        fn ExtAudioFileDispose(in_ext_audio_file: ExtAudioFileRef) -> OSStatus;
    }

    pub struct AudioToolboxDecoder {
        file_ref: ExtAudioFileRef,
        info: TrackInfo,
        sample_rate: u32,
        channels: usize,
    }

    // ExtAudioFileRef is owned exclusively by the decoder thread once moved.
    unsafe impl Send for AudioToolboxDecoder {}

    impl AudioToolboxDecoder {
        pub fn open_path(path: &Path) -> Result<Self> {
            let bytes = path.as_os_str().as_bytes();
            let cf_url = unsafe {
                CFURLCreateFromFileSystemRepresentation(
                    std::ptr::null(),
                    bytes.as_ptr(),
                    bytes.len() as isize,
                    0,
                )
            };
            if cf_url.is_null() {
                bail!("No se pudo crear CFURL para {}", path.display());
            }

            let mut file_ref: ExtAudioFileRef = std::ptr::null_mut();
            let status = unsafe { ExtAudioFileOpenURL(cf_url, &mut file_ref) };
            unsafe { CFRelease(cf_url) };

            if status != 0 || file_ref.is_null() {
                return Err(anyhow!(
                    "AudioToolbox no pudo abrir '{}' (OSStatus {status})",
                    path.display()
                ));
            }

            let res = Self::init_with_ref(file_ref, path);
            if res.is_err() {
                unsafe { ExtAudioFileDispose(file_ref) };
            }
            res
        }

        fn init_with_ref(file_ref: ExtAudioFileRef, path: &Path) -> Result<Self> {
            let mut src_asbd = AudioStreamBasicDescription::default();
            let mut size = std::mem::size_of::<AudioStreamBasicDescription>() as u32;
            let status = unsafe {
                ExtAudioFileGetProperty(
                    file_ref,
                    K_EXT_AUDIO_FILE_PROP_FILE_DATA_FORMAT,
                    &mut size,
                    (&mut src_asbd as *mut AudioStreamBasicDescription).cast(),
                )
            };
            if status != 0 {
                bail!("ExtAudioFileGetProperty(FileDataFormat) falló: OSStatus {status}");
            }

            let sample_rate = (src_asbd.m_sample_rate.round() as u32).max(8_000);
            let channels = (src_asbd.m_channels_per_frame as usize).max(1);

            let mut total_frames: i64 = 0;
            let mut frames_size = std::mem::size_of::<i64>() as u32;
            let len_status = unsafe {
                ExtAudioFileGetProperty(
                    file_ref,
                    K_EXT_AUDIO_FILE_PROP_FILE_LENGTH_FRAMES,
                    &mut frames_size,
                    (&mut total_frames as *mut i64).cast(),
                )
            };
            let duration_secs = if len_status == 0 && total_frames > 0 {
                Some(total_frames as f64 / sample_rate as f64)
            } else {
                None
            };

            // Request interleaved 32-bit float PCM at native sample rate & channel layout.
            let bytes_per_frame = (channels as u32) * 4;
            let client_asbd = AudioStreamBasicDescription {
                m_sample_rate: sample_rate as f64,
                m_format_id: K_AUDIO_FORMAT_LINEAR_PCM,
                m_format_flags: K_AUDIO_FORMAT_FLAG_IS_FLOAT | K_AUDIO_FORMAT_FLAG_IS_PACKED,
                m_bytes_per_packet: bytes_per_frame,
                m_frames_per_packet: 1,
                m_bytes_per_frame: bytes_per_frame,
                m_channels_per_frame: channels as u32,
                m_bits_per_channel: 32,
                m_reserved: 0,
            };

            let set_status = unsafe {
                ExtAudioFileSetProperty(
                    file_ref,
                    K_EXT_AUDIO_FILE_PROP_CLIENT_DATA_FORMAT,
                    std::mem::size_of::<AudioStreamBasicDescription>() as u32,
                    (&client_asbd as *const AudioStreamBasicDescription).cast(),
                )
            };
            if set_status != 0 {
                bail!("ExtAudioFileSetProperty(ClientDataFormat) falló: OSStatus {set_status}");
            }

            let title = path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.to_string());

            let info = TrackInfo {
                path: path.display().to_string(),
                title,
                artist: Some("Dolby / Apple AudioToolbox".to_string()),
                album: None,
                codec: format_fourcc_label(src_asbd.m_format_id),
                sample_rate,
                channels,
                bits_per_sample: if src_asbd.m_bits_per_channel > 0 {
                    Some(src_asbd.m_bits_per_channel)
                } else {
                    Some(32)
                },
                duration_secs,
                artwork: None,
            };

            Ok(Self {
                file_ref,
                info,
                sample_rate,
                channels,
            })
        }
    }

    impl Drop for AudioToolboxDecoder {
        fn drop(&mut self) {
            if !self.file_ref.is_null() {
                unsafe {
                    ExtAudioFileDispose(self.file_ref);
                }
            }
        }
    }

    impl AudioDecoder for AudioToolboxDecoder {
        fn info(&self) -> &TrackInfo {
            &self.info
        }

        fn next_samples(&mut self, out: &mut Vec<f32>) -> Result<bool> {
            const CHUNK_FRAMES: u32 = 2048;
            let total_samples = (CHUNK_FRAMES as usize) * self.channels;
            out.resize(total_samples, 0.0);

            let mut frames_to_read = CHUNK_FRAMES;
            let mut buffer_list = AudioBufferList {
                m_number_buffers: 1,
                m_buffers: [AudioBuffer {
                    m_number_channels: self.channels as u32,
                    m_data_byte_size: (total_samples * std::mem::size_of::<f32>()) as u32,
                    m_data: out.as_mut_ptr().cast(),
                }],
            };

            let status = unsafe {
                ExtAudioFileRead(self.file_ref, &mut frames_to_read, &mut buffer_list)
            };
            if status != 0 {
                out.clear();
                bail!("ExtAudioFileRead falló: OSStatus {status}");
            }

            if frames_to_read == 0 {
                out.clear();
                return Ok(false);
            }

            out.truncate((frames_to_read as usize) * self.channels);
            Ok(true)
        }

        fn seek(&mut self, seconds: f64) -> Result<f64> {
            let clamped = seconds.max(0.0);
            let target_frame = (clamped * self.sample_rate as f64).round() as i64;
            let status = unsafe { ExtAudioFileSeek(self.file_ref, target_frame) };
            if status != 0 {
                bail!("ExtAudioFileSeek falló: OSStatus {status}");
            }
            Ok(clamped)
        }
    }

    fn format_fourcc_label(format_id: u32) -> String {
        let bytes = format_id.to_be_bytes();
        match &bytes {
            b"ac-3" => "Dolby Digital (AC-3)".to_string(),
            b"ec-3" => "Dolby Digital Plus (E-AC-3)".to_string(),
            b"alac" => "ALAC (AudioToolbox)".to_string(),
            b"aac " | b"aach" | b"aacp" => "AAC (AudioToolbox)".to_string(),
            b".mp3" => "MP3 (AudioToolbox)".to_string(),
            b"lpcm" => "PCM (AudioToolbox)".to_string(),
            _ => {
                let s: String = bytes
                    .iter()
                    .map(|&b| if b.is_ascii_graphic() { b as char } else { '?' })
                    .collect();
                format!("AudioToolbox({s})")
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub use macos::AudioToolboxDecoder;

#[cfg(not(target_os = "macos"))]
pub struct AudioToolboxDecoder;

#[cfg(not(target_os = "macos"))]
impl AudioToolboxDecoder {
    pub fn open_path(_path: &Path) -> Result<Self> {
        anyhow::bail!("AudioToolbox solo está disponible en macOS")
    }
}

#[cfg(not(target_os = "macos"))]
impl AudioDecoder for AudioToolboxDecoder {
    fn info(&self) -> &TrackInfo {
        unreachable!()
    }

    fn next_samples(&mut self, _out: &mut Vec<f32>) -> Result<bool> {
        unreachable!()
    }

    fn seek(&mut self, _seconds: f64) -> Result<f64> {
        unreachable!()
    }
}
