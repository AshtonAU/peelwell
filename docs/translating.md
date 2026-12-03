# Translating Peelwell

Peelwell's interface speaks English, German, Spanish, French, Brazilian Portuguese, Japanese and Simplified Chinese. Settings ▸ Appearance ▸ Language chooses one. **System**, the default, uses the first of the computer's preferred languages that Peelwell speaks, and English when none matches. A change applies at once, without a restart.

Label artwork keeps its original words. File formats, logs and command-line diagnostics stay independent of the window language. The window translates print refusals, roll descriptions, stock and import warnings, and known validation errors. Other diagnostics appear with localised context and their original technical details.

## How it works

The messages live in `i18n/`, one flat JSON file per language:

| File | What it holds |
| --- | --- |
| `i18n/locales.json` | The languages, in the order Settings lists them. English comes first, as the source. |
| `i18n/en.json` | Every message, keyed by screen: `press.*` is Press, `library.*` the projects library, `settings.*` Settings, `workflow.*` notices from saving, printing and other actions, `names.*` names of things, `count.*` counted nouns, `common.*` shared words. |
| `i18n/<id>.json` | One language's messages, with the same keys. |
| `i18n/glossary/<id>.md` | That language's terms for Peelwell's own words: proof, approve, variant, project, Quick label, Press, stock, ribbon, serial, layer, template and more. |

`build.rs` compiles the files with Rune's catalogue generator (`rune-i18n`), so the program carries every language and a key the code names but English lacks fails the build. A message a language lacks falls back to English.

In the code:

- `t!("press.review.title")` is a message.
- `t!("workflow.print.sending_to", printer = name)` fills `{{printer}}`.
- `tn!("count.labels", n)` picks the plural form for `n` (`count.labels.one`, `count.labels.other` and the language's other CLDR categories) and writes `{{count}}` in the language's digits.
- `k!("settings.nav.appearance")` is a key checked at build time for a constant table, read with `i18n::tr`.
- `i18n::count(n)` writes a count or quantity in the language's digits, and `i18n::ago` says how long ago something happened.
- `i18n::names` translates the names the design library keeps in English for files and agents: print modes, media, QR helpers, support tiers and more.

## Messages

- Each message is a whole sentence, label or button. Code never joins translated pieces into a sentence, so a translation can put words in any order.
- `{{name}}` placeholders hold values: a file or printer name, a number or an error. A translation keeps every placeholder exactly, in whatever position its grammar needs.
- A plural has a form for each CLDR category the language uses, each with `{{count}}`: `one` and `other` in English and German; `one`, `many` and `other` in Spanish, French and Portuguese (`many` is for exact millions); only `other` in Japanese and Chinese.
- Product, maker and symbology names (Peelwell, NIIMBOT, Code 128), unit symbols (mm, in, dpi), the `·` separator and shortcut glyphs stay as they are.
- Write in the app's voice: calm, plain and short, with the platform's usual words, such as "Einstellungen" or "Paramètres" for Settings.

## Adding a language

1. Add an entry to `i18n/locales.json`: an `id` (the file name), its BCP 47 `tag` (`it`, `zh-Hant`), and the `label` it calls itself in its own language (`Italiano`).
2. Write `i18n/glossary/<id>.md` first. Settle the glossary terms and keep them throughout.
3. Copy `i18n/en.json` to `i18n/<id>.json` and translate every message. Write the plural forms the language uses.
4. Add the id to the expected list in `the_languages_are_the_ones_shipped_each_with_a_glossary` in `src/i18n/tests.rs`.
5. Run the checks below, then look at the screens in the new language.

To change English, edit `i18n/en.json` and the same key in every language. A new message that's not yet translated falls back to English, but the catalogue tests insist every language has it before a release.

## Testing

```sh
cargo test --locked --lib i18n     # the catalogues
cargo test --locked --test workflows languages   # German and Japanese screens, headless
```

The catalogue tests check that every language has exactly the English keys, keeps each message's placeholders, has a plural form for each category its plural rules use and none they never use, and has a glossary. Another test checks that every English key is still used by the code.

The headless workflow opens the library, the Design workspace, Press and Settings in German and in Japanese and checks they show translated text and no key names. Every other test runs in English: `LANGUAGE=en` is set for each headless run, and unit tests never change the language.

To look at a language, give a sandboxed run a settings file:

```sh
tmp=$(mktemp -d); mkdir -p "$tmp/.config/peelwell"
echo '{"version":1,"language":"de"}' > "$tmp/.config/peelwell/settings.json"
env -u XDG_CONFIG_HOME -u XDG_STATE_HOME -u XDG_DATA_HOME HOME="$tmp" \
  target/debug/peelwell --script steps.json --snap de.png --at mark:end --size 1100x720
```

Check the longest language (German) and the CJK ones (Japanese, Chinese) at 1100 × 720 and 1440 × 900, in both themes. Text should wrap or the layout flex; never shorten a translation to make it fit. Japanese and Chinese text uses the system's CJK fonts through Rune's fallback, and Han characters take the forms of the chosen language.
