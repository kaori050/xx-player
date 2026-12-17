//! Packetizes WAV ADPCM after Symphonia has read the WAVE headers.

use std::io::{Seek, SeekFrom};

use anyhow::{Context, Result, ensure};
use symphonia::core::codecs::audio::AudioCodecParameters;
use symphonia::core::codecs::audio::well_known::CODEC_ID_ADPCM_MS;
use symphonia::core::io::{MediaSource, MediaSourceStream, ReadBytes};
use symphonia::core::packet::Packet;
use symphonia::core::units::{Duration, Timestamp};

pub(super) struct AdpcmWave {
    stream: MediaSourceStream<'static>,
    data_start: u64,
    frames_per_block: u64,
    bytes_per_block: u64,
    blocks_per_packet: u64,
    blocks: u64,
    next_block: u64,
}

impl AdpcmWave {
    pub(super) fn new(
        stream: MediaSourceStream<'static>,
        params: &AudioCodecParameters,
        channels: usize,
        frames: Option<u64>,
    ) -> Result<Self> {
        let frames_per_block = params.frames_per_block.context("Missing ADPCM block size")?;
        let (header_bytes, header_frames) = if params.codec == CODEC_ID_ADPCM_MS {
            (7, 2)
        } else {
            (4, 1)
        };
        ensure!(frames_per_block >= header_frames, "Invalid ADPCM block size");
        let channels = channels as u64;
        let bytes_per_block = channels * header_bytes + (frames_per_block - header_frames) * channels / 2;
        ensure!(bytes_per_block > 0, "Empty ADPCM block");

        // WavReader stops at the data payload. Reuse its stream, including any bytes already buffered.
        let data_start = stream.pos();
        let available = stream
            .byte_len()
            .context("ADPCM WAV file length is unknown")?
            .saturating_sub(data_start)
            / bytes_per_block;
        let blocks = frames.map_or(available, |n| available.min(n.div_ceil(frames_per_block)));
        let blocks_per_packet = params.max_frames_per_packet.unwrap_or(frames_per_block) / frames_per_block;
        Ok(Self {
            stream,
            data_start,
            frames_per_block,
            bytes_per_block,
            blocks_per_packet: blocks_per_packet.max(1),
            blocks,
            next_block: 0,
        })
    }

    pub(super) fn next_packet(&mut self) -> symphonia::core::errors::Result<Option<Packet>> {
        let blocks = self.blocks_per_packet.min(self.blocks - self.next_block);
        if blocks == 0 {
            return Ok(None);
        }
        let pts = Timestamp::new((self.next_block * self.frames_per_block) as i64);
        let duration = Duration::new(blocks * self.frames_per_block);
        let data = self.stream.read_boxed_slice((blocks * self.bytes_per_block) as usize)?;
        self.next_block += blocks;
        Ok(Some(Packet::new(0, pts, duration, data)))
    }

    pub(super) fn seek(&mut self, frame: u64) -> Result<Timestamp> {
        // Symphonia 0.6.1 multiplies the frame index by the compressed block size.
        // ADPCM blocks hold multiple frames, so seek by block and let Decoder skip the prefix.
        let block = (frame / self.frames_per_block).min(self.blocks);
        self.stream
            .seek(SeekFrom::Start(self.data_start + block * self.bytes_per_block))?;
        self.next_block = block;
        Ok(Timestamp::new((block * self.frames_per_block) as i64))
    }
}
