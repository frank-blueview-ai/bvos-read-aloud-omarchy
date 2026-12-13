use crate::passage::{Kind, Passage};
use std::{
    collections::{HashMap, HashSet},
    io::{Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cue {
    Plain,
    Explain,
    Key,
}
pub struct Planner {
    generation: Arc<AtomicU64>,
    results: Arc<Mutex<HashMap<usize, Cue>>>,
    requested: HashSet<usize>,
    sender: Option<mpsc::Sender<(u64, usize, usize, String)>>,
}

impl Planner {
    pub fn new() -> Self {
        let generation = Arc::new(AtomicU64::new(0));
        let results = Arc::new(Mutex::new(HashMap::new()));
        let mut planner = Self {
            generation: generation.clone(),
            results: results.clone(),
            requested: HashSet::new(),
            sender: None,
        };
        let root = std::env::var_os("BLUE_VIEW_LLM_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("local-llm")
            });
        let program = root.join("bin/vulkan/llama-b12556/llama-completion");
        let model = root.join("models/Phi-4-mini-instruct-Q4_K_M.gguf");
        if !program.is_file() || !model.is_file() {
            return planner;
        }
        let (tx, rx) = mpsc::channel::<(u64, usize, usize, String)>();
        planner.sender = Some(tx);
        thread::spawn(move || {
            for (gen_id, start, count, prompt) in rx {
                if generation.load(Ordering::Acquire) != gen_id {
                    continue;
                }
                let grammar =
                    format!("root ::= \"Emphasize: \" [0-{count}] \"\\nExplain: \" [0-{count}]");
                let Ok(mut child) = Command::new(&program)
                    .arg("-m")
                    .arg(&model)
                    .args([
                        "--offline",
                        "--no-conversation",
                        "--no-display-prompt",
                        "--no-warmup",
                        "--no-escape",
                        "--device",
                        "none",
                        "-ngl",
                        "0",
                        "-t",
                        "4",
                        "-tb",
                        "4",
                        "-c",
                        "2048",
                        "--temp",
                        "0",
                        "-n",
                        "24",
                        "--grammar",
                        &grammar,
                        "-f",
                        "/dev/stdin",
                    ])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                else {
                    continue;
                };
                if let Some(mut input) = child.stdin.take() {
                    let _ = input.write_all(prompt.as_bytes());
                }
                let deadline = Instant::now() + Duration::from_secs(20);
                loop {
                    if generation.load(Ordering::Acquire) != gen_id || Instant::now() > deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                    match child.try_wait() {
                        Ok(Some(status)) => {
                            if status.success() {
                                let mut out = String::new();
                                if let Some(stream) = child.stdout.take() {
                                    let _ = stream.take(256).read_to_string(&mut out);
                                }
                                let mut lock = results.lock().unwrap();
                                if generation.load(Ordering::Acquire) == gen_id {
                                    for (prefix, cue) in
                                        [("Explain: ", Cue::Explain), ("Emphasize: ", Cue::Key)]
                                    {
                                        if let Some(n) = out
                                            .lines()
                                            .find_map(|l| l.strip_prefix(prefix))
                                            .and_then(|s| s.split_whitespace().next())
                                            .and_then(|s| s.parse::<usize>().ok())
                                            .filter(|i| (1..=count).contains(i))
                                        {
                                            lock.insert(start + n - 1, cue);
                                        }
                                    }
                                }
                            }
                            break;
                        }
                        Err(_) => {
                            let _ = child.kill();
                            let _ = child.wait();
                            break;
                        }
                        Ok(None) => thread::sleep(Duration::from_millis(45)),
                    }
                }
            }
        });
        planner
    }
    pub fn clear(&mut self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.results.lock().unwrap().clear();
        self.requested.clear();
    }
    pub fn prepare(&mut self, p: &Passage, index: usize) {
        let Some(tx) = &self.sender else { return };
        let mut start = index / 8 * 8;
        if self.requested.contains(&start) && index >= start + 5 {
            start += 8;
        }
        if start >= p.chunks.len() || p.chunks.len() < 2 || !self.requested.insert(start) {
            return;
        }
        let mut prompt = String::from(
            "<|user|>You direct spoken narration. Read the passage as a whole. Consider what the speaker wants the listener to understand. Select the ONE line carrying the central takeaway or contrast to emphasize; then select the ONE instruction or difficult explanation to read deliberately. Choose 0 when absent. Return two line numbers.\n",
        );
        if start > 0 {
            prompt += &format!(
                "Opening: {}\nPreceding line: {}\n",
                p.chunks[0].text,
                p.chunks[start - 1].text
            );
        }
        let group = &p.chunks[start..(start + 8).min(p.chunks.len())];
        for (i, c) in group.iter().enumerate() {
            prompt += &format!("{}. {}\n", i + 1, c.text);
        }
        prompt += "<|end|><|assistant|>";
        let _ = tx.send((
            self.generation.load(Ordering::Acquire),
            start,
            group.len(),
            prompt,
        ));
    }
    pub fn delivery(&self, p: &Passage, i: usize) -> (f32, u64) {
        let c = &p.chunks[i];
        let lower = c.text.to_lowercase();
        let cue = self
            .results
            .lock()
            .unwrap()
            .get(&i)
            .copied()
            .unwrap_or_else(|| {
                if [
                    "the takeaway",
                    "in conclusion",
                    "the bottom line",
                    "most importantly",
                ]
                .iter()
                .any(|s| lower.starts_with(s))
                {
                    Cue::Key
                } else if ["in other words", "for example", "that means"]
                    .iter()
                    .any(|s| lower.starts_with(s))
                {
                    Cue::Explain
                } else {
                    Cue::Plain
                }
            });
        let speed = if p.blocks[c.block].kind == Kind::Heading {
            0.94
        } else {
            match cue {
                Cue::Plain => 1.,
                Cue::Key => 0.91,
                Cue::Explain => 0.96,
            }
        };
        let question = c
            .text
            .trim_end_matches(['”', '’', '"', ')'])
            .ends_with(['?', '？']);
        let pause = if i + 1 == p.chunks.len() {
            0
        } else if cue == Cue::Key || question {
            c.pause.max(420)
        } else {
            c.pause
        };
        (speed, pause)
    }
}
impl Drop for Planner {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_model_still_respects_structure() {
        let planner = Planner {
            generation: Arc::new(AtomicU64::new(0)),
            results: Default::default(),
            requested: Default::default(),
            sender: None,
        };
        let p = Passage::parse(
            "What happened? It worked.\n\n## The takeaway\n\nIn other words, the copy is complete.",
        );
        assert_eq!(planner.delivery(&p, 0), (1., 420));
        assert_eq!(planner.delivery(&p, 1), (1., 790));
        assert_eq!(planner.delivery(&p, 2), (0.94, 790));
        assert_eq!(planner.delivery(&p, 3), (0.96, 0));
    }
    #[test]
    #[ignore = "requires Blue View Local Chat's installed Phi-4 mini model"]
    fn local_context_plan() {
        let mut planner = Planner::new();
        let p = Passage::parse(
            "How do we know the backup works? Open the backup folder and restore a single file. Yesterday the folder was empty. A backup is only useful if you can restore it.",
        );
        planner.prepare(&p, 0);
        let deadline = Instant::now() + Duration::from_secs(20);
        while planner.results.lock().unwrap().is_empty() {
            assert!(Instant::now() < deadline, "no local model directions");
            thread::sleep(Duration::from_millis(40));
        }
        let cues = planner.results.lock().unwrap().clone();
        eprintln!("Local narration directions: {cues:?}");
        assert!(cues.values().any(|c| *c == Cue::Key));
        planner.clear();
        assert!(planner.results.lock().unwrap().is_empty());
    }
}
