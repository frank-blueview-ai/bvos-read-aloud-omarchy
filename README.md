# BvOs Intelligence Read Aloud

![Read Aloud 0.3.2 with playback controls, speed slider and Voices menu](docs/playback-card.png)

Read selected or copied text on Omarchy using the local Kokoro speech engine. A frameless strip opens in the upper-right corner of the active screen and follows you across workspaces. Hover to reveal the playback controls and scrollable text preview. Move the pointer away to roll the card back up. The green bars in the header animate while the passage plays. Drag the BvOs title to move the card. The card follows Omarchy’s light or dark theme using the BVOS palette and updates its corner radius when Hyprland’s rounding changes.

| Action | Shortcut |
| --- | --- |
| Start reading or resume playback | Ctrl + Up or click the header’s play icon when a passage is loaded |
| Pause | Ctrl + Down or click the playback indicator |
| Previous or next sentence | Ctrl + Left / Right |
| Skip the rest of the current Markdown table | Click Next or press Ctrl + Right inside a table. Playback finishes if the table ends the passage. |
| Read a new selection, with clipboard fallback | Super + Shift + R |
| Read the clipboard directly | Super + Alt + R |
| Resize the expanded passage card | Drag its lower-left corner. The player remembers the width and height. |
| Choose a narration voice | Click **Voices** beside Speed. The picker opens in the passage language. Click the language name to browse another language. Click **Hear** to preview a voice in its language, then click its name to save it for passages in that language. |
| Change speech speed | Drag **Speed** from 0.5× to 2.0×. Once focused, Left and Right adjust it by 0.1×. The setting takes effect at the next speech segment and carries over when you reopen the player. |
| Enter fullscreen | Click the four-corner icon beside × in the title bar |
| Return to the card | Click the same icon or press Esc in fullscreen |
| Switch highlight mode in fullscreen | Click the mode name beside Edit |
| Adjust window opacity (with the BVOS opacity plugin) | Click ◐ in the title bar |
| Close the player | Click ×, or press Esc while the compact card has focus |

## Choose and preview a voice in 0.3.2

Open the card with **Ctrl + Up**, hover over it, and click **Voices** beside the speed slider. The picker opens in the detected passage language. Click the language name to browse the installed pack of 54 voices across eight languages. English voices also show their US or UK accent.

| Browse languages | Hear a sample | Check your selection |
| --- | --- | --- |
| ![Language menu in the expanded player](docs/language-menu.png) | ![Spanish voices with Stop beside Alex while his sample plays](docs/voice-preview.png) | ![Check mark beside Alex in the Spanish voice list](docs/saved-voice.png) |

Click **Hear** to play a short phrase in that voice’s language. **Stop** ends the sample early. Click the voice’s **name** to save it for that language. You can preview Spanish while reading an English passage. The English voice preference stays in place. [Listen to Alex’s Spanish preview](docs/alex-spanish-preview.wav).

To hear how the player handles changes of thought, listen for the pause before the heading in this recording. Drag **Speed** to adjust the pace of subsequent speech segments. During a Markdown table, one click on **Next** jumps past the remaining cells. [Listen to the narration example](docs/narration-sample.wav).

## Install

On Omarchy Quattro with Lua-based Hyprland, add the bar widget from the [Omarchy Marketplace](https://plugins.omarchy.org/plugin.html?id=blueview.read-aloud) or run:

```sh
omarchy plugin add https://github.com/frank-blueview-ai/bvos-read-aloud-omarchy.git --enable
```

If you already have the widget, run `omarchy plugin update blueview.read-aloud`, then run setup again to rebuild the player. The installed version appears beside **BvOs** and is also available from `~/.local/bin/omarchy-read-aloud --version`.

Then run setup from an Omarchy terminal:

```sh
"${XDG_CONFIG_HOME:-$HOME/.config}/omarchy/plugins/blueview.read-aloud/bin/setup"
```

Setup installs missing system packages through Pacman, builds the player for your account, adds the desktop launcher, and backs up your Hyprland bindings before adding shortcuts. It reuses model files from Blue View Local Chat or an earlier standalone setup after checking their SHA-256 hashes. On a fresh installation, accept the voice download prompt to enable speech.

To install without the bar widget, clone this repository and run `./bin/setup` from the checkout.

The Rust player uses GPUI on Wayland, native ONNX Runtime and eSpeak NG for Kokoro, and GStreamer for audio output. New installations download about 354 MB of model and voice data from [kokoro-onnx](https://github.com/thewh1teagle/kokoro-onnx). It checks both downloads against pinned SHA-256 hashes before installing them. Kokoro's model is [Apache 2.0 licensed](https://huggingface.co/hexgrad/Kokoro-82M/blob/main/LICENSE), and the model files are downloaded separately. The player and widget are MIT licensed.

## Use Read Aloud

Press **Ctrl + Up** after copying a sentence. Middle-click the bar widget to read a selection or right-click it to read the clipboard. Click the double oval in the card or the bar to visit [Blue View](https://blueview.ai). The player synthesizes speech on a background thread and prepares the next speech chunk while the current one plays. It uses no remote speech API.

On opening, Ctrl+Up prefers copied text when both a copy and a selection are available. While the card is open, a new plain-text copy replaces the preview. Synthesis starts when you press Play or Ctrl+Up. Long sentences are split into speech chunks of at most 160 UTF-16 code units, at clause boundaries when possible, then at word boundaries. The preview renders Markdown headings, lists, links, emphasis, and code, and follows the active highlight during playback. Choose Edit to change the source, then press Ctrl+Up to read the edited passage. The speech engine reads inline words and phrases, including text in backticks. It skips fenced and indented code blocks and filters decorative symbols such as arrows, bullets, and emoji. Edits stay in the player. Ctrl+Down, Ctrl+Left, and Ctrl+Right are captured only while the playback card is open. Ctrl+Up is the global start shortcut.

The player looks for voice and model files under `$XDG_DATA_HOME/omarchy-read-aloud/speech`. The default XDG data directory is `~/.local/share`. To reuse model files from another location, set `BLUE_VIEW_ASSET_DIR` before running voice setup. It checks `$BLUE_VIEW_ASSET_DIR/speech` for the two pinned model files.

### Narration

Ordinary sentences follow the voice’s punctuation. The player gives the listener a longer break at a new paragraph and around a heading, and a shorter beat between list items. Headings have a slightly slower delivery.

On machines with Blue View Local Chat’s Phi-4 Mini Instruct profile and bundled llama.cpp runtime, the player also reads ahead locally. It considers the opening, nearby lines and intended listener to select a takeaway for emphasis and an explanation for a more measured pace. Playback uses directions as they become available. Structural pacing works independently. The model location follows Local Chat’s `BLUE_VIEW_LLM_HOME` setting, which defaults to `~/local-llm`.

## Fullscreen reading and highlighting

1. Load a passage and hover over the floating card to show its controls.
2. Click the four-corner icon next to **×**. The preview fills the monitor, with larger serif text and more space between lines and paragraphs. Markdown headings, lists, and emphasis remain visible.
3. Click **Sentence** next to **Edit** to cycle through **Sentence → Paragraph → Word → Sentence**. The button always shows the active mode. You can switch while reading or paused.
4. Click the fullscreen icon again or press **Esc** to return to the card at its original position. Playback continues through either transition.

| Mode | What follows the audio |
| --- | --- |
| Sentence | The current spoken sentence. This is the default. |
| Paragraph | The formatted paragraph containing the current spoken sentence. |
| Word | An estimated current word within the spoken sentence. The highlight advances with audio playback and holds its position when paused. Kokoro does not supply word timestamps, so the highlight can lead or lag the voice. |

### Sentence mode

![The first sentence highlighted while the second sentence in the same paragraph stays unshaded](docs/fullscreen-sentence.png)

### Paragraph mode

![Both sentences in the first paragraph highlighted while the second paragraph stays unshaded](docs/fullscreen-paragraph.png)

### Word mode

![Only the word gamma highlighted in the first sentence, with the Word mode button beside Edit](docs/fullscreen-word.png)

## Development

Run `./bin/build` to compile the Cargo-locked Rust application and `omarchy plugin validate .` to validate the plugin. Test from an Omarchy terminal with `./build/omarchy-read-aloud --text "First sentence. Here is another."`

To remove the player, remove its binary, desktop entry, icon, and `~/.config/hypr/read-aloud.lua` and delete the marked **Blue View Read Aloud** block from your Hyprland bindings. Reload Hyprland, then use `omarchy plugin remove blueview.read-aloud` if you installed the bar button. To remove the standalone model and voice libraries, remove the `omarchy-read-aloud/speech` directory from your XDG data directory.
