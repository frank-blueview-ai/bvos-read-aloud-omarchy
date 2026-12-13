use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use regex::Regex;
use std::{ops::Range, sync::LazyLock};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Prose,
    Heading,
    Item,
    Cell(usize, usize),
    Code,
}
#[derive(Clone, Debug)]
pub struct Run {
    pub range: Range<usize>,
    pub bold: bool,
    pub italic: bool,
    pub mono: bool,
    pub link: bool,
}
#[derive(Default, Debug)]
pub struct Block {
    pub text: String,
    pub kind: Kind,
    pub runs: Vec<Run>,
    hidden: Vec<Range<usize>>,
}
#[derive(Debug)]
pub struct Chunk {
    pub text: String,
    pub block: usize,
    pub range: Range<usize>,
    pub pause: u64,
}
#[derive(Default, Debug)]
pub struct Passage {
    pub blocks: Vec<Block>,
    pub chunks: Vec<Chunk>,
}

static DECORATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"</?[a-zA-Z][^<>]*>|[#*0-9]\u{fe0f}?\u{20e3}|\p{Regional_Indicator}+|\p{Extended_Pictographic}[\p{Extended_Pictographic}\p{Emoji_Modifier}\u{fe0e}\u{fe0f}\u{200d}]*|[←-⇿─-◿⟰-⟿⤀-⥿➔-➾•‣★☆✓✔✗✘`*_~|]+|<[-=]+>?|[-=]+>"
).unwrap()
});

impl Passage {
    pub fn parse(source: &str) -> Self {
        let mut doc = Self::default();
        let mut block = Block::default();
        let (mut bold, mut italic, mut item) = (0usize, 0usize, 0usize);
        let (mut table, mut row) = (0, 0);
        let mut link = None;
        let flush = |b: &mut Block, d: &mut Self| {
            if !b.text.trim().is_empty() {
                d.blocks.push(std::mem::take(b));
            }
        };
        for event in Parser::new_ext(
            source,
            Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS,
        ) {
            match event {
                Event::Start(tag) => match tag {
                    Tag::Heading { .. } => {
                        flush(&mut block, &mut doc);
                        block.kind = Kind::Heading;
                    }
                    Tag::Paragraph => {
                        flush(&mut block, &mut doc);
                        if item > 0 {
                            block.kind = Kind::Item;
                        }
                    }
                    Tag::CodeBlock(_) => {
                        flush(&mut block, &mut doc);
                        block.kind = Kind::Code;
                    }
                    Tag::Item => {
                        flush(&mut block, &mut doc);
                        item += 1;
                        block.kind = Kind::Item;
                    }
                    Tag::Table(_) => {
                        flush(&mut block, &mut doc);
                        table += 1;
                        row = 0;
                    }
                    Tag::TableRow => row += 1,
                    Tag::TableCell => {
                        flush(&mut block, &mut doc);
                        block.kind = Kind::Cell(table, row);
                    }
                    Tag::Strong => bold += 1,
                    Tag::Emphasis => italic += 1,
                    Tag::Link { dest_url, .. } => link = Some(dest_url.into_string()),
                    _ => {}
                },
                Event::End(tag) => match tag {
                    TagEnd::Paragraph
                    | TagEnd::Heading(_)
                    | TagEnd::TableCell
                    | TagEnd::CodeBlock => flush(&mut block, &mut doc),
                    TagEnd::Item => {
                        flush(&mut block, &mut doc);
                        item -= 1;
                    }
                    TagEnd::Strong => bold -= 1,
                    TagEnd::Emphasis => italic -= 1,
                    TagEnd::Link => link = None,
                    _ => {}
                },
                Event::HardBreak | Event::SoftBreak => {
                    if matches!(event, Event::HardBreak)
                        || block
                            .text
                            .trim_end()
                            .ends_with(['.', '!', '?', '。', '？', '！'])
                    {
                        let kind = block.kind;
                        flush(&mut block, &mut doc);
                        block.kind = kind;
                    } else {
                        block.text.push(' ');
                    }
                }
                Event::Text(ref text) | Event::Code(ref text) => {
                    let start = block.text.len();
                    block.text.push_str(text);
                    let range = start..block.text.len();
                    if link.as_deref() == Some(text.as_ref()) {
                        block.hidden.push(range.clone());
                    }
                    block.runs.push(Run {
                        range,
                        bold: bold > 0,
                        italic: italic > 0,
                        mono: matches!(event, Event::Code(_)),
                        link: link.is_some(),
                    });
                }
                Event::Rule => flush(&mut block, &mut doc),
                _ => {}
            }
        }
        flush(&mut block, &mut doc);
        for (i, b) in doc.blocks.iter().enumerate() {
            if b.kind == Kind::Code {
                continue;
            }
            let mut bytes = b.text.as_bytes().to_vec();
            for range in DECORATION
                .find_iter(&b.text)
                .map(|m| m.range())
                .chain(b.hidden.iter().cloned())
            {
                bytes[range].fill(b' ');
            }
            let clean = String::from_utf8(bytes).expect("complete UTF-8 character ranges");
            let first = doc.chunks.len();
            for (offset, sentence) in clean.split_sentence_bound_indices() {
                let mut start = offset;
                let end = offset + sentence.len();
                while start < end {
                    let rest = &clean[start..end];
                    start += rest.len() - rest.trim_start().len();
                    if start == end {
                        break;
                    }
                    let mut stop = start;
                    let (mut units, mut word, mut clause) = (0, 0, 0);
                    for (n, ch) in clean[start..end].char_indices() {
                        if units + ch.len_utf16() > 160 {
                            break;
                        }
                        units += ch.len_utf16();
                        stop = start + n + ch.len_utf8();
                        if ch.is_whitespace() {
                            word = start + n;
                        }
                        if units >= 60
                            && (matches!(ch, '，' | '；' | '：' | '、' | '—')
                                || (matches!(ch, ',' | ';' | ':')
                                    && clean[stop..end].starts_with(char::is_whitespace)))
                        {
                            clause = stop;
                        }
                    }
                    if stop < end {
                        if clause > start {
                            stop = clause;
                        } else if word > start && !clean[stop..].starts_with(char::is_whitespace) {
                            stop = word;
                        }
                    }
                    let phrase = clean[start..stop].trim_end();
                    if phrase.contains(char::is_alphanumeric) {
                        doc.chunks.push(Chunk {
                            text: phrase.split_whitespace().collect::<Vec<_>>().join(" "),
                            block: i,
                            range: start..start + phrase.len(),
                            pause: if stop == end {
                                240
                            } else if stop == clause {
                                90
                            } else {
                                20
                            },
                        });
                    }
                    start = stop;
                }
            }
            if first > 0 && first < doc.chunks.len() {
                let prev = &mut doc.chunks[first - 1];
                let previous = doc.blocks[prev.block].kind;
                prev.pause = match (previous, b.kind) {
                    (Kind::Heading, _) | (_, Kind::Heading) => 790,
                    (Kind::Cell(a, _), Kind::Cell(b, _)) if a == b => 180,
                    (Kind::Item, Kind::Item) => 400,
                    _ => 590,
                };
            }
        }
        if let Some(last) = doc.chunks.last_mut() {
            last.pause = 0;
        }
        doc
    }
    pub fn table(&self, index: usize) -> Option<usize> {
        match self.blocks.get(self.chunks.get(index)?.block)?.kind {
            Kind::Cell(id, _) => Some(id),
            _ => None,
        }
    }
    pub fn forward(&self, index: usize) -> usize {
        match self.table(index) {
            None => index + 1,
            Some(id) => (index + 1..self.chunks.len())
                .find(|&i| self.table(i) != Some(id))
                .unwrap_or(self.chunks.len()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn narration() {
        let p = Passage::parse(
            "One. Two.\n\n## Why?\n\nRead `claro` ✅ here.\n\n~~~\nhidden\n~~~\n\n| A | B |\n|---|---|\n| a | b |\n\nDone.",
        );
        assert_eq!(
            p.chunks.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(),
            [
                "One.",
                "Two.",
                "Why?",
                "Read claro here.",
                "A",
                "B",
                "a",
                "b",
                "Done."
            ]
        );
        assert_eq!(
            p.chunks.iter().map(|c| c.pause).collect::<Vec<_>>(),
            [240, 790, 790, 590, 180, 180, 180, 590, 0]
        );
        assert_eq!(p.forward(5), 8);
    }
}
