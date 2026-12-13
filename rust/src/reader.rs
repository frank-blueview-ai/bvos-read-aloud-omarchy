use crate::{
    audio::Audio,
    narration::Planner,
    passage::Passage,
    voice::{Voice, language},
};
use std::{
    collections::HashSet,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
};
type Buffer = Result<Vec<i16>, String>;
#[derive(Clone, Copy)]
enum Target {
    Passage(usize),
    Sample(usize),
}
struct Sample {
    speaker: usize,
    resume: bool,
    audio: Option<Audio>,
}
struct Job {
    revision: u64,
    target: Target,
    text: String,
    voice: (String, &'static str),
    speed: f32,
}
struct Reply {
    revision: u64,
    target: Target,
    audio: Buffer,
}
pub struct Reader {
    pub source: String,
    pub doc: Passage,
    pub index: usize,
    pub playing: bool,
    pub complete: bool,
    pub error: Option<String>,
    pub audio: Option<Audio>,
    pub last_copy: String,
    pub last_selection: String,
    pub fresh: bool,
    pub speed_step: u8,
    revision: Arc<AtomicU64>,
    jobs: mpsc::Sender<Job>,
    replies: mpsc::Receiver<Reply>,
    requested: HashSet<usize>,
    queued: Option<(usize, Buffer)>,
    planner: Planner,
    language: (&'static str, &'static str),
    pub speakers: Vec<crate::voice::Speaker>,
    selected: Option<usize>,
    sample: Option<Sample>,
    sample_error: Option<String>,
}
impl Reader {
    pub fn new(copy: String, selection: String) -> Self {
        let revision = Arc::new(AtomicU64::new(0));
        let active = revision.clone();
        let (jobs, rx) = mpsc::channel::<Job>();
        let (tx, replies) = mpsc::channel();
        thread::spawn(move || {
            let mut engine = None;
            for job in rx {
                if active.load(Ordering::Acquire) != job.revision {
                    continue;
                }
                let audio = (|| {
                    if engine.is_none() {
                        engine = Some(Voice::open()?);
                    }
                    engine.as_mut().unwrap().speak(
                        &job.text,
                        (&job.voice.0, job.voice.1),
                        job.speed,
                    )
                })()
                .map_err(|e: anyhow::Error| format!("{e:#}"));
                if tx
                    .send(Reply {
                        revision: job.revision,
                        target: job.target,
                        audio,
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        let mut reader = Self {
            source: String::new(),
            doc: Passage::default(),
            index: 0,
            playing: false,
            complete: false,
            error: None,
            audio: None,
            last_copy: copy,
            last_selection: selection,
            fresh: false,
            speed_step: crate::desktop::speed_step(),
            revision,
            jobs,
            replies,
            requested: HashSet::new(),
            queued: None,
            planner: Planner::new(),
            language: ("af_heart", "en-us"),
            speakers: crate::voice::installed_speakers().unwrap_or_default(),
            selected: None,
            sample: None,
            sample_error: None,
        };
        reader.restore_voice();
        reader
    }
    pub fn load(&mut self, text: String, play: bool) {
        self.revision.fetch_add(1, Ordering::AcqRel);
        self.sample = None;
        self.sample_error = None;
        self.planner.clear();
        self.audio = None;
        self.queued = None;
        self.requested.clear();
        self.index = 0;
        self.complete = false;
        self.playing = false;
        self.error = None;
        self.fresh = !play;
        if text.encode_utf16().count() > 64000 {
            self.source.clear();
            self.doc = Passage::default();
            self.error = Some("Select at most 64,000 characters.".into());
            return;
        }
        self.source = text.trim().to_owned();
        self.doc = Passage::parse(&self.source);
        if self.doc.chunks.is_empty() {
            self.error = Some(
                if self.source.is_empty() {
                    "Select or copy some text first."
                } else {
                    "No readable prose in this passage."
                }
                .into(),
            );
            return;
        }
        let hint = self
            .doc
            .chunks
            .iter()
            .flat_map(|c| c.text.chars().chain(std::iter::once(' ')))
            .take(1000)
            .collect::<String>();
        match language(&hint) {
            Ok(language) => {
                self.language = language;
                self.restore_voice();
            }
            Err(e) => {
                self.error = Some(e.to_string());
                return;
            }
        }
        if play {
            self.start();
        }
    }
    pub fn playable(&self) -> bool {
        self.error.is_none() && !self.doc.chunks.is_empty()
    }
    pub fn status(&self) -> &str {
        if let Some(e) = &self.sample_error {
            return e;
        }
        if self.sample.is_some() {
            return "Voice preview";
        }
        if let Some(e) = &self.error {
            return e;
        }
        if self.complete {
            "Finished"
        } else if self.playing && self.audio.is_none() {
            "Preparing speech…"
        } else if self.playing {
            "Reading"
        } else if self.fresh {
            "Ready to read"
        } else {
            "Paused"
        }
    }
    pub fn start(&mut self) {
        self.stop_sample(false);
        self.sample_error = None;
        if !self.playable() {
            return;
        }
        self.playing = true;
        self.fresh = false;
        if self.complete {
            self.go(0);
            return;
        }
        if let Some(a) = &self.audio {
            if let Err(e) = a.pause(false) {
                self.fail(e.to_string());
                return;
            }
        }
        self.schedule();
    }
    pub fn pause(&mut self) {
        self.stop_sample(false);
        self.playing = false;
        self.fresh = false;
        if let Some(a) = &self.audio {
            if let Err(e) = a.pause(true) {
                self.fail(e.to_string());
            }
        }
    }
    fn fail(&mut self, message: String) {
        self.audio = None;
        self.playing = false;
        self.error = Some(message);
    }
    pub fn voice_group(&self) -> &'static str {
        self.language.1
    }
    pub fn speaker_index(&self) -> Option<usize> {
        self.selected
    }
    fn restore_voice(&mut self) {
        let preferred = crate::desktop::preferred_speaker(self.language.1);
        let find = |id: &str| {
            self.speakers
                .iter()
                .position(|s| s.id == id && s.group() == self.language.1)
        };
        self.selected = preferred
            .as_deref()
            .and_then(find)
            .or_else(|| find(self.language.0));
    }
    pub fn select_speaker(&mut self, index: usize) {
        self.stop_sample(true);
        let Some(speaker) = self.speakers.get(index) else {
            return;
        };
        crate::desktop::save_speaker(speaker.group(), &speaker.id);
        if speaker.group() == self.language.1 && self.selected != Some(index) {
            self.selected = Some(index);
            self.refresh_pending();
        }
    }
    pub fn sampling(&self) -> Option<usize> {
        self.sample.as_ref().map(|s| s.speaker)
    }
    pub fn stop_sample(&mut self, resume: bool) {
        if let Some(sample) = self.sample.take() {
            self.revision.fetch_add(1, Ordering::AcqRel);
            drop(sample.audio);
            if resume && sample.resume {
                self.start();
            }
        }
    }
    pub fn hear(&mut self, index: usize) {
        if self.sampling() == Some(index) {
            self.stop_sample(true);
            return;
        }
        let resume = self.sample.as_ref().map_or(self.playing, |s| s.resume);
        self.pause();
        let Some(s) = self.speakers.get(index) else {
            return;
        };
        self.queued = None;
        self.requested.clear();
        self.sample_error = None;
        let revision = self.revision.fetch_add(1, Ordering::AcqRel) + 1;
        self.sample = Some(Sample {
            speaker: index,
            resume,
            audio: None,
        });
        let job = Job {
            revision,
            target: Target::Sample(index),
            voice: (s.id.clone(), s.locale),
            text: s.example().into(),
            speed: 1.,
        };
        if self.jobs.send(job).is_err() {
            self.stop_sample(true);
            self.sample_error = Some("Voice preview unavailable".into());
        }
    }
    pub fn set_speed(&mut self, step: u8) {
        let step = step.clamp(5, 20);
        if step == self.speed_step {
            return;
        }
        self.stop_sample(true);
        self.speed_step = step;
        self.refresh_pending();
    }
    fn refresh_pending(&mut self) {
        self.revision.fetch_add(1, Ordering::AcqRel);
        self.requested.clear();
        self.queued = None;
        self.schedule();
    }
    fn schedule(&mut self) {
        if !self.playing || self.complete || !self.playable() {
            return;
        }
        let target = self.index + usize::from(self.audio.is_some());
        if target >= self.doc.chunks.len()
            || self.queued.as_ref().is_some_and(|(i, _)| *i == target)
            || !self.requested.insert(target)
        {
            return;
        }
        self.planner.prepare(&self.doc, target);
        let (speed, _) = self.planner.delivery(&self.doc, target);
        let job = Job {
            revision: self.revision.load(Ordering::Acquire),
            target: Target::Passage(target),
            text: self.doc.chunks[target].text.clone(),
            voice: self
                .selected
                .map(|i| (self.speakers[i].id.clone(), self.speakers[i].locale))
                .unwrap_or_else(|| (self.language.0.into(), self.language.1)),
            speed: speed * f32::from(self.speed_step) / 10.,
        };
        if self.jobs.send(job).is_err() {
            self.fail("Speech worker stopped.".into())
        }
    }
    fn begin(&mut self, pcm: Buffer) {
        let (_, pause) = self.planner.delivery(&self.doc, self.index);
        match pcm.and_then(|data| {
            Audio::new(data, pause * 10 / u64::from(self.speed_step), !self.playing)
                .map_err(|e| e.to_string())
        }) {
            Ok(output) => self.audio = Some(output),
            Err(e) => self.fail(e),
        }
        self.schedule();
    }
    fn go(&mut self, target: usize) {
        self.audio = None;
        if target >= self.doc.chunks.len() {
            self.finish();
            return;
        }
        self.index = target;
        self.complete = false;
        if let Some((i, pcm)) = self.queued.take() {
            if i == target {
                self.begin(pcm);
                return;
            }
        }
        self.schedule();
    }
    fn finish(&mut self) {
        self.audio = None;
        self.queued = None;
        self.complete = true;
        self.playing = false;
        self.index = self.doc.chunks.len().saturating_sub(1);
    }
    pub fn next(&mut self) {
        self.stop_sample(true);
        if !self.playable() || self.complete {
            return;
        }
        let target = self.doc.forward(self.index);
        if target < self.doc.chunks.len() || self.doc.table(self.index).is_some() {
            self.navigate(target)
        }
    }
    pub fn previous(&mut self) {
        self.stop_sample(true);
        if !self.playable() {
            return;
        }
        let restart = self.complete
            || self
                .audio
                .as_ref()
                .is_some_and(|a| a.position().as_secs_f32() > 2.);
        let target = if restart {
            self.index
        } else {
            self.index.saturating_sub(1)
        };
        self.navigate(target);
    }
    fn navigate(&mut self, target: usize) {
        // Invalidate work from the old cursor, including an unfinished table cell.
        self.revision.fetch_add(1, Ordering::AcqRel);
        self.requested.clear();
        self.go(target);
    }
    pub fn tick(&mut self) -> bool {
        let mut changed = false;
        while let Ok(r) = self.replies.try_recv() {
            if self.revision.load(Ordering::Acquire) != r.revision {
                continue;
            }
            let index = match r.target {
                Target::Sample(i) => {
                    if self.sampling() == Some(i) {
                        match r
                            .audio
                            .and_then(|pcm| Audio::new(pcm, 0, false).map_err(|e| e.to_string()))
                        {
                            Ok(audio) => self.sample.as_mut().unwrap().audio = Some(audio),
                            Err(e) => {
                                self.stop_sample(true);
                                self.sample_error = Some(e);
                            }
                        }
                        changed = true;
                    }
                    continue;
                }
                Target::Passage(i) => i,
            };
            self.requested.remove(&index);
            if self.complete || self.error.is_some() {
                continue;
            }
            if index == self.index && self.audio.is_none() {
                self.begin(r.audio);
                changed = true;
            } else if index == self.index + 1 {
                self.queued = Some((index, r.audio));
            }
        }
        if let Some(audio) = self.sample.as_ref().and_then(|s| s.audio.as_ref()) {
            match audio.finished() {
                Ok(false) => {}
                result => {
                    self.stop_sample(true);
                    if let Err(e) = result {
                        self.sample_error = Some(e.to_string());
                    }
                    changed = true;
                }
            }
        }
        if self.playing
            && let Some(a) = &self.audio
        {
            match a.finished() {
                Ok(true) => {
                    self.go(self.index + 1);
                    changed = true
                }
                Err(e) => {
                    self.fail(e.to_string());
                    changed = true
                }
                _ => {}
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    fn wait(r: &mut Reader, p: impl Fn(&Reader) -> bool) {
        let limit = Instant::now() + Duration::from_secs(22);
        while !p(r) {
            r.tick();
            assert!(r.error.is_none(), "{:?}", r.error);
            assert!(Instant::now() < limit, "timed out at {}", r.status());
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    #[test]
    #[ignore = "requires installed voice and a running PulseAudio-compatible sink"]
    fn speed_change_replaces_prefetched_audio() {
        gstreamer::init().unwrap();
        let mut r = Reader::new(String::new(), String::new());
        r.set_speed(5);
        r.load("The speaker reads this sentence at a measured pace. The speaker reads this sentence at a measured pace.".into(),true);
        wait(&mut r, |r| r.queued.is_some());
        r.pause();
        let first = r.audio.as_ref().unwrap().duration;
        r.set_speed(20);
        assert!(!r.playing && r.queued.is_none());
        assert_eq!(r.audio.as_ref().unwrap().duration, first);
        r.start();
        r.next();
        wait(&mut r, |r| r.audio.is_some());
        let faster = r.audio.as_ref().unwrap().duration;
        assert!(
            faster.as_secs_f64() < first.as_secs_f64() * 0.65,
            "{first:?} -> {faster:?}"
        );
        assert_eq!(r.index, 1);
    }
    #[test]
    #[ignore = "requires installed voice and a running PulseAudio-compatible sink"]
    fn local_playback_and_controls() {
        gstreamer::init().unwrap();
        let mut r = Reader::new(String::new(), String::new());
        r.load("| Item | Price |\n|---|---|\n| Apples | Two dollars |\n\nThe next paragraph includes `claro`.\n\n## Conclusion\n\nThe backup works.".into(),true);
        wait(&mut r, |r| r.audio.is_some());
        r.pause();
        assert_eq!(r.status(), "Paused");
        r.next();
        assert_eq!(r.index, 4);
        assert!(!r.playing);
        r.start();
        wait(&mut r, |r| r.audio.is_some() && r.queued.is_some());
        assert!(r.doc.chunks[r.index].text.contains("claro"));
        r.previous();
        r.next();
        r.load("A new passage. A second sentence.".into(), true);
        wait(&mut r, |r| r.complete);
        assert_eq!(r.index, 1);
        r.load("| Last | Table |\n|---|---|\n| A | B |".into(), true);
        r.next();
        assert!(r.complete);
        assert!(!r.playing);
    }
}
