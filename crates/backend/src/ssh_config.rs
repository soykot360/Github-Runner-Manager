//! The computers named in this person's SSH configuration. Only names are
//! returned: addresses, keys and options stay with ssh.
use crate::computers::valid;
use anyhow::{Context, Result};
use std::io::{ErrorKind, Read};
use std::path::Path;

pub fn computers() -> Result<Vec<String>> {
    computers_of(&std::env::home_dir().context("could not find your home folder")?)
}

pub fn computers_of(home: &Path) -> Result<Vec<String>> {
    let mut names = vec![];
    match read(home, &home.join(".ssh").join("config"), 0, &mut names) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
        _ => Ok(names),
    }
}

/// One Host block.
#[derive(Default)]
struct Block {
    names: Vec<String>,
    /// A fixed HostName: every name in the block is one computer.
    same: bool,
}

impl Block {
    fn end(&mut self, names: &mut Vec<String>) {
        let block = std::mem::take(self);
        for name in block.names.into_iter().filter(|n| valid(n)) {
            if !names.contains(&name) {
                names.push(name);
            }
            if block.same {
                break;
            }
        }
    }
}

/// Adds the Host names of one configuration file and of those it includes.
/// Patterns name no single computer, and "User git" is a Git service.
fn read(home: &Path, path: &Path, depth: usize, names: &mut Vec<String>) -> std::io::Result<()> {
    if !std::fs::metadata(path)?.is_file() {
        return Ok(());
    }
    let mut data = vec![];
    std::fs::File::open(path)?.take(1 << 20).read_to_end(&mut data)?;
    let mut block = Block::default();
    for line in String::from_utf8_lossy(&data).lines().map(str::trim) {
        let Some(end) = line.find([' ', '\t', '=']).filter(|_| !line.starts_with('#')) else {
            continue;
        };
        let values = line[end..].trim_start_matches([' ', '\t', '=']).split_whitespace();
        let values: Vec<_> = values.take_while(|v| !v.starts_with('#')).map(|v| v.trim_matches('"')).collect();
        match line[..end].to_ascii_lowercase().as_str() {
            "host" => {
                block.end(names);
                block.names = values.into_iter().map(Into::into).collect();
            }
            "match" => block.end(names),
            "user" if values == ["git"] => block.names.clear(),
            "hostname" => block.same = values.len() == 1 && !values[0].contains('%'),
            // 16 is the limit ssh has.
            "include" if depth < 16 => {
                for pattern in values {
                    let pattern = match pattern.strip_prefix("~/") {
                        Some(rest) => home.join(rest),
                        None => home.join(".ssh").join(pattern),
                    };
                    for included in glob::glob(&pattern.to_string_lossy()).into_iter().flatten().flatten() {
                        _ = read(home, &included, depth + 1, names); // ssh also goes on without a file it cannot read
                    }
                }
            }
            _ => {}
        }
    }
    block.end(names);
    Ok(())
}
