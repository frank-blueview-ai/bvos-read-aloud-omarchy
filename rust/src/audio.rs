use anyhow::Result;
use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app::AppSrc;
use std::time::Duration;
pub struct Audio {
    pipeline: gst::Pipeline,
    pub duration: Duration,
}
impl Audio {
    pub fn new(mut pcm: Vec<i16>, pause_ms: u64, paused: bool) -> Result<Self> {
        let duration = Duration::from_secs_f64(pcm.len() as f64 / 24_000.);
        // Silence shares the audio clock, so pausing and skipping also work during a break.
        pcm.resize(pcm.len() + pause_ms as usize * 24, 0);
        let pipeline = gst::Pipeline::new();
        let source = AppSrc::builder()
            .format(gst::Format::Time)
            .caps(
                &gst::Caps::builder("audio/x-raw")
                    .field("format", "S16LE")
                    .field("layout", "interleaved")
                    .field("channels", 2i32)
                    .field("rate", 24000i32)
                    .build(),
            )
            .build();
        let convert = gst::ElementFactory::make("audioconvert").build()?;
        let resample = gst::ElementFactory::make("audioresample").build()?;
        let output = gst::ElementFactory::make("pulsesink")
            .property("buffer-time", 60_000i64)
            .property("latency-time", 10_000i64)
            .build()?;
        pipeline.add_many([source.upcast_ref(), &convert, &resample, &output])?;
        gst::Element::link_many([source.upcast_ref(), &convert, &resample, &output])?;
        let mut buffer = gst::Buffer::from_mut_slice(
            pcm.iter()
                .flat_map(|v| [*v, *v])
                .flat_map(i16::to_le_bytes)
                .collect::<Vec<_>>(),
        );
        let b = buffer.get_mut().unwrap();
        b.set_pts(gst::ClockTime::ZERO);
        b.set_duration(gst::ClockTime::from_nseconds(
            pcm.len() as u64 * 1_000_000_000 / 24000,
        ));
        let audio = Self { pipeline, duration };
        audio.pause(paused)?;
        source.push_buffer(buffer)?;
        source.end_of_stream()?;
        Ok(audio)
    }
    pub fn pause(&self, pause: bool) -> Result<()> {
        self.pipeline.set_state(if pause {
            gst::State::Paused
        } else {
            gst::State::Playing
        })?;
        Ok(())
    }
    pub fn position(&self) -> Duration {
        self.pipeline
            .query_position::<gst::ClockTime>()
            .map(|p| Duration::from_nanos(p.nseconds()))
            .unwrap_or_default()
            .min(self.duration)
    }
    pub fn finished(&self) -> Result<bool> {
        let Some(bus) = self.pipeline.bus() else {
            return Ok(false);
        };
        if let Some(m) = bus.pop_filtered(&[gst::MessageType::Error, gst::MessageType::Eos]) {
            if let gst::MessageView::Error(e) = m.view() {
                anyhow::bail!("Audio output: {}", e.error());
            }
            return Ok(true);
        }
        Ok(false)
    }
}
impl Drop for Audio {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}
