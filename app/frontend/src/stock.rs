//! The stock dictionaries (`git-history.md` §7): the packs shipped with the
//! app, unpacked into `dicts/` on start, and their updates offered in History
//! to accept, reject or roll back.
//!
//! Only files in the `stock_files` manifest are managed. A file that was
//! there first, with other content, is the user's own and never touched.
//! Nothing here is on the stroke path: the engine reads `dicts/` as always.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use plover_backend::overlay::{Overlay, StockFile, StockUpdate};
use plover_backend::pack::{self, Stock};
use plover_backend::Theory;

use crate::json::{self, Object};
use crate::store::Store;

/// The `packs/` folder: `PLOVERRS_PACKS` if set, else the first `packs`
/// folder holding a `.db` found going up from the app and from the working folder.
pub fn packs_folder() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("PLOVERRS_PACKS") {
        return Some(dir.into());
    }
    let starts = [std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)), std::env::current_dir().ok()];
    for start in starts.into_iter().flatten() {
        for dir in start.ancestors() {
            let candidate = dir.join("packs");
            if !pack::packs_in(&candidate).is_empty() {
                return Some(candidate);
            }
        }
    }
    #[cfg(target_os = "macos")]
    if let Some(contents) = std::env::current_exe().ok().and_then(|p| p.parent().and_then(Path::parent).map(Path::to_path_buf)) {
        let candidate = contents.join("Resources").join("packs");
        if !pack::packs_in(&candidate).is_empty() {
            return Some(candidate);
        }
    }
    #[cfg(target_os = "linux")]
    {
        let linux_paths = [
            std::env::var_os("APPDIR").map(|d| PathBuf::from(d).join("usr/lib/Plover-life/packs")),
            Some(PathBuf::from("/usr/lib/Plover-life/packs")),
            Some(PathBuf::from("/usr/lib/plover-life/packs")),
        ];
        for candidate in linux_paths.into_iter().flatten() {
            if !pack::packs_in(&candidate).is_empty() {
                return Some(candidate);
            }
        }
    }
    None
}

/// What the last unpack couldn't do, for `stock status` and History.
static PROBLEMS: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn problems() -> Vec<String> {
    PROBLEMS.lock().unwrap().clone()
}

/// Whether a pack file is unpacked into `dicts/`.
/// Theory packs (`plover`, `lapwing`) unpack only their default dictionary
/// list; `shared` unpacks all of its files.
fn included(pack_name: &str, file: &str) -> bool {
    match Theory::from_id(pack_name) {
        Some(theory) => theory.default_dictionaries().iter().any(|d| d.eq_ignore_ascii_case(file)),
        None => true,
    }
}

/// Removes unmodified stock files that are no longer in the pack's default
/// list (unless already in the user's stack) and forgets their manifest rows.
pub fn prune_excluded(store: &Store, dicts: &Path) {
    let overlay = store.overlay();
    if !overlay.can_write() {
        return;
    }
    for m in overlay.stock_files() {
        if m.state == "own" {
            continue;
        }
        let pack_name = pack_of(&m.dict_id);
        let Some(theory) = Theory::from_id(pack_name) else { continue };
        let file = m.dict_id.strip_prefix(&format!("{pack_name}/")).unwrap_or(&m.dict_id);
        if included(pack_name, file) {
            continue;
        }
        if store.stack(theory).iter().any(|i| i.file.eq_ignore_ascii_case(file)) {
            continue;
        }
        let target = dicts.join(&m.dict_id);
        if !target.exists() {
            let _ = overlay.forget_stock_file(&m.dict_id);
        } else if std::fs::read(&target).ok().is_some_and(|disk| pack::hash(&disk) == m.hash) {
            let _ = std::fs::remove_file(&target);
            let _ = overlay.forget_stock_file(&m.dict_id);
        }
    }
}

/// Creates an empty `user.json` (`{}`) in each theory folder whose stack
/// includes `user.json`, if the file does not exist yet. Never overwrites an
/// existing file and never records `user.json` in `stock_files`.
pub fn ensure_user_dicts(store: &Store, dicts: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    for theory in Theory::ALL {
        if !store.stack(theory).iter().any(|i| i.file.eq_ignore_ascii_case("user.json")) {
            continue;
        }
        let folder = dicts.join(theory.id());
        let path = folder.join("user.json");
        if path.exists() {
            continue;
        }
        let created = std::fs::create_dir_all(&folder)
            .and_then(|()| plover_backend::dictionary::DictionaryFile::default().save(&path));
        if let Err(e) = created {
            problems.push(format!("{}: {e}", path.display()));
        }
    }
    problems
}

/// On start, before the dictionaries load: prunes excluded leftovers and
/// [`unpack`]s with the app's folders. Needs the edit history open for saving.
pub fn on_start(store: &Store, dicts: Option<&Path>) {
    let Some(dicts) = dicts else { return };
    prune_excluded(store, dicts);
    let mut problems = packs_folder().map_or_else(Vec::new, |packs| unpack(&packs, dicts, &store.overlay()));
    problems.extend(ensure_user_dicts(store, dicts));
    for p in &problems {
        eprintln!("Stock dictionaries: {p}");
    }
    *PROBLEMS.lock().unwrap() = problems;
}

/// A stock file's `dict_id`: its path under `dicts/`.
fn dict_id(folder: &str, file: &str) -> String {
    if folder.is_empty() { file.to_owned() } else { format!("{folder}/{file}") }
}

/// Where a pack's files go: its folder under `dicts/`, `shared` at the top.
fn folder_of(pack: &str) -> &str {
    if pack == "shared" { "" } else { pack }
}

fn pack_of(dict_id: &str) -> &str {
    dict_id.split_once('/').map_or("shared", |(folder, _)| folder)
}

/// Writes through a temporary name, so a crash never leaves half a file.
fn write(path: &Path, content: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{}.unpacking", std::process::id()));
    let temp = path.with_file_name(name);
    let written = std::fs::write(&temp, content).and_then(|()| std::fs::rename(&temp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written.map_err(|e| format!("{}: {e}", path.display()))
}

/// Unpacks every pack in `packs` into `dicts`, with its patches applied.
/// Missing files are written; a file that is as the stock now is marked
/// current; a stock file on an older version gets an update offered. Returns
/// what went wrong. Does nothing when the edit history can't be saved.
pub fn unpack(packs: &Path, dicts: &Path, overlay: &Overlay) -> Vec<String> {
    let mut problems = Vec::new();
    if !overlay.can_write() {
        return problems;
    }
    for path in pack::packs_in(packs) {
        let done = Stock::open(&path).and_then(|stock| unpack_one(&stock, dicts, overlay));
        if let Err(e) = done {
            problems.push(e);
        }
    }
    problems
}

/// The files a stock has now, without reading any content.
fn names(stock: &Stock) -> Result<Vec<String>, String> {
    let mut names: Vec<String> = stock.pack.files()?.into_iter().map(|f| f.path).collect();
    for patch in &stock.patches {
        for (file, change) in &patch.files {
            match change {
                pack::FileChange::Whole(None) => names.retain(|n| n != file),
                _ if !names.contains(file) => names.push(file.clone()),
                _ => {}
            }
        }
    }
    Ok(names)
}

fn unpack_one(stock: &Stock, dicts: &Path, overlay: &Overlay) -> Result<(), String> {
    let pack_name = stock.pack.meta.theory.as_str();
    let folder = folder_of(pack_name);
    let version = stock.version();
    let manifest: HashMap<String, StockFile> = overlay.stock_files().into_iter().map(|f| (f.dict_id.clone(), f)).collect();
    let updates = overlay.stock_updates();
    // An update already offered, turned down or rolled back for this version.
    let asked = |id: &str| updates.iter().any(|u| u.dict_id == id && u.to_ver == version && u.decision != "accepted");
    let all_names = names(stock)?;
    for file in all_names.iter().filter(|f| included(pack_name, f)) {
        let id = dict_id(folder, file);
        let target = dicts.join(&id);
        let known = manifest.get(&id);
        // The normal start: one stat per file.
        if let Some(m) = known
            && target.exists()
            && (m.state == "own" || (m.version == version && m.state == "current") || asked(&id))
        {
            continue;
        }
        let content = stock.content(file)?.ok_or_else(|| format!("{id}: not in the pack"))?;
        let hash = pack::hash(&content);
        let current = |hash: &str| StockFile { dict_id: id.clone(), version: version.to_owned(), hash: hash.to_owned(), state: "current".into() };
        if !target.exists() {
            write(&target, &content)?;
            overlay.set_stock_file(&current(&hash))?;
            close_offers(overlay, &updates, &id)?;
            continue;
        }
        let disk = std::fs::read(&target).map_err(|e| format!("{}: {e}", target.display()))?;
        let disk_hash = pack::hash(&disk);
        match known {
            _ if disk_hash == hash => {
                overlay.set_stock_file(&current(&hash))?;
                close_offers(overlay, &updates, &id)?;
            }
            None => overlay.set_stock_file(&StockFile { state: "own".into(), ..current(&disk_hash) })?,
            Some(m) if m.version == version => {} // edited by hand since: the user's
            Some(m) if m.hash == hash => {
                // Upstream stock file is identical to what was unpacked; keep the user's edits and advance version silently.
                overlay.set_stock_file(&StockFile { version: version.to_owned(), state: "current".into(), ..m.clone() })?;
                close_offers(overlay, &updates, &id)?;
            }
            Some(m) => {
                let (added, changed, removed) = pack::counts(Some(&disk), Some(&content));
                offer(overlay, m, version, (added, changed, removed), disk_hash != m.hash)?;
            }
        }
    }
    // Files upstream removed: offered too, Accept deletes them.
    for m in manifest.values().filter(|m| pack_of(&m.dict_id) == pack_name && m.state != "own") {
        let file = m.dict_id.strip_prefix(&format!("{folder}/")).unwrap_or(&m.dict_id);
        if !included(pack_name, file) || all_names.iter().any(|n| n == file) || m.version == version || asked(&m.dict_id) {
            continue;
        }
        let disk = std::fs::read(dicts.join(&m.dict_id)).ok();
        let (_, _, removed) = pack::counts(disk.as_deref(), None);
        let edited = disk.as_deref().is_some_and(|d| pack::hash(d) != m.hash);
        offer(overlay, m, version, (0, 0, removed), edited)?;
    }
    Ok(())
}

fn offer(overlay: &Overlay, m: &StockFile, version: &str, (added, changed, removed): (usize, usize, usize), hand_edited: bool) -> Result<(), String> {
    overlay.add_stock_update(&StockUpdate {
        id: 0,
        dict_id: m.dict_id.clone(),
        from_ver: Some(m.version.clone()),
        to_ver: version.to_owned(),
        decision: "offered".into(),
        added: added as i64,
        changed: changed as i64,
        removed: removed as i64,
        hand_edited,
        at: 0,
    })?;
    overlay.set_stock_file(&StockFile { state: "pending".into(), ..m.clone() })
}

/// The file is as the stock is: an offer still open for it is taken.
fn close_offers(overlay: &Overlay, updates: &[StockUpdate], id: &str) -> Result<(), String> {
    for u in updates.iter().filter(|u| u.dict_id == id && u.decision == "offered") {
        overlay.set_stock_decision(u.id, "accepted")?;
    }
    Ok(())
}

fn open_pack(packs: &Path, name: &str) -> Result<Stock, String> {
    for path in pack::packs_in(packs) {
        if let Ok(stock) = Stock::open(&path)
            && stock.pack.meta.theory == name
        {
            return Ok(stock);
        }
    }
    Err(format!("There is no {name} pack in {}.", packs.display()))
}

/// The newest update of each file of `pack` still waiting: offered or rejected.
fn waiting(overlay: &Overlay, pack_name: &str, version: &str) -> Vec<StockUpdate> {
    let mut last: BTreeMap<String, StockUpdate> = BTreeMap::new();
    for u in overlay.stock_updates().into_iter().filter(|u| pack_of(&u.dict_id) == pack_name) {
        last.insert(u.dict_id.clone(), u);
    }
    last.into_values().filter(|u| u.to_ver == version && (u.decision == "offered" || u.decision == "rejected")).collect()
}

/// Accept: every file of `pack` with an update waiting gets the new stock.
/// The file as it was is kept for Roll back. Returns how many files.
pub fn accept(packs: &Path, dicts: &Path, overlay: &Overlay, pack_name: &str) -> Result<usize, String> {
    let stock = open_pack(packs, pack_name)?;
    let version = stock.version().to_owned();
    let folder = folder_of(pack_name);
    let waiting = waiting(overlay, pack_name, &version);
    if waiting.is_empty() {
        return Err(format!("No {pack_name} update is waiting."));
    }
    for u in &waiting {
        let target = dicts.join(&u.dict_id);
        let file = u.dict_id.strip_prefix(&format!("{folder}/")).unwrap_or(&u.dict_id);
        let m = overlay.stock_file(&u.dict_id).ok_or_else(|| format!("{}: not a stock file", u.dict_id))?;
        if let Ok(disk) = std::fs::read(&target) {
            overlay.put_snapshot(&u.dict_id, &m.version, &disk)?;
        }
        match stock.content(file)? {
            Some(content) => {
                write(&target, &content)?;
                overlay.set_stock_file(&StockFile { version: version.clone(), hash: pack::hash(&content), state: "current".into(), ..m })?;
            }
            None => {
                if target.exists() {
                    std::fs::remove_file(&target).map_err(|e| format!("{}: {e}", target.display()))?;
                }
                overlay.forget_stock_file(&u.dict_id)?;
            }
        }
        overlay.set_stock_decision(u.id, "accepted")?;
    }
    Ok(waiting.len())
}

/// Reject: the files stay as they are and this version isn't offered again.
pub fn reject(packs: &Path, overlay: &Overlay, pack_name: &str) -> Result<usize, String> {
    let stock = open_pack(packs, pack_name)?;
    let waiting: Vec<_> = waiting(overlay, pack_name, stock.version()).into_iter().filter(|u| u.decision == "offered").collect();
    if waiting.is_empty() {
        return Err(format!("No {pack_name} update is waiting."));
    }
    for u in &waiting {
        if let Some(m) = overlay.stock_file(&u.dict_id) {
            overlay.set_stock_file(&StockFile { state: "rejected".into(), ..m })?;
        }
        overlay.set_stock_decision(u.id, "rejected")?;
    }
    Ok(waiting.len())
}

/// Roll back: each file of `pack` whose last update was accepted goes back
/// to the copy kept then, and that version isn't offered again.
pub fn rollback(dicts: &Path, overlay: &Overlay, pack_name: &str) -> Result<usize, String> {
    let mut last: BTreeMap<String, StockUpdate> = BTreeMap::new();
    for u in overlay.stock_updates().into_iter().filter(|u| pack_of(&u.dict_id) == pack_name) {
        last.insert(u.dict_id.clone(), u);
    }
    let mut done = 0;
    for u in last.values().filter(|u| u.decision == "accepted") {
        // Only the copy this update kept: one taken in without Accept (the
        // file was already the new stock) kept none, and an older copy is
        // not what it replaced.
        let Some((version, content)) = overlay.snapshot(&u.dict_id).filter(|(v, _)| u.from_ver.as_ref() == Some(v)) else { continue };
        write(&dicts.join(&u.dict_id), &content)?;
        overlay.set_stock_file(&StockFile { dict_id: u.dict_id.clone(), version, hash: pack::hash(&content), state: "rejected".into() })?;
        overlay.set_stock_decision(u.id, "rolled_back")?;
        overlay.drop_snapshot(&u.dict_id)?;
        done += 1;
    }
    if done == 0 {
        return Err(format!("No {pack_name} update to roll back."));
    }
    Ok(done)
}

/// One update's entries: `{ file, rows: [{ key, before, after }], total }`,
/// for the History diff. Waiting: the file against the new stock. Accepted:
/// the copy kept against the file.
pub fn diff(packs: &Path, dicts: &Path, overlay: &Overlay, dict_id: &str, limit: usize) -> Result<String, String> {
    let pack_name = pack_of(dict_id);
    let stock = open_pack(packs, pack_name)?;
    let file = dict_id.strip_prefix(&format!("{}/", folder_of(pack_name))).unwrap_or(dict_id);
    let disk = std::fs::read(dicts.join(dict_id)).ok();
    let last = overlay.stock_updates().into_iter().rfind(|u| u.dict_id == dict_id).ok_or_else(|| format!("{dict_id} has no stock update."))?;
    let (old, new) = if last.decision == "accepted" { (overlay.snapshot(dict_id).map(|s| s.1), disk) } else { (disk, stock.content(file)?) };
    let rows = pack::entry_diff(old.as_deref(), new.as_deref()).unwrap_or_else(|| vec![(file.to_owned(), Some("(the file)".into()), Some("(the new file)".into()))]);
    let shown: Vec<String> = rows
        .iter()
        .take(limit)
        .map(|(k, b, a)| Object::new().str("key", k).raw("before", &opt(b.as_deref())).raw("after", &opt(a.as_deref())).build())
        .collect();
    Ok(Object::new().str("file", dict_id).num("total", rows.len()).raw("rows", &format!("[{}]", shown.join(","))).build())
}

fn opt(value: Option<&str>) -> String {
    value.map_or("null".to_owned(), json::string)
}

/// The History notices of `theory` (its own pack and `shared`): one per
/// pack and version, newest first: `[{ pack, from, to, decision, added,
/// changed, removed, handEdited, at, files: [{ file, from, decision, ... }] }]`.
/// `decision` is the one waiting if any, else the newest.
pub fn notices(overlay: &Overlay, theory: &str) -> String {
    let updates = overlay.stock_updates();
    // An offer a newer version replaced before it was decided is not shown:
    // Accept takes the newest.
    let newest: HashMap<&str, i64> = updates.iter().map(|u| (u.dict_id.as_str(), u.id)).collect();
    let superseded = |u: &StockUpdate| (u.decision == "offered" || u.decision == "rejected") && newest.get(u.dict_id.as_str()) != Some(&u.id);
    let mut groups: Vec<((String, String), Vec<StockUpdate>)> = Vec::new();
    for u in updates.iter().filter(|u| !superseded(u)).cloned().filter(|u| matches!(pack_of(&u.dict_id), p if p == theory || p == "shared")) {
        let key = (pack_of(&u.dict_id).to_owned(), u.to_ver.clone());
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, rows)) => rows.push(u),
            None => groups.push((key, vec![u])),
        }
    }
    let rows: Vec<String> = groups
        .iter()
        .rev()
        .map(|((pack_name, to), rows)| {
            let decision = ["offered", "rejected", "accepted", "rolled_back"]
                .into_iter()
                .find(|d| rows.iter().any(|u| u.decision == *d))
                .unwrap_or("offered");
            let sum = |f: fn(&StockUpdate) -> i64| rows.iter().map(f).sum::<i64>();
            let files: Vec<String> = rows
                .iter()
                .map(|u| {
                    Object::new()
                        .str("file", &u.dict_id)
                        .raw("from", &opt(u.from_ver.as_deref()))
                        .str("decision", &u.decision)
                        .num("added", u.added)
                        .num("changed", u.changed)
                        .num("removed", u.removed)
                        .bool("handEdited", u.hand_edited)
                        .build()
                })
                .collect();
            Object::new()
                .str("pack", pack_name)
                .raw("from", &opt(rows[0].from_ver.as_deref()))
                .str("to", to)
                .str("decision", decision)
                .num("added", sum(|u| u.added))
                .num("changed", sum(|u| u.changed))
                .num("removed", sum(|u| u.removed))
                .bool("handEdited", rows.iter().any(|u| u.hand_edited))
                .num("at", rows.iter().map(|u| u.at).max().unwrap_or(0))
                .raw("files", &format!("[{}]", files.join(",")))
                .build()
        })
        .collect();
    format!("[{}]", rows.join(","))
}

/// Each pack and its files: `{ packs: [{ pack, version, problem, files: [{ file,
/// version, state, handEdited, missing }] }], problems }`.
pub fn status(packs: Option<&Path>, dicts: Option<&Path>, overlay: &Overlay) -> String {
    let manifest: HashMap<String, StockFile> = overlay.stock_files().into_iter().map(|f| (f.dict_id.clone(), f)).collect();
    let mut out = Vec::new();
    for path in packs.map(pack::packs_in).unwrap_or_default() {
        let stock = match Stock::open(&path) {
            Ok(stock) => stock,
            Err(e) => {
                out.push(Object::new().str("pack", &path.display().to_string()).str("version", "").str("problem", &e).raw("files", "[]").build());
                continue;
            }
        };
        let folder = folder_of(&stock.pack.meta.theory);
        let files: Vec<String> = names(&stock)
            .unwrap_or_default()
            .into_iter()
            .filter(|file| included(&stock.pack.meta.theory, file))
            .map(|file| {
                let id = dict_id(folder, &file);
                let disk = dicts.and_then(|d| std::fs::read(d.join(&id)).ok());
                let m = manifest.get(&id);
                let edited = m.is_some_and(|m| m.state != "own" && disk.as_deref().is_some_and(|d| pack::hash(d) != m.hash));
                Object::new()
                    .str("file", &id)
                    .raw("version", &opt(m.map(|m| m.version.as_str())))
                    .str("state", m.map_or("unknown", |m| m.state.as_str()))
                    .bool("handEdited", edited)
                    .bool("missing", disk.is_none())
                    .build()
            })
            .collect();
        out.push(
            Object::new()
                .str("pack", &stock.pack.meta.theory)
                .str("version", stock.version())
                .str("problem", "")
                .raw("files", &format!("[{}]", files.join(",")))
                .build(),
        );
    }
    Object::new().raw("packs", &format!("[{}]", out.join(","))).raw("problems", &json::strings(problems())).build()
}
