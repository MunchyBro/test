use anyhow::{Context, Result};
use std::sync::Arc;
use std::time::Instant;
use crossbeam_channel::unbounded;
use std::path::PathBuf;

// --- Configuration ---
#[derive(Debug, Clone)]
pub struct CaptureConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate: u32, // in kbps
    pub capture_mode: CaptureMode,
    pub system_audio: bool,
    pub mic_device: Option<String>,
}

#[derive(Debug, Clone)]
pub enum CaptureMode {
    FullScreen,
    Region { x: i32, y: i32, width: u32, height: u32 },
    Window { id: String },
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            fps: 30,
            bitrate: 8000,
            capture_mode: CaptureMode::FullScreen,
            system_audio: true,
            mic_device: None,
        }
    }
}

// --- Screen Capture Backend ---
struct ScreenCaptureBackend {
    config: CaptureConfig,
    quit: Arc<crossbeam_channel::Receiver<()>>,
}

impl ScreenCaptureBackend {
    fn new(config: CaptureConfig, quit: Arc<crossbeam_channel::Receiver<()>>) -> Self {
        Self { config, quit }
    }

    fn capture_frame(&self) -> Option<Vec<u8>> {
        let size = (self.config.width * self.config.height * 4) as usize;
        let mut frame = vec![0u8; size];
        
        // Simulate screen content
        for y in 0..self.config.height {
            for x in 0..self.config.width {
                let idx = ((y * self.config.width + x) * 4) as usize;
                frame[idx] = (x * 10) % 255;
                frame[idx + 1] = (y * 10) % 255;
                frame[idx + 2] = ((x + y) * 5) % 255;
                frame[idx + 3] = 255;
            }
        }
        
        if !self.quit.try_recv().is_err() {
            return None;
        }
        Some(frame)
    }
}

// --- Audio Capture Backend ---
struct AudioCaptureBackend {
    system_audio: bool,
    mic_device: Option<String>,
    quit: Arc<crossbeam_channel::Receiver<()>>,
}

impl AudioCaptureBackend {
    fn new(system_audio: bool, mic_device: Option<String>, quit: Arc<crossbeam_channel::Receiver<()>>) -> Self {
        Self { system_audio, mic_device, quit }
    }

    fn capture_audio_chunk(&self) -> Option<Vec<u8>> {
        if !self.system_audio && self.mic_device.is_none() {
            return None;
        }
        
        let sample_rate = 44100;
        let samples = sample_rate * 2;
        let mut audio_data = vec![0i16; samples];
        
        for i in 0..samples {
            audio_data[i] = (i as i16).wrapping_mul(100);
        }
        
        if !self.quit.try_recv().is_err() {
            return None;
        }
        
        Some(audio_data.iter().flat_map(|s| s.to_le_bytes()).collect())
    }
}

// --- Encoder ---
struct VideoEncoder {
    output_path: PathBuf,
    config: CaptureConfig,
}

impl VideoEncoder {
    fn new(output_path: PathBuf, config: CaptureConfig) -> Self {
        Self { output_path, config }
    }

    fn encode_frame(&self, frame: &[u8]) -> Result<()> {
        let temp_file = self.output_path.with_extension("png");
        std::fs::write(&temp_file, frame)?;
        
        let mut cmd = ffmpeg_sidecar::command::Command::new("ffmpeg");
        cmd.arg("-y")
           .arg("-f", "image2pipe")
           .arg("-vcodec", "png")
           .arg("-r", &self.config.fps.to_string())
           .arg("-s", &format!("{}x{}", self.config.width, self.config.height))
           .arg("-i", "pipe:0")
           .arg("-c:v", "libx264")
           .arg("-pix_fmt", "yuv420p")
           .arg("-crf", "23")
           .arg("-preset", "fast")
           .arg(&self.output_path);
        
        cmd.stdin(std::process::Stdio::piped());
        let mut process = cmd.spawn()?;
        
        if let Some(mut stdin) = process.stdin.take() {
            stdin.write_all(frame)?;
            stdin.flush()?;
        }
        
        let status = process.wait()?;
        if !status.success() {
            anyhow::bail!("FFmpeg failed with status {:?}", status.code());
        }
        
        Ok(())
    }
}

// --- Main Application ---
fn main() -> Result<()> {
    env_logger::init();
    
    let config = CaptureConfig::default();
    let (quit_tx, quit_rx) = unbounded::<()>();
    let quit = Arc::new(quit_rx);
    
    println!("Starting Screen Recorder...");
    println!("Press Ctrl+C to stop.");
    
    let backend = ScreenCaptureBackend::new(config.clone(), Arc::clone(&quit));
    let audio_backend = AudioCaptureBackend::new(config.system_audio, config.mic_device.clone(), Arc::clone(&quit));
    let encoder = VideoEncoder::new(PathBuf::from("output.mp4"), config.clone());
    
    let start_time = Instant::now();
    let mut frame_count = 0;
    
    loop {
        if start_time.elapsed().as_secs_f32() >= 1.0 / config.fps as f32 {
            if let Some(frame) = backend.capture_frame() {
                encoder.encode_frame(&frame)?;
                frame_count += 1;
                println!("Frame {} captured and encoded.", frame_count);
                
                if let Some(audio) = audio_backend.capture_audio_chunk() {
                    println!("Audio chunk captured: {} bytes", audio.len());
                }
            }
            
            if quit.try_recv().is_ok() {
                break;
            }
        }
    }
    
    println!("Recording stopped. Total frames: {}", frame_count);
    Ok(())
}
