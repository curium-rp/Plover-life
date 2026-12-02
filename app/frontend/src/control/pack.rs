//! `pack ...` (`git-history.md` §7.8): building the stock packs and their
//! patches, for developers. Files only: no app or dictionary is needed.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use plover_backend::pack::{self, FileChange, Meta, Patch, Stock};

use super::args::Args;
use super::reply::Reply;

const USAGE: &str = "pack build <plover|lapwing|shared> <folder> <version> [upstream] · pack verify · \
                     pack diff <pack> <folder> · pack patch <pack> <folder> <version> [upstream] · pack fold <pack>";

/// Where `pack` writes: the packs folder found, else `packs` in the working folder.
fn packs_target() -> PathBuf {
    crate::stock::packs_folder().unwrap_or_else(|| PathBuf::from("packs"))
}

fn stock_of(packs: &Path, name: &str) -> Result<Stock, String> {
    Stock::open(&packs.join(format!("{name}.db"))).map_err(|e| format!("{e}\nBuild it first: pack build {name} <folder> <version>"))
}

/// What a raw folder changes against the pack and its patches.
fn changes(stock: &Stock, folder: &str) -> Result<Vec<(String, FileChange)>, String> {
    let old = stock.contents()?;
    let new = pack::read_folder(Path::new(folder))?;
    let mut out = Vec::new();
    for name in old.keys().chain(new.keys()).collect::<BTreeSet<_>>() {
        if let Some(change) = pack::file_change(name, old.get(name).map(Vec::as_slice), new.get(name).map(Vec::as_slice))? {
            out.push((name.clone(), change));
        }
    }
    Ok(out)
}

fn described(files: &[(String, FileChange)]) -> String {
    let lines: Vec<String> = files
        .iter()
        .map(|(f, c)| match c {
            FileChange::Entries(rows) => format!("  {f}: {} entries", rows.len()),
            FileChange::Whole(None) => format!("  {f}: removed"),
            FileChange::Whole(Some(_)) => format!("  {f}: the whole file"),
        })
        .collect();
    if lines.is_empty() { "  nothing changed".into() } else { lines.join("\n") }
}

pub(super) fn run(args: &Args) -> Result<Reply, String> {
    let words: Vec<&str> = args.words.iter().map(String::as_str).collect();
    let packs = packs_target();
    match words.as_slice() {
        ["help"] => Ok(Reply::done(USAGE.replace(" · ", "\n"))),
        ["build", name, folder, version, rest @ ..] if rest.len() <= 1 => {
            let in_dicts = match *name {
                "plover" | "lapwing" => *name,
                "shared" => "",
                _ => return Err("A pack is plover, lapwing or shared.".into()),
            };
            let files = pack::read_folder(Path::new(folder))?;
            if files.is_empty() {
                return Err(format!("{folder} has no files."));
            }
            std::fs::create_dir_all(&packs).map_err(|e| format!("{}: {e}", packs.display()))?;
            let upstream = rest.first().map_or(String::new(), |u| (*u).to_owned());
            let meta = Meta { theory: (*name).into(), version: (*version).into(), upstream, folder: in_dicts.into() };
            let out = packs.join(format!("{name}.db"));
            pack::build(&out, &meta, &files)?;
            Ok(Reply::done(format!("{}: {} files, version {version}.", out.display(), files.len())))
        }
        ["verify"] => {
            let mut lines = Vec::new();
            for path in pack::packs_in(&packs) {
                let stock = Stock::open(&path)?;
                let n = stock.pack.verify()?;
                stock.contents()?;
                let meta = &stock.pack.meta;
                lines.push(format!("{} {}: {n} files, {} patch(es), now {}", meta.theory, meta.version, stock.patches.len(), stock.version()));
            }
            if lines.is_empty() {
                return Err(format!("No packs in {}.", packs.display()));
            }
            Ok(Reply::done(lines.join("\n")))
        }
        ["diff", name, folder] => {
            let stock = stock_of(&packs, name)?;
            Ok(Reply::done(format!("{name} {} → {folder}:\n{}", stock.version(), described(&changes(&stock, folder)?))))
        }
        ["patch", name, folder, version, rest @ ..] if rest.len() <= 1 => {
            let stock = stock_of(&packs, name)?;
            let files = changes(&stock, folder)?;
            if files.is_empty() {
                return Err(format!("{folder} is as the {name} pack is now: no patch needed."));
            }
            let upstream = rest.first().map_or(String::new(), |u| (*u).to_owned());
            let patch = Patch { theory: (*name).into(), from: stock.version().into(), to: (*version).into(), upstream, files };
            let out = packs.join(format!("{name}-{version}.patch.json"));
            if out.exists() {
                return Err(format!("{} is there already.", out.display()));
            }
            std::fs::write(&out, patch.to_text()).map_err(|e| format!("{}: {e}", out.display()))?;
            Ok(Reply::done(format!("{}:\n{}", out.display(), described(&patch.files))))
        }
        ["fold", name] => {
            let stock = stock_of(&packs, name)?;
            if stock.patches.is_empty() {
                return Err(format!("The {name} pack has no patches to fold in."));
            }
            let files = stock.contents()?;
            let last = stock.patches.last().map(|p| p.upstream.clone()).filter(|u| !u.is_empty());
            let meta = Meta { version: stock.version().into(), upstream: last.unwrap_or(stock.pack.meta.upstream.clone()), ..stock.pack.meta.clone() };
            let n = stock.patches.len();
            drop(stock); // closed, so Windows lets the pack be replaced
            pack::build(&packs.join(format!("{name}.db")), &meta, &files)?;
            for entry in std::fs::read_dir(&packs).into_iter().flatten().flatten() {
                let file = entry.file_name().to_string_lossy().into_owned();
                if file.starts_with(&format!("{name}-")) && file.ends_with(".patch.json") {
                    std::fs::remove_file(entry.path()).map_err(|e| format!("{file}: {e}"))?;
                }
            }
            Ok(Reply::done(format!("{name} {}: {n} patch(es) folded in.", meta.version)))
        }
        _ => Err(format!("Usage: {USAGE}")),
    }
}
