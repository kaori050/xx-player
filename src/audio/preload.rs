//! A single background decoder prepares the beginning of the next track. Each request has
//! its own response channel, so changing the queue discards stale results.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};

use anyhow::Result;

use super::{Decoder, Resamp, map_channels};

#[derive(Clone, Copy)]
pub(super) struct Target {
    pub source_rate: u32,
    pub rate: u32,
    pub channels: usize,
    pub fixed_rate: bool,
    pub exclusive_channels: Option<usize>,
    pub exact_bits: Option<u32>,
}

impl Target {
    pub fn compatible(self, rate: u32, channels: usize, bits: Option<u32>) -> bool {
        if let Some(valid) = self.exact_bits {
            return self.rate == rate && self.channels == channels && bits.is_some_and(|b| b <= valid);
        }
        // After falling back to Shared, check Exclusive again when the format changes.
        if let Some(ch) = self.exclusive_channels {
            return self.source_rate == rate && ch == channels.clamp(2, 8);
        }
        rate == self.source_rate || rate == self.rate || self.fixed_rate
    }
}

pub(super) struct Prepared {
    pub path: PathBuf,
    pub decoder: Decoder,
    pub samples: Vec<f32>,
    pub resamp: Option<Resamp>,
    pub compatible: bool,
}

impl Prepared {
    fn decode(path: PathBuf, target: Target) -> Result<Self> {
        let mut decoder = Decoder::open(&path)?;
        let rate = decoder.info.sample_rate;
        let channels = decoder.info.channels;
        let bits = target.exact_bits.map(|_| decoder.require_exact_pcm()).transpose()?;
        let compatible = target.compatible(rate, channels, bits);
        // On a device change, keep PCM in the file's format until choosing the new output.
        let out_channels = if compatible { target.channels } else { channels };
        let mut samples = Vec::new();
        let wanted = rate as usize / 2 * out_channels;
        while samples.len() < wanted {
            let Some(block) = decoder.next_block()? else { break };
            map_channels(block, channels, out_channels, &mut samples);
        }
        let mut resamp = None;
        if compatible && rate != target.rate {
            let mut converter = Resamp::new(rate, target.rate, target.channels)?;
            let mut converted = Vec::new();
            converter.process(&samples, &mut converted, samples.len() < wanted)?;
            samples = converted;
            resamp = Some(converter);
        }
        anyhow::ensure!(!samples.is_empty(), "пустая аудиодорожка");
        Ok(Self {
            path,
            decoder,
            samples,
            resamp,
            compatible,
        })
    }
}

struct Job {
    path: PathBuf,
    target: Target,
    reply: Sender<Prepared>,
}

pub(super) struct Preloader {
    requests: Sender<Job>,
    pub path: Option<PathBuf>,
    response: Option<Receiver<Prepared>>,
    pub ready: Option<Prepared>,
}

impl Preloader {
    pub fn new() -> Self {
        let (requests, jobs) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("xx-preload".into())
            .spawn(move || {
                while let Ok(job) = jobs.recv() {
                    let job = jobs.try_iter().last().unwrap_or(job);
                    // The normal Load command will report opening errors if this track is still next.
                    if let Ok(prepared) = Prepared::decode(job.path, job.target) {
                        let _ = job.reply.send(prepared);
                    }
                }
            })
            .expect("поток предзагрузки");
        Self {
            requests,
            path: None,
            response: None,
            ready: None,
        }
    }

    pub fn request(&mut self, path: PathBuf, target: Target) {
        self.path = Some(path.clone());
        let (reply, response) = mpsc::channel();
        self.response = Some(response);
        let _ = self.requests.send(Job { path, target, reply });
    }

    pub fn clear(&mut self) {
        self.path = None;
        self.response = None;
        self.ready = None;
    }

    pub fn poll(&mut self) {
        if let Some(rx) = &self.response {
            match rx.try_recv() {
                Ok(prepared) => self.ready = Some(prepared),
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {}
            }
            self.response = None;
        }
    }
}
