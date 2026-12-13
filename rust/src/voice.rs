use anyhow::{Context, Result, ensure};
use libloading::Library;
use ort::{session::Session, value::Tensor};
use std::{
    collections::HashMap,
    ffi::{CStr, CString, c_char, c_int, c_void},
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};
use whatlang::Lang;

pub fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share")
        })
        .join("omarchy-read-aloud/speech")
}

pub fn language(text: &str) -> Result<(&'static str, &'static str)> {
    let lang = if text.chars().any(|c| matches!(c, '\u{3040}'..='\u{30ff}')) {
        Lang::Jpn
    } else if text.chars().any(|c| matches!(c, '\u{4e00}'..='\u{9fff}')) {
        Lang::Cmn
    } else if text.chars().any(|c| matches!(c, '\u{0900}'..='\u{097f}')) {
        Lang::Hin
    } else {
        whatlang::detect(text)
            .filter(|i| i.is_reliable())
            .map(|i| i.lang())
            .unwrap_or(Lang::Eng)
    };
    Ok(match lang {
        Lang::Eng => ("af_heart", "en-us"),
        Lang::Spa => ("ef_dora", "es"),
        Lang::Fra => ("ff_siwis", "fr-fr"),
        Lang::Ita => ("if_sara", "it"),
        Lang::Por => ("pf_dora", "pt-br"),
        Lang::Hin => ("hf_alpha", "hi"),
        Lang::Jpn => ("jf_alpha", "ja"),
        Lang::Cmn => ("zf_xiaobei", "cmn"),
        _ => anyhow::bail!("Kokoro has no voice for this language."),
    })
}

#[derive(Clone)]
pub struct Speaker {
    pub id: String,
    pub name: String,
    pub locale: &'static str,
}
impl Speaker {
    pub fn label(&self) -> &'static str {
        match self.locale {
            "en-us" => "English (US)",
            "en-gb" => "English (UK)",
            "es" => "Spanish",
            "fr-fr" => "French",
            "it" => "Italian",
            "hi" => "Hindi",
            "ja" => "Japanese",
            "pt-br" => "Portuguese (Brazil)",
            "cmn" => "Mandarin Chinese",
            _ => "Unknown language",
        }
    }
    pub fn example(&self) -> &'static str {
        match self.locale {
            "es" => "Hola, esta es mi voz. Hoy es un buen día para escuchar una historia.",
            "fr-fr" => "Bonjour, voici ma voix. Aujourd’hui, je vais vous raconter une histoire.",
            "it" => "Ciao, questa è la mia voce. Oggi ti racconto una storia.",
            "hi" => "नमस्ते। यह मेरी आवाज़ है। आज मैं आपको एक कहानी सुनाऊँगी।",
            "ja" => "こんにちは。これは私の声です。今日は短いお話をします。",
            "pt-br" => "Olá, esta é a minha voz. Hoje vou contar uma história.",
            "cmn" => "你好，这是我的声音。今天我想给你讲一个故事。",
            _ => "Hello, this is my voice. Today I'd like to tell you a story.",
        }
    }
    pub fn group(&self) -> &str {
        if self.locale.starts_with("en-") {
            "en-us"
        } else {
            self.locale
        }
    }
}
pub fn installed_speakers() -> Result<Vec<Speaker>> {
    let archive = zip::ZipArchive::new(File::open(data_dir().join("voices-v1.0.bin"))?)?;
    let mut voices = Vec::new();
    for file in archive.file_names() {
        let Some(id) = file.strip_suffix(".npy") else {
            continue;
        };
        let Some((prefix, name)) = id.split_once('_') else {
            continue;
        };
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_lowercase()) {
            continue;
        }
        let locale = match prefix {
            "af" | "am" => "en-us",
            "bf" | "bm" => "en-gb",
            "ef" | "em" => "es",
            "ff" | "fm" => "fr-fr",
            "hf" | "hm" => "hi",
            "if" | "im" => "it",
            "jf" | "jm" => "ja",
            "pf" | "pm" => "pt-br",
            "zf" | "zm" => "cmn",
            _ => continue,
        };
        let name = format!("{}{}", name[..1].to_ascii_uppercase(), &name[1..]);
        voices.push(Speaker {
            id: id.into(),
            name,
            locale,
        });
    }
    voices.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    Ok(voices)
}

struct Phonemizer {
    library: Library,
}
impl Phonemizer {
    fn open(native: &Path) -> Result<Self> {
        let file = native.join("libespeak-ng.so.1");
        let data = native.join("espeak-ng-data");
        let path = if data.join("phontab").is_file() {
            Some(CString::new(data.as_os_str().as_encoded_bytes())?)
        } else {
            None
        };
        // eSpeak owns global buffers. Only the synthesis thread calls these APIs.
        unsafe {
            let library = Library::new(if file.is_file() {
                file
            } else {
                PathBuf::from("libespeak-ng.so.1")
            })?;
            let init = library
                .get::<unsafe extern "C" fn(c_int, c_int, *const c_char, c_int) -> c_int>(
                    b"espeak_Initialize",
                )?;
            ensure!(
                init(
                    2,
                    0,
                    path.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()),
                    0
                ) > 0,
                "Could not initialize eSpeak NG"
            );
            Ok(Self { library })
        }
    }
    fn convert(&self, text: &str, locale: &str) -> Result<String> {
        let locale = CString::new(match locale {
            "en-gb" => "en",
            "fr-fr" => "fr",
            other => other,
        })?;
        let mut out = String::new();
        unsafe {
            let voice = self
                .library
                .get::<unsafe extern "C" fn(*const c_char) -> c_int>(b"espeak_SetVoiceByName")?;
            ensure!(voice(locale.as_ptr()) == 0, "Voice language unavailable");
            let convert = self.library.get::<unsafe extern "C" fn(
                *mut *const c_void,
                c_int,
                c_int,
            ) -> *const c_char>(b"espeak_TextToPhonemes")?;
            let mut start = 0;
            // Preserve the writer's punctuation as Kokoro tokens; eSpeak otherwise consumes it.
            let mut spans = Vec::new();
            for (i, c) in text.char_indices() {
                if !matches!(
                    c,
                    ',' | '.'
                        | '!'
                        | '?'
                        | ';'
                        | ':'
                        | '—'
                        | '…'
                        | '。'
                        | '？'
                        | '！'
                        | '，'
                        | '；'
                        | '：'
                ) {
                    continue;
                }
                let end = i + c.len_utf8();
                if matches!(c, ',' | '.' | ':')
                    && text[..i].ends_with(char::is_numeric)
                    && text[end..].starts_with(char::is_numeric)
                {
                    continue;
                }
                spans.push((&text[start..i], Some(c)));
                start = end;
            }
            spans.push((&text[start..], None));
            for (part, mark) in spans {
                if !part.trim().is_empty() {
                    let input = CString::new(part.replace('\0', " "))?;
                    let mut ptr = input.as_ptr().cast::<c_void>();
                    while !ptr.is_null() {
                        let before = ptr;
                        let result = convert(&mut ptr, 1, 2);
                        ensure!(
                            !result.is_null() && ptr != before,
                            "eSpeak could not read this phrase"
                        );
                        out.push_str(CStr::from_ptr(result).to_str()?.trim());
                        if !ptr.is_null() {
                            out.push(' ');
                        }
                    }
                }
                if let Some(c) = mark {
                    out.push(match c {
                        '。' => '.',
                        '？' => '?',
                        '！' => '!',
                        '，' => ',',
                        '；' => ';',
                        '：' => ':',
                        other => other,
                    });
                    out.push(' ');
                }
            }
        }
        Ok(out.trim().to_owned())
    }
}
pub struct Voice {
    model: Session,
    phonemes: Phonemizer,
    vocab: HashMap<char, i64>,
    styles: HashMap<String, Vec<u8>>,
    dir: PathBuf,
}
impl Voice {
    pub fn open() -> Result<Self> {
        let dir = data_dir();
        let native = dir.join("native");
        let ort = native.join("libonnxruntime.so");
        let runtime = if ort.is_file() {
            ort
        } else {
            PathBuf::from("libonnxruntime.so")
        };
        ort::init_from(runtime)?.with_telemetry(false).commit();
        let model = Session::builder()
            .map_err(|e| anyhow::anyhow!("{e}"))?
            .with_intra_threads(4)
            .map_err(|e| anyhow::anyhow!("{e}"))?
            .commit_from_file(dir.join("kokoro-v1.0.onnx"))
            .context("Run bin/setup-voice to install Kokoro")?;
        Ok(Self {
            model,
            phonemes: Phonemizer::open(&native)?,
            vocab: serde_json::from_str(include_str!("vocab.json"))?,
            styles: HashMap::new(),
            dir,
        })
    }
    pub fn speak(&mut self, text: &str, voice: (&str, &str), speed: f32) -> Result<Vec<i16>> {
        let phonemes = self.phonemes.convert(text, voice.1)?;
        let mut tokens = vec![0i64];
        tokens.extend(phonemes.chars().filter_map(|c| self.vocab.get(&c)));
        let n = tokens.len() - 1;
        ensure!(
            (1..=256).contains(&n),
            "Phrase exceeds Kokoro’s phoneme budget"
        );
        tokens.push(0);
        if !self.styles.contains_key(voice.0) {
            let mut archive = zip::ZipArchive::new(File::open(self.dir.join("voices-v1.0.bin"))?)?;
            let mut data = Vec::new();
            archive
                .by_name(&format!("{}.npy", voice.0))?
                .take(2_000_000)
                .read_to_end(&mut data)?;
            ensure!(
                data.starts_with(b"\x93NUMPY\x01\x00") && data.len() > 10,
                "Invalid Kokoro voice"
            );
            let offset = 10 + u16::from_le_bytes([data[8], data[9]]) as usize;
            ensure!(
                offset < data.len() && (data.len() - offset) % 1024 == 0,
                "Invalid voice dimensions"
            );
            self.styles
                .insert(voice.0.to_owned(), data.split_off(offset));
        }
        let styles = &self.styles[voice.0];
        let offset = (n - 1).min(styles.len() / 1024 - 1) * 1024;
        let style: Vec<f32> = styles[offset..offset + 1024]
            .chunks_exact(4)
            .map(|v| f32::from_le_bytes(v.try_into().unwrap()))
            .collect();
        let ids = Tensor::from_array(([1, tokens.len()], tokens))?;
        let result=self.model.run(ort::inputs!["input_ids"=>ids,"style"=>Tensor::from_array(([1,256],style))?,"speed"=>Tensor::from_array(([1],vec![speed]))?])?;
        let (_, samples) = result[0].try_extract_tensor::<f32>()?;
        ensure!(
            !samples.is_empty() && samples.len() <= 24_000 * 30,
            "Unexpected Kokoro audio duration"
        );
        let head = samples
            .iter()
            .position(|v| v.abs() > 0.001)
            .unwrap_or(0)
            .saturating_sub(480);
        let tail = (samples
            .iter()
            .rposition(|v| v.abs() > 0.001)
            .unwrap_or(samples.len() - 1)
            + 721)
            .min(samples.len());
        Ok(samples[head..tail]
            .iter()
            .map(|v| (v.clamp(-1., 1.) * 32767.) as i16)
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires the installed Kokoro voice pack"]
    fn installed_voices_synthesize_distinct_audio() {
        let speakers = installed_speakers().unwrap();
        let mut engine = Voice::open().unwrap();
        let mut clips = Vec::new();
        for id in ["af_heart", "bf_alice", "am_adam", "em_alex"] {
            let speaker = speakers.iter().find(|s| s.id == id).unwrap();
            let text = if speaker.locale == "es" {
                "Claro, podemos comenzar."
            } else {
                "The reader has a choice."
            };
            let clip = engine
                .speak(text, (&speaker.id, speaker.locale), 1.)
                .unwrap();
            assert!(clip.iter().any(|sample| sample.unsigned_abs() > 100));
            assert!(clips.iter().all(|previous| previous != &clip));
            clips.push(clip);
        }
    }
}
