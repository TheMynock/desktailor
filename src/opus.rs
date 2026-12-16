//! Decoder for Ogg Opus files (`.ogg` and `.opus`).
//!
//! The normal decoder (rodio with symphonia) has no Opus decoder. This module
//! wraps the pure-Rust `opus-pure` decoder as a rodio `Source`.

use std::io::{BufReader, Read, Seek};
use std::num::NonZeroU16;
use std::time::Duration;

use opus_pure::{OggOpusReader, OpusDecoder, OpusHead, Trim, MAX_PACKET_SAMPLES};
use rodio::source::SeekError;
use rodio::{ChannelCount, SampleRate, Source};

/// Opus always decodes at 48 kHz.
const RATE: u32 = 48_000;

pub struct OpusSource<R: Read + Seek> {
    reader: OggOpusReader<BufReader<R>>,
    head: OpusHead,
    decoder: OpusDecoder,
    trim: Trim,
    channels: u16,
    /// Output buffer for one packet.
    block: Vec<f32>,
    /// Decoded samples not yet returned, interleaved.
    pending: Vec<f32>,
    /// Next sample to return from `pending`.
    next: usize,
    /// Frame where the next decoded packet starts.
    decoded_frames: u64,
    /// Frame to skip to after a seek, until the target packet is found.
    seek_to: Option<u64>,
}

impl<R: Read + Seek> OpusSource<R> {
    pub fn new(source: R) -> Result<Self, opus_pure::Error> {
        let reader = OggOpusReader::new(BufReader::new(source))?;
        let head = reader.head().clone();
        let channels = head.channel_count as u16;
        let decoder = head.decoder(RATE as i32)?;
        let trim = Trim::new(&head, RATE as i32, channels as usize)?;
        let block = vec![0.0; MAX_PACKET_SAMPLES * channels as usize];
        Ok(OpusSource {
            reader,
            head,
            decoder,
            trim,
            channels,
            block,
            pending: Vec::new(),
            next: 0,
            decoded_frames: 0,
            seek_to: None,
        })
    }

    /// Decode more packets until `pending` holds samples. Returns false at the
    /// end of the file or on a read error.
    fn fill(&mut self) -> bool {
        if self.next < self.pending.len() {
            return true;
        }
        self.pending.clear();
        self.next = 0;
        let channels = self.channels as usize;
        loop {
            let packet = match self.reader.read_packet() {
                Ok(Some(packet)) => packet,
                _ => return false,
            };
            let frames =
                match self
                    .decoder
                    .decode(&packet.data, MAX_PACKET_SAMPLES, &mut self.block)
                {
                    Ok(frames) => frames,
                    Err(_) => continue,
                };
            let kept = self.trim.keep(&packet, &self.block[..frames * channels]);
            let nframes = (kept.len() / channels) as u64;
            let start = self.decoded_frames;
            self.decoded_frames += nframes;
            if let Some(target) = self.seek_to {
                if start + nframes <= target {
                    continue;
                }
                let skip = target.saturating_sub(start) as usize;
                self.pending.extend_from_slice(&kept[skip * channels..]);
                self.seek_to = None;
            } else {
                self.pending.extend_from_slice(kept);
            }
            if !self.pending.is_empty() {
                return true;
            }
        }
    }
}

impl<R: Read + Seek> Iterator for OpusSource<R> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if !self.fill() {
            return None;
        }
        let sample = self.pending[self.next];
        self.next += 1;
        Some(sample)
    }
}

impl<R: Read + Seek> Source for OpusSource<R> {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        NonZeroU16::new(self.channels).unwrap_or(NonZeroU16::MIN)
    }

    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(RATE).unwrap()
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let target = (pos.as_secs_f64() * RATE as f64).round() as u64;
        let unsupported = || SeekError::NotSupported {
            underlying_source: "OpusSource",
        };
        if self.reader.rewind().is_err() {
            return Err(unsupported());
        }
        if self.decoder.reset_state().is_err() {
            return Err(unsupported());
        }
        let channels = self.channels as usize;
        self.trim = Trim::new(&self.head, RATE as i32, channels).map_err(|_| unsupported())?;
        self.pending.clear();
        self.next = 0;
        self.decoded_frames = 0;
        self.seek_to = Some(target);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opus_pure::{Application, OggOpusWriter, OpusEncoder, MAX_PACKET_BYTES};
    use std::io::Cursor;

    /// Half a second of a 440 Hz tone, encoded as stereo Ogg Opus.
    fn test_file() -> Vec<u8> {
        let (rate, channels, frame) = (48_000, 2, 960);
        let frames = 25;
        let mut pcm = Vec::with_capacity(frames * frame * channels);
        for i in 0..frames * frame {
            let t = i as f32 / rate as f32;
            let sample = (t * 440.0 * std::f32::consts::TAU).sin() * 0.3;
            pcm.push(sample);
            pcm.push(sample);
        }
        let mut encoder = OpusEncoder::new(rate, channels, Application::Audio).unwrap();
        let head = OpusHead::for_encoder(&encoder, rate as u32);
        let mut writer = OggOpusWriter::new(Vec::new(), head).unwrap();
        let mut packet = vec![0u8; MAX_PACKET_BYTES];
        for block in pcm.chunks_exact(frame * channels) {
            let n = encoder.encode(block, frame, &mut packet).unwrap();
            writer.write_packet(&packet[..n]).unwrap();
        }
        writer.finish().unwrap()
    }

    #[test]
    fn an_ogg_opus_stream_decodes_and_seeks() {
        let bytes = test_file();
        let mut source = OpusSource::new(Cursor::new(bytes.clone())).unwrap();
        assert_eq!(source.channels().get(), 2);
        assert_eq!(source.sample_rate().get(), 48_000);
        let all: Vec<f32> = source.by_ref().collect();
        assert!(
            all.len() >= 46_000,
            "about half a second of stereo audio, got {} samples",
            all.len()
        );
        assert!(all.iter().all(|sample| sample.is_finite()));
        assert!(all.iter().any(|sample| sample.abs() > 0.05));

        let mut seeked = OpusSource::new(Cursor::new(bytes)).unwrap();
        seeked.try_seek(Duration::from_millis(200)).unwrap();
        let tail: Vec<f32> = seeked.collect();
        assert!(tail.len() < all.len());
        assert!(tail.len() > 10_000);
    }
}
