//! Explicit local app preferences; no Windows APIs or process enumeration.
use crate::scroll_timing::Options;

pub(crate) const MAX_BYTES: usize = 16 * 1024;
const MAX_RULES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rule {
    Global,
    Exclude,
    Custom(Options),
}

#[derive(Clone, Default)]
pub(crate) struct Rules {
    entries: Vec<(String, Rule)>,
}

impl Rules {
    pub(crate) const fn new() -> Self {
        Self { entries: Vec::new() }
    }

    pub(crate) fn len(&self) -> usize { self.entries.len() }

    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        if text.len() > MAX_BYTES { return Err("Application rules exceed 16 KiB.".into()); }
        let mut rules = Self::new();
        for (index, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') { continue; }
            let bad = || format!("Invalid or duplicate application rule at line {}.", index + 1);
            let (name, value) = line.split_once('=').ok_or_else(bad)?;
            let name = name.trim().to_ascii_lowercase();
            if name.len() > 128 || !name.ends_with(".exe") || name.len() <= 4
                || !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'.' | b'_' | b'-'))
                || rules.entries.iter().any(|(known, _)| known == &name)
                || rules.entries.len() == MAX_RULES
            { return Err(bad()); }
            let value = value.trim();
            let rule = if value.eq_ignore_ascii_case("off") { Rule::Exclude }
                else {
                    let (speed, smoothing) = value.split_once(',').ok_or_else(bad)?;
                    let speed: u32 = speed.trim().parse().map_err(|_| bad())?;
                    let smoothing: u32 = smoothing.trim().parse().map_err(|_| bad())?;
                    if !(50..=200).contains(&speed) || !(40..=400).contains(&smoothing) {
                        return Err(bad());
                    }
                    Rule::Custom(Options { speed, smoothing })
                };
            rules.entries.push((name,rule));
        }
        Ok(rules)
    }

    pub(crate) fn lookup(&self, image: &str) -> Rule {
        let name = image.rsplit(['\\','/']).next().unwrap_or(image);
        self.entries.iter().find(|(candidate,_)| candidate.eq_ignore_ascii_case(name))
            .map_or(Rule::Global, |(_,rule)| *rule)
    }
}

// Require agreement among all non-null candidate recipients.
pub(crate) fn resolve(rules: impl IntoIterator<Item=Rule>, global: Options) -> Option<Options> {
    let mut selected = None;
    for rule in rules {
        let effective = match rule {
            Rule::Global => global,
            Rule::Exclude => return None,
            Rule::Custom(options) => options,
        };
        if selected.is_some_and(|previous| previous != effective) { return None; }
        selected=Some(effective);
    }
    Some(selected.unwrap_or(global))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_names_and_ranges() {
        let rules=Rules::parse("\u{feff}# opt-in\nGame.exe = off\nMy Editor.exe = 125, 180\n").unwrap();
        assert_eq!(rules.len(),2);
        assert_eq!(rules.lookup(r"C:\Apps\GAME.EXE"),Rule::Exclude);
        assert_eq!(rules.lookup("my editor.exe"),Rule::Custom(Options{speed:125,smoothing:180}));
        assert_eq!(rules.lookup("other-game.exe"),Rule::Global);
        for bad in ["foo.exe=49,160","foo.exe=100,401","foo.exe=off\nFOO.EXE=100,100",
            "*.exe=off",r"C:\foo.exe=off","foo.exe=100,100,100","foo.exe=off#comment","foo=off"] {
            assert!(Rules::parse(bad).is_err(),"{bad}");
        }
        assert!(Rules::parse(&" ".repeat(MAX_BYTES+1)).is_err());
        let too_many=(0..=MAX_RULES).map(|i|format!("app{i}.exe=off\n")).collect::<String>();
        assert!(Rules::parse(&too_many).is_err());
    }
    #[test]
    fn conservative_resolution() {
        let g=Options::default();
        let a=Options{speed:125,smoothing:180};
        let b=Options{speed:150,smoothing:160};
        assert_eq!(resolve([Rule::Global],g),Some(g));
        assert_eq!(resolve([Rule::Custom(a),Rule::Custom(a)],g),Some(a));
        assert_eq!(resolve([Rule::Global,Rule::Custom(a)],g),None);
        assert_eq!(resolve([Rule::Global,Rule::Custom(g)],g),Some(g));
        assert_eq!(resolve([Rule::Custom(a),Rule::Exclude],g),None);
        assert_eq!(resolve([Rule::Custom(a),Rule::Custom(b)],g),None);
    }
}
