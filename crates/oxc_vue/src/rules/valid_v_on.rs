//! `vue/valid-v-on` — enforce valid `v-on` directives.

use oxc_htmlish_parser::ast::{AttributeKind, NodeId, NodeKind, Quote, Root};
use phf::{Set, phf_set};
use rustc_hash::FxHashSet;
use serde::Deserialize;

use crate::{
    Finding,
    expr::parses_as_v_on_handler_strict,
    sfc::{SfcDocument, has_v_pre},
};

pub const RULE_NAME: &str = "vue/valid-v-on";

static VALID_MODIFIERS: Set<&'static str> = phf_set! {
    "stop", "prevent", "capture", "self", "ctrl", "shift", "alt", "meta", "native", "once",
    "left", "right", "middle", "passive", "esc", "tab", "enter", "space", "up", "down",
    "delete", "exact",
};

static KEY_ALIASES: Set<&'static str> = phf_set! {
    "unidentified", "alt", "alt-graph", "caps-lock", "control", "fn", "fn-lock", "meta",
    "num-lock", "scroll-lock", "shift", "symbol", "symbol-lock", "hyper", "super", "enter",
    "tab", "arrow-down", "arrow-left", "arrow-right", "arrow-up", "end", "home", "page-down",
    "page-up", "backspace", "clear", "copy", "cr-sel", "cut", "delete", "erase-eof", "ex-sel",
    "insert", "paste", "redo", "undo", "accept", "again", "attn", "cancel", "context-menu",
    "escape", "execute", "find", "help", "pause", "select", "zoom-in", "zoom-out",
    "brightness-down", "brightness-up", "eject", "log-off", "power", "print-screen",
    "hibernate", "standby", "wake-up", "all-candidates", "alphanumeric", "code-input", "compose",
    "convert", "dead", "final-mode", "group-first", "group-last", "group-next",
    "group-previous", "mode-change", "next-candidate", "non-convert", "previous-candidate",
    "process", "single-candidate", "hangul-mode", "hanja-mode", "junja-mode", "eisu", "hankaku",
    "hiragana", "hiragana-katakana", "kana-mode", "kanji-mode", "katakana", "romaji", "zenkaku",
    "zenkaku-hankaku", "f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11",
    "f12", "soft1", "soft2", "soft3", "soft4", "channel-down", "channel-up", "close",
    "mail-forward", "mail-reply", "mail-send", "media-close", "media-fast-forward",
    "media-pause", "media-play-pause", "media-record", "media-rewind", "media-stop",
    "media-track-next", "media-track-previous", "new", "open", "print", "save", "spell-check",
    "key11", "key12", "audio-balance-left", "audio-balance-right", "audio-bass-boost-down",
    "audio-bass-boost-toggle", "audio-bass-boost-up", "audio-fader-front", "audio-fader-rear",
    "audio-surround-mode-next", "audio-treble-down", "audio-treble-up", "audio-volume-down",
    "audio-volume-up", "audio-volume-mute", "microphone-toggle", "microphone-volume-down",
    "microphone-volume-up", "microphone-volume-mute", "speech-correction-list",
    "speech-input-toggle", "launch-application1", "launch-application2", "launch-calendar",
    "launch-contacts", "launch-mail", "launch-media-player", "launch-music-player",
    "launch-phone", "launch-screen-saver", "launch-spreadsheet", "launch-web-browser",
    "launch-web-cam", "launch-word-processor", "browser-back", "browser-favorites",
    "browser-forward", "browser-home", "browser-refresh", "browser-search", "browser-stop",
    "app-switch", "call", "camera", "camera-focus", "end-call", "go-back", "go-home",
    "headset-hook", "last-number-redial", "notification", "manner-mode", "voice-dial", "t-v",
    "t-v3-d-mode", "t-v-antenna-cable", "t-v-audio-description", "t-v-audio-description-mix-down",
    "t-v-audio-description-mix-up", "t-v-contents-menu", "t-v-data-service", "t-v-input",
    "t-v-input-component1", "t-v-input-component2", "t-v-input-composite1",
    "t-v-input-composite2", "t-v-input-h-d-m-i1", "t-v-input-h-d-m-i2", "t-v-input-h-d-m-i3",
    "t-v-input-h-d-m-i4", "t-v-input-v-g-a1", "t-v-media-context", "t-v-network",
    "t-v-number-entry", "t-v-power", "t-v-radio-service", "t-v-satellite", "t-v-satellite-b-s",
    "t-v-satellite-c-s", "t-v-satellite-toggle", "t-v-terrestrial-analog",
    "t-v-terrestrial-digital", "t-v-timer", "a-v-r-input", "a-v-r-power", "color-f0-red",
    "color-f1-green", "color-f2-yellow", "color-f3-blue", "color-f4-grey", "color-f5-brown",
    "closed-caption-toggle", "dimmer", "display-swap", "d-v-r", "exit", "favorite-clear0",
    "favorite-clear1", "favorite-clear2", "favorite-clear3", "favorite-recall0",
    "favorite-recall1", "favorite-recall2", "favorite-recall3", "favorite-store0",
    "favorite-store1", "favorite-store2", "favorite-store3", "guide", "guide-next-day",
    "guide-previous-day", "info", "instant-replay", "link", "list-program", "live-content",
    "lock", "media-apps", "media-last", "media-skip-backward", "media-skip-forward",
    "media-step-backward", "media-step-forward", "media-top-menu", "navigate-in",
    "navigate-next", "navigate-out", "navigate-previous", "next-favorite-channel",
    "next-user-profile", "on-demand", "pairing", "pin-p-down", "pin-p-move", "pin-p-toggle",
    "pin-p-up", "play-speed-down", "play-speed-reset", "play-speed-up", "random-toggle",
    "rc-low-battery", "record-speed-next", "rf-bypass", "scan-channels-toggle",
    "screen-mode-next", "settings", "split-screen-toggle", "s-t-b-input", "s-t-b-power",
    "subtitle", "teletext", "video-mode-next", "wink", "zoom-toggle", "media-next-track",
    "media-previous-track",
};

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawOptions {
    modifiers: Vec<String>,
}

#[derive(Debug, Default, Clone)]
pub struct ValidVOnOptions {
    custom_modifiers: FxHashSet<String>,
}

impl ValidVOnOptions {
    /// Parse ESLint options `[{ modifiers?: string[] }]`.
    ///
    /// # Errors
    ///
    /// Returns an error if options fail schema validation.
    pub fn from_raw(raw: &[serde_json::Value]) -> Result<Self, String> {
        if raw.is_empty() {
            return Ok(Self::default());
        }
        if raw.len() > 1 {
            return Err(format!("Expected at most 1 option, received {}.", raw.len()));
        }
        let parsed: RawOptions =
            serde_json::from_value(raw[0].clone()).map_err(|error| error.to_string())?;
        Ok(Self { custom_modifiers: parsed.modifiers.into_iter().collect() })
    }
}

pub fn check(doc: &SfcDocument<'_>, options: &ValidVOnOptions, out: &mut Vec<Finding>) {
    let Some(root) = &doc.root else {
        return;
    };
    let Some(template) = &doc.template else {
        return;
    };
    let Some(template_id) = template.node_id else {
        return;
    };
    walk_children(root, template_id, doc.source, options, out);
}

fn walk_children(
    root: &Root<'_>,
    parent: NodeId,
    source: &str,
    options: &ValidVOnOptions,
    out: &mut Vec<Finding>,
) {
    for (id, node) in root.children(parent) {
        let NodeKind::Element(element) = &node.kind else {
            continue;
        };
        if has_v_pre(element, source) {
            continue;
        }
        for attr in &element.attributes {
            let AttributeKind::Vue(dir) = &attr.kind else {
                continue;
            };
            if !matches!(dir.name.slice(source), "on" | "@") {
                continue;
            }
            let mut has_verb_modifier = false;
            for &modifier in &dir.modifiers {
                let name = modifier.slice(source);
                if matches!(name, "stop" | "prevent") {
                    has_verb_modifier = true;
                }
                if !is_valid_modifier(name, &options.custom_modifiers) {
                    out.push(Finding {
                        rule: RULE_NAME,
                        message: format!("'v-on' directives don't support the modifier '{name}'."),
                        start: modifier.start,
                        end: modifier.end,
                        edits: Vec::new(),
                    });
                }
            }

            if has_verb_modifier {
                continue;
            }

            let Some(val) = attr.value else {
                let span = attr.span();
                out.push(Finding {
                    rule: RULE_NAME,
                    message:
                        "'v-on' directives require a value or verb modifier (like 'stop' or 'prevent')."
                            .to_string(),
                    start: span.start,
                    end: span.end,
                    edits: Vec::new(),
                });
                continue;
            };

            let raw = val.span.slice(source);
            if raw.is_empty() {
                let span = attr.span();
                out.push(Finding {
                    rule: RULE_NAME,
                    message:
                        "'v-on' directives require a value or verb modifier (like 'stop' or 'prevent')."
                            .to_string(),
                    start: span.start,
                    end: span.end,
                    edits: Vec::new(),
                });
                continue;
            }

            let trimmed = raw.trim();
            if trimmed.is_empty() {
                // Whitespace-only `v-on:click=" "` has no parsed expression and is empty.
                continue;
            }

            // Single bare JS keyword (e.g. `@click="const"`, `@click="delete"`) fails JS parsing
            // as a standalone handler; ESLint reports `avoidKeyword` on the quoted value span.
            if trimmed.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && !parses_as_v_on_handler_strict(trimmed)
            {
                let quote_len = u32::from(val.quote != Quote::None);
                let val_start = val.span.start.saturating_sub(quote_len);
                let val_end = val.span.end + quote_len;
                let value_text = &source[val_start as usize..val_end as usize];
                out.push(Finding {
                    rule: RULE_NAME,
                    message: format!(
                        "Avoid using JavaScript keyword as \"v-on\" value: {value_text}."
                    ),
                    start: val_start,
                    end: val_end,
                    edits: Vec::new(),
                });
            }
        }
        walk_children(root, id, source, options, out);
    }
}

fn is_valid_modifier(modifier: &str, custom: &FxHashSet<String>) -> bool {
    if VALID_MODIFIERS.contains(modifier)
        || KEY_ALIASES.contains(modifier)
        || custom.contains(modifier)
        || modifier.chars().count() == 1
    {
        return true;
    }
    // Mirror JS `Number.isSafeInteger(Number.parseInt(modifier, 10))`:
    // starts with an optional sign + ASCII decimal digits.
    let stripped = modifier.strip_prefix(['+', '-']).unwrap_or(modifier);
    stripped.bytes().next().is_some_and(|b| b.is_ascii_digit())
}
