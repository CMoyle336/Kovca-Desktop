//! Scripted input for unattended demo runs and screenshots.
//!
//! Input is synthesized with `Window::dispatch_keystroke`, which goes through
//! the same keymap and text-input path as real typing but not through the
//! operating system's input queue. Results gathered this way are reported as
//! synthetic-input verification, not as hands-on testing.
//!
//! Script lines (blank lines and `#` comments are ignored):
//! - `wait <ms>`
//! - `key <keystroke> [<keystroke>…]`, e.g. `key ctrl-k`
//! - `type <text>`
//! - `action <name>`, e.g. `action crm::NewWindow`
//! - `window <n>` sends later input to the n-th open window (0-based)
//! - `mark <label>` prints `MARK <label>` to stdout for an external capture tool
//! - `quit`

use std::path::Path;
use std::time::Duration;

use anyhow::Context as _;
use gpui_kit::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Wait(u64),
    Keys(Vec<Keystroke>),
    Type(String),
    Action(String),
    Window(usize),
    Mark(String),
    Quit,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Script {
    pub steps: Vec<Step>,
}

impl Script {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("couldn't read {}", path.display()))?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> anyhow::Result<Self> {
        let mut steps = Vec::new();
        for (number, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (command, rest) = line.split_once(' ').unwrap_or((line, ""));
            let step = match command {
                "wait" => Step::Wait(
                    rest.trim()
                        .parse()
                        .with_context(|| format!("line {}: bad wait", number + 1))?,
                ),
                "key" => {
                    let mut keys = Vec::new();
                    for key in rest.split_whitespace() {
                        // `Keystroke::parse` only accepts static text; scripts are loaded once.
                        let source: &'static str = Box::leak(key.to_owned().into_boxed_str());
                        match Keystroke::parse(source) {
                            Ok(keystroke) => keys.push(keystroke),
                            Err(_) => {
                                anyhow::bail!("line {}: invalid keystroke “{key}”", number + 1)
                            }
                        }
                    }
                    Step::Keys(keys)
                }
                "type" => Step::Type(rest.to_owned()),
                "action" => Step::Action(rest.trim().to_owned()),
                "window" => Step::Window(
                    rest.trim()
                        .parse()
                        .with_context(|| format!("line {}: bad window", number + 1))?,
                ),
                "mark" => Step::Mark(rest.trim().to_owned()),
                "quit" => Step::Quit,
                other => anyhow::bail!("line {}: unknown command “{other}”", number + 1),
            };
            steps.push(step);
        }
        Ok(Self { steps })
    }
}

fn char_keystroke(ch: char) -> Keystroke {
    let key = match ch {
        ' ' => "space".to_owned(),
        '\n' => "enter".to_owned(),
        _ => ch.to_lowercase().to_string(),
    };
    Keystroke {
        modifiers: Modifiers {
            shift: ch.is_uppercase(),
            ..Modifiers::default()
        },
        key,
        key_char: (ch != '\n').then(|| ch.to_string()),
    }
}

pub fn run(script: Script, cx: &mut App) {
    cx.spawn(async move |cx| {
        let mut target = 0usize;
        cx.background_executor()
            .timer(Duration::from_millis(800))
            .await;
        for step in script.steps {
            let window = cx.update(|cx| cx.windows().get(target).copied());
            match step {
                Step::Wait(ms) => {
                    cx.background_executor()
                        .timer(Duration::from_millis(ms))
                        .await
                }
                Step::Window(ix) => target = ix,
                Step::Mark(label) => {
                    println!("MARK {label}");
                    use std::io::Write as _;
                    std::io::stdout().flush().ok();
                }
                Step::Quit => {
                    cx.update(|cx| cx.quit());
                    return;
                }
                Step::Keys(keys) => {
                    let Some(window) = window else { continue };
                    for keystroke in keys {
                        window
                            .update(cx, |_, window, cx| window.dispatch_keystroke(keystroke, cx))
                            .ok();
                        cx.background_executor()
                            .timer(Duration::from_millis(60))
                            .await;
                    }
                }
                Step::Type(text) => {
                    let Some(window) = window else { continue };
                    for ch in text.chars() {
                        window
                            .update(cx, |_, window, cx| {
                                window.dispatch_keystroke(char_keystroke(ch), cx)
                            })
                            .ok();
                        cx.background_executor()
                            .timer(Duration::from_millis(15))
                            .await;
                    }
                }
                Step::Action(name) => {
                    let Some(window) = window else { continue };
                    window
                        .update(cx, |_, window, cx| match cx.build_action(&name, None) {
                            Ok(action) => window.dispatch_action(action, cx),
                            Err(error) => log::warn!("automation: unknown action {name}: {error}"),
                        })
                        .ok();
                }
            }
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use gpui_kit::Keystroke;

    use super::{Script, Step};

    #[test]
    fn parses_scripts() {
        let script = Script::parse("# demo\nwait 100\nkey ctrl-k\ntype north\naction crm::NewWindow\nwindow 1\nmark search\nquit\n").unwrap();
        assert_eq!(
            script.steps,
            vec![
                Step::Wait(100),
                Step::Keys(vec![Keystroke::parse("ctrl-k").unwrap()]),
                Step::Type("north".into()),
                Step::Action("crm::NewWindow".into()),
                Step::Window(1),
                Step::Mark("search".into()),
                Step::Quit,
            ]
        );
        assert!(Script::parse("fly away").is_err());
        assert!(Script::parse("wait soon").is_err());
    }
}
