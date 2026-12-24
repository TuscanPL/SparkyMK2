//! Pattern chains, `PTN/PATTERNCHAIN_nn.CHN` (`docs/re/04-patterns.md`): the patterns a
//! project plays in order. A small XML file, written here byte for byte as the unit does.

use std::fmt::Write;

use crate::FormatError;

/// Chains a project holds, and patterns a chain holds (Roland's manual).
pub const CHAINS: u8 = 16;
pub const MAX_STEPS: usize = 16;
const PATTERNS: u8 = 160;

const ROOT: &str = "ROLAND_SP404MKII_PATTERN_CHAIN";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chain {
    /// `All` or `Off`. The unit has a third mode, Current, whose spelling in the file has
    /// not been seen, so any other word is kept as it is.
    pub repeat: String,
    /// Position of the chain's cursor, from 0; -1 in a chain with no patterns.
    pub current: i8,
    /// Pattern slots in play order, from 0 (A1). The file numbers them from 0 too, unlike
    /// the names of the pattern files.
    pub steps: Vec<u8>,
}

impl Chain {
    pub fn parse(bytes: &[u8]) -> Result<Self, FormatError> {
        let bad = FormatError::BadChain;
        let text = std::str::from_utf8(bytes).map_err(|_| bad("not text"))?;
        let body = text
            .split_once(&format!("<{ROOT}>"))
            .and_then(|(_, rest)| rest.split_once(&format!("</{ROOT}>")))
            .ok_or(bad("not a pattern chain"))?
            .0;
        let mut chain = Self {
            repeat: "Off".into(),
            current: 0,
            steps: Vec::new(),
        };
        for line in body.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let (tag, value) = line
                .strip_prefix('<')
                .and_then(|l| l.strip_suffix("\"/>"))
                .and_then(|l| l.split_once("=\""))
                .ok_or(bad("unexpected line"))?;
            let not_a_number = |_| bad("not a number");
            match tag {
                "REPEAT VALUE" => chain.repeat = value.into(),
                "CURRENT VALUE" => chain.current = value.parse().map_err(not_a_number)?,
                "PTN NUMBER" => chain.steps.push(value.parse().map_err(not_a_number)?),
                _ => return Err(bad("unexpected line")),
            }
        }
        chain.check()?;
        Ok(chain)
    }

    /// A chain with no patterns, as the unit writes one when its last pattern is removed.
    /// The unit forgets a chain only through such a file: when the file is deleted, it keeps
    /// the chain it holds and writes it back later.
    pub fn cleared() -> Self {
        Self {
            repeat: "Off".into(),
            current: -1,
            steps: Vec::new(),
        }
    }

    fn check(&self) -> Result<(), FormatError> {
        let bad = FormatError::BadChain;
        if self.steps.len() > MAX_STEPS {
            return Err(bad("more than 16 patterns"));
        }
        if self.steps.iter().any(|&s| s >= PATTERNS) {
            return Err(bad("pattern number out of range"));
        }
        if self.current < -1 {
            return Err(bad("cursor"));
        }
        if self.repeat.is_empty() || !self.repeat.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(bad("repeat mode"));
        }
        Ok(())
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, FormatError> {
        self.check()?;
        let mut s = format!(
            "<?xml version=\"1.0\"?>\n<{ROOT}>\n\t<REPEAT VALUE=\"{}\"/>\n\t<CURRENT VALUE=\"{}\"/>\n",
            self.repeat, self.current
        );
        for step in &self.steps {
            let _ = writeln!(s, "\t<PTN NUMBER=\"{step}\"/>");
        }
        let _ = writeln!(s, "</{ROOT}>");
        Ok(s.into_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "<?xml version=\"1.0\"?>\n<ROLAND_SP404MKII_PATTERN_CHAIN>\n\t<REPEAT VALUE=\"Off\"/>\n\t<CURRENT VALUE=\"1\"/>\n\t<PTN NUMBER=\"0\"/>\n\t<PTN NUMBER=\"1\"/>\n\t<PTN NUMBER=\"1\"/>\n\t<PTN NUMBER=\"159\"/>\n</ROLAND_SP404MKII_PATTERN_CHAIN>\n";

    #[test]
    fn round_trips_a_file_in_the_units_layout() {
        let chain = Chain::parse(FILE.as_bytes()).unwrap();
        assert_eq!(chain.repeat, "Off");
        assert_eq!(chain.current, 1);
        assert_eq!(chain.steps, [0, 1, 1, 159]);
        assert_eq!(chain.to_bytes().unwrap(), FILE.as_bytes());
    }

    #[test]
    fn refuses_what_the_unit_cannot_hold() {
        let chain = |steps: Vec<u8>, repeat: &str| Chain {
            repeat: repeat.into(),
            current: 0,
            steps,
        };
        assert!(chain(vec![0; 16], "All").to_bytes().is_ok());
        assert!(chain(vec![0; 17], "All").to_bytes().is_err());
        assert!(chain(vec![160], "All").to_bytes().is_err());
        assert!(chain(vec![0], "\"/>").to_bytes().is_err());
        assert!(Chain::parse(b"<xml/>").is_err());
    }

    #[test]
    fn reads_and_writes_the_units_empty_chain() {
        const EMPTY: &str = "<?xml version=\"1.0\"?>\n<ROLAND_SP404MKII_PATTERN_CHAIN>\n\t<REPEAT VALUE=\"Off\"/>\n\t<CURRENT VALUE=\"-1\"/>\n</ROLAND_SP404MKII_PATTERN_CHAIN>\n";
        let chain = Chain::parse(EMPTY.as_bytes()).unwrap();
        assert_eq!(chain, Chain::cleared());
        assert_eq!(Chain::cleared().to_bytes().unwrap(), EMPTY.as_bytes());
    }

    /// Every chain of a local backup, when `SP404_BACKUP` names one.
    #[test]
    fn round_trips_backup_files() {
        let Ok(root) = std::env::var("SP404_BACKUP") else {
            return;
        };
        let mut dirs = vec![std::path::PathBuf::from(root)];
        let mut seen = 0;
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "CHN") {
                    let bytes = std::fs::read(&path).unwrap();
                    assert_eq!(
                        Chain::parse(&bytes).unwrap().to_bytes().unwrap(),
                        bytes,
                        "{path:?}"
                    );
                    seen += 1;
                }
            }
        }
        assert!(seen > 0);
    }
}
