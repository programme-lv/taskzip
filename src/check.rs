use crate::meta::TaskMeta;
use crate::package::Package;
use crate::vocab;
use anyhow::{bail, Result};
use regex::Regex;
use sha2::Digest;
use std::collections::{BTreeMap, BTreeSet};

pub fn preflight_generate(pkg: &Package) -> Result<()> {
    check_id(&pkg.meta)?;
    check_name(&pkg.meta)?;
    check_testlib(pkg)?;
    check_testspec_manifest(pkg)?;
    if !pkg.root.join("testspec/tests.txt").is_file() {
        bail!("testspec/tests.txt missing");
    }
    if !pkg.root.join("testspec/generator.cpp").is_file() {
        bail!("testspec/generator.cpp missing");
    }
    Ok(())
}

pub fn check(pkg: &Package) -> Result<Vec<String>> {
    let mut warns = Vec::new();
    check_id(&pkg.meta)?;
    check_name(&pkg.meta)?;
    check_testlib(pkg)?;
    check_testing(pkg)?;
    let tests = test_indices(pkg)?;
    check_scoring(pkg, &tests)?;
    check_testspec_manifest(pkg)?;
    check_examples(pkg, &mut warns)?;
    check_solutions(pkg)?;
    check_attached(pkg)?;
    check_statement(pkg)?;
    check_statement_duplicates(pkg, &mut warns)?;
    check_statement_images(pkg, &mut warns)?;
    check_duplicate_images(pkg, &mut warns)?;
    check_dangling(pkg)?;
    check_origin(&pkg.meta, &mut warns)?;
    check_metadata(&pkg.meta, &mut warns)?;
    check_subtasks(&pkg.meta)?;
    Ok(warns)
}

fn visible_tests(pkg: &Package) -> Result<BTreeSet<u32>> {
    Ok(crate::score::test_subtasks(pkg)?
        .into_iter()
        .filter(|(_, subtask)| pkg.meta.subtasks[*subtask as usize - 1].vis_input)
        .map(|(id, _)| id)
        .collect())
}

fn fenced_blocks(text: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut open: Option<(char, usize, Vec<&str>)> = None;
    for line in text.lines() {
        let trimmed = line.trim_start_matches(' ');
        let indent = line.len() - trimmed.len();
        let marker = trimmed.chars().next().unwrap_or(' ');
        let count = trimmed.chars().take_while(|c| *c == marker).count();
        if let Some((ch, len, body)) = &mut open {
            if indent <= 3 && marker == *ch && count >= *len && trimmed[count..].trim().is_empty() {
                blocks.push(body.join("\n"));
                open = None;
            } else {
                body.push(line);
            }
        } else if indent <= 3
            && (marker == '`' || marker == '~')
            && count >= 3
            && (marker != '`' || !trimmed[count..].contains('`'))
        {
            open = Some((marker, count, Vec::new()));
        }
    }
    blocks
}

fn check_statement_duplicates(pkg: &Package, warns: &mut Vec<String>) -> Result<()> {
    if pkg.meta.testing.kind == "interactor" {
        return Ok(());
    }
    let visible = visible_tests(pkg)?;
    for path in pkg
        .files
        .iter()
        .filter(|p| p.starts_with("statement/") && p.ends_with(".md"))
    {
        let text = crate::package::read_text(pkg, path)?;
        let blocks = fenced_blocks(&text);
        if blocks.is_empty() {
            continue;
        }
        for id in &visible {
            let input = crate::package::read_text(pkg, &format!("tests/{id:03}i.txt"))?;
            if blocks.iter().any(|b| b == input.trim_end_matches('\n')) {
                warns.push(format!(
                    "{path}: fenced block duplicates visible test {id:03} input"
                ));
            }
        }
        warn_example_duplicates(pkg, path, &blocks, warns)?;
    }
    Ok(())
}

fn warn_example_duplicates(
    pkg: &Package,
    path: &str,
    blocks: &[String],
    warns: &mut Vec<String>,
) -> Result<()> {
    for file in pkg
        .files
        .iter()
        .filter(|p| p.starts_with("examples/") && p.ends_with("i.txt"))
    {
        let id = file
            .trim_start_matches("examples/")
            .trim_end_matches("i.txt");
        let input = crate::package::read_text(pkg, file)?;
        let output = crate::package::read_text(pkg, &format!("examples/{id}o.txt"))?;
        let (input, output) = (input.trim_end_matches('\n'), output.trim_end_matches('\n'));
        let pairs = blocks
            .windows(2)
            .filter(|pair| pair[0] == input && pair[1] == output)
            .count();
        if pairs > 0
            && ((input.contains('\n') || output.contains('\n'))
                || (pairs > 1 && input.len() + output.len() >= 16))
        {
            warns.push(format!(
                "{path}: fenced blocks duplicate example {id} input/output"
            ));
        }
    }
    Ok(())
}

fn check_id(meta: &TaskMeta) -> Result<()> {
    let re = Regex::new(r"^[a-z0-9][a-z0-9-]{0,63}$")?;
    if meta.id.len() > 64 || !re.is_match(&meta.id) {
        bail!("invalid task id {:?}", meta.id);
    }
    Ok(())
}

fn check_name(meta: &TaskMeta) -> Result<()> {
    if meta.name.is_empty() {
        bail!("[name] needs at least one language");
    }
    for k in meta.name.keys() {
        bcp47(k)?;
    }
    Ok(())
}

fn bcp47(tag: &str) -> Result<()> {
    let re = Regex::new(r"^[a-z]{2,3}(-[a-z0-9]{2,8})*$")?;
    if !re.is_match(tag) {
        bail!("invalid language tag {:?}", tag);
    }
    Ok(())
}

fn check_testing(pkg: &Package) -> Result<()> {
    let t = &pkg.meta.testing;
    match t.kind.as_str() {
        "simple" | "checker" | "interactor" => {}
        other => bail!("unknown testing.type {:?}", other),
    }
    if !(100..=15000).contains(&t.cpu_ms) {
        bail!("testing.cpu_ms out of range");
    }
    if !(40..=4096).contains(&t.mem_mib) {
        bail!("testing.mem_mib out of range");
    }
    let has_checker = pkg.files.iter().any(|p| p == "checker.cpp");
    let has_inter = pkg.files.iter().any(|p| p == "interactor.cpp");
    match t.kind.as_str() {
        "simple" if has_checker || has_inter => bail!("checker/interactor present for simple"),
        "checker" if !has_checker => bail!("checker.cpp missing"),
        "checker" if has_inter => bail!("interactor.cpp present for checker"),
        "interactor" if !has_inter => bail!("interactor.cpp missing"),
        "interactor" if has_checker => bail!("checker.cpp present for interactor"),
        _ => {}
    }
    Ok(())
}

fn check_scoring(pkg: &Package, tests: &[u32]) -> Result<()> {
    let meta = &pkg.meta;
    if meta.subtasks.is_empty() {
        if pkg.files.contains("tgroups.txt") {
            bail!("tgroups.txt needs [[subtasks]]");
        }
        return Ok(());
    }
    let needs_groups = meta.subtasks.iter().any(|st| st.groups.is_some());
    if !needs_groups && pkg.files.contains("tgroups.txt") {
        bail!("unused tgroups.txt");
    }
    let groups = if needs_groups {
        crate::score::read_tgroups(pkg)?
    } else {
        Vec::new()
    };
    let mut last_group = 0;
    let mut next = 1;
    for (i, st) in meta.subtasks.iter().enumerate() {
        let has_tests = st.tests.is_some();
        let has_groups = st.groups.is_some();
        if has_tests == has_groups {
            bail!("subtask {} needs tests or groups", i + 1);
        }
        if let Some(spec) = &st.tests {
            let pts = st
                .points
                .ok_or_else(|| anyhow::anyhow!("subtask {} points missing", i + 1))?;
            if pts == 0 {
                bail!("subtask points must be positive");
            }
            next = check_range(spec, tests, next)?;
        } else {
            if st.points.is_some() {
                bail!("subtask {} must not declare points", i + 1);
            }
            let spec = st.groups.as_ref().unwrap();
            for id in parse_range(spec)? {
                last_group = id;
                let group = groups
                    .iter()
                    .find(|g| g.id == id)
                    .ok_or_else(|| anyhow::anyhow!("missing test group {id:02}"))?;
                next = check_range(&group.tests, tests, next)?;
            }
        }
    }
    if next as usize != tests.len() + 1 {
        bail!("subtasks do not cover all tests");
    }
    if last_group != groups.len() as u32 {
        bail!("subtasks do not cover all test groups");
    }
    Ok(())
}

fn check_range(spec: &str, tests: &[u32], next: u32) -> Result<u32> {
    let ids = parse_range(spec)?;
    if ids.first() != Some(&next) {
        bail!("test range {spec} starts out of order");
    }
    for &id in &ids {
        if !tests.contains(&id) {
            bail!("test range {spec} refers to missing test {id:03}");
        }
    }
    Ok(ids.last().unwrap() + 1)
}

fn check_testspec_manifest(pkg: &Package) -> Result<()> {
    let path = pkg.root.join("testspec/tests.txt");
    if !path.is_file() {
        return Ok(());
    }
    let text = std::fs::read_to_string(&path)?;
    crate::generate::parse_manifest(&text)?;
    Ok(())
}

pub fn test_indices(pkg: &Package) -> Result<Vec<u32>> {
    check_answer_inputs(pkg)?;
    let mut ids: Vec<u32> = pkg
        .files
        .iter()
        .filter_map(|p| {
            p.strip_suffix("i.txt")
                .and_then(|s| s.strip_prefix("tests/"))
        })
        .filter_map(|s| s.parse().ok())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        bail!("no official tests");
    }
    if ids[0] != 1 {
        bail!("tests must start at 001");
    }
    for (i, &id) in ids.iter().enumerate() {
        if id != (i as u32 + 1) {
            bail!("tests not consecutive at {id:03}");
        }
        let o = format!("tests/{id:03}o.txt");
        if !pkg.files.contains(&o) {
            bail!("missing {o}");
        }
        check_test_file(pkg, &format!("tests/{id:03}i.txt"), true)?;
        check_test_file(pkg, &o, false)?;
    }
    Ok(ids)
}

fn check_answer_inputs(pkg: &Package) -> Result<()> {
    for path in &pkg.files {
        if let Some(id) = path
            .strip_prefix("tests/")
            .and_then(|p| p.strip_suffix("o.txt"))
        {
            if !pkg.files.contains(&format!("tests/{id}i.txt")) {
                bail!("answer {path} without input");
            }
        }
    }
    Ok(())
}

fn check_test_file(pkg: &Package, path: &str, input: bool) -> Result<()> {
    let text = crate::package::read_text(pkg, path)?;
    if input && text.is_empty() {
        bail!("{path} empty");
    }
    check_text(path, &text, input)
}

fn check_examples(pkg: &Package, warns: &mut Vec<String>) -> Result<()> {
    let interactive = pkg.meta.testing.kind == "interactor";
    let mut ids = Vec::new();
    for path in &pkg.files {
        if interactive {
            if let Some(s) = path
                .strip_prefix("examples/")
                .and_then(|p| p.strip_suffix(".txt"))
            {
                if s.len() == 3 && s.chars().all(|c| c.is_ascii_digit()) {
                    ids.push(s.parse::<u32>()?);
                }
            }
            if path.contains("examples/") && (path.ends_with("i.txt") || path.ends_with("o.txt")) {
                bail!("interactive package must not use {path}");
            }
        } else if let Some(s) = path
            .strip_prefix("examples/")
            .and_then(|p| p.strip_suffix("i.txt"))
        {
            if s.len() == 3 {
                ids.push(s.parse::<u32>()?);
            }
        }
    }
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        if interactive {
            warns.push("interactive task has no example traces".into());
        }
        return Ok(());
    }
    if ids[0] != 1 {
        bail!("examples must start at 001");
    }
    for (i, &id) in ids.iter().enumerate() {
        if id != (i as u32 + 1) {
            bail!("examples not consecutive at {id:03}");
        }
        if id > 20 {
            bail!("too many examples");
        }
        if interactive {
            check_trace(pkg, id)?;
        } else {
            let i = format!("examples/{id:03}i.txt");
            let o = format!("examples/{id:03}o.txt");
            let ti = crate::package::read_text(pkg, &i)?;
            let to = crate::package::read_text(pkg, &o)?;
            if ti.is_empty() || to.is_empty() {
                bail!("example {id:03} io must be non-empty");
            }
            check_text(&i, &ti, true)?;
            check_text(&o, &to, false)?;
        }
    }
    Ok(())
}

fn check_trace(pkg: &Package, id: u32) -> Result<()> {
    let path = format!("examples/{id:03}.txt");
    let text = crate::package::read_text(pkg, &path)?;
    check_text(&path, &text, false)?;
    if text.len() > 64 * 1024 {
        bail!("example trace {id:03} exceeds 64 KiB");
    }
    if !text.split('\n').any(|line| line == "---") {
        bail!("example trace {id:03} needs standalone --- delimiter");
    }
    Ok(())
}

fn check_solutions(pkg: &Package) -> Result<()> {
    let listed: BTreeSet<_> = pkg.meta.solutions.iter().map(|s| s.fname.clone()).collect();
    for s in &pkg.meta.solutions {
        let path = format!("solutions/{}", s.fname);
        if !pkg.files.contains(&path) {
            bail!("missing {path}");
        }
        if let Some(score) = s.score {
            if score > crate::score::task_total_pkg(pkg)? + 0.001 {
                bail!("solution {} score out of range", s.fname);
            }
        }
        for st in &s.subtasks {
            if *st as usize > pkg.meta.subtasks.len() || *st == 0 {
                bail!("solution {} subtask {st} invalid", s.fname);
            }
        }
    }
    for path in pkg.files.iter().filter(|p| p.starts_with("solutions/")) {
        let fname = path.strip_prefix("solutions/").unwrap();
        if !listed.contains(fname) {
            bail!("unlisted {path}");
        }
    }
    Ok(())
}

fn check_attached(pkg: &Package) -> Result<()> {
    for a in &pkg.meta.attached {
        if !a.path.starts_with("attached/") {
            bail!("attached path {:?} not under attached/", a.path);
        }
        if !pkg.files.contains(&a.path) {
            bail!("missing {}", a.path);
        }
    }
    for path in pkg.files.iter().filter(|p| p.starts_with("attached/")) {
        if !pkg.meta.attached.iter().any(|a| a.path == *path) {
            bail!("unlisted {path}");
        }
    }
    Ok(())
}

fn check_statement(pkg: &Package) -> Result<()> {
    let mds: Vec<_> = pkg
        .files
        .iter()
        .filter(|p| p.starts_with("statement/") && p.ends_with(".md"))
        .collect();
    if mds.is_empty() {
        bail!("statement/*.md missing");
    }
    for path in &mds {
        let tag = path
            .strip_prefix("statement/")
            .unwrap()
            .strip_suffix(".md")
            .unwrap();
        bcp47(tag)?;
    }
    let allowed = ["png", "jpg", "jpeg", "webp", "svg"];
    for path in pkg.files.iter().filter(|p| p.starts_with("statement/")) {
        if path.ends_with(".md") {
            continue;
        }
        let ext = path.rsplit('.').next().unwrap_or("");
        if !allowed.contains(&ext) {
            bail!("unsupported statement file {path}");
        }
        if ext == "svg" {
            let text = crate::package::read_text(pkg, path)?;
            if text.contains("<script") || text.contains("foreignObject") {
                bail!("unsanitized svg {path}");
            }
        }
    }
    Ok(())
}

fn check_statement_images(pkg: &Package, warns: &mut Vec<String>) -> Result<()> {
    let re = Regex::new(r#"!\[[^\]]*\]\(\s*<?([^)\s>]+)>?(?:\s+"[^"]*")?\s*\)(?:\{([^}]*)\})?"#)?;
    for path in pkg
        .files
        .iter()
        .filter(|p| p.starts_with("statement/") && p.ends_with(".md"))
    {
        let text = crate::package::read_text(pkg, path)?;
        for caps in re.captures_iter(&text) {
            let target = caps[1].trim();
            if target.starts_with("http://")
                || target.starts_with("https://")
                || target.starts_with("data:")
                || target.starts_with('#')
            {
                continue;
            }
            let rel = target.trim_start_matches("./");
            let file = if rel.starts_with("statement/") {
                rel.to_string()
            } else {
                format!("statement/{rel}")
            };
            if !pkg.files.contains(&file) {
                bail!("{path}: missing image {target}");
            }
            if let Some(attrs) = caps.get(2) {
                if let Some(width) = attr_value(attrs.as_str(), "width") {
                    if !width.ends_with("em") {
                        warns.push(format!("{path}: image width {width} is not in em"));
                    }
                }
            }
        }
    }
    Ok(())
}

fn attr_value(attrs: &str, name: &str) -> Option<String> {
    attrs.split(',').find_map(|item| {
        let (key, value) = item.split_once('=')?;
        (key.trim() == name).then(|| value.trim().to_string())
    })
}

fn check_duplicate_images(pkg: &Package, warns: &mut Vec<String>) -> Result<()> {
    let mut by_hash: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for path in pkg
        .files
        .iter()
        .filter(|p| p.starts_with("statement/") && !p.ends_with(".md"))
    {
        let data = crate::package::read_file(pkg, path)?;
        let hash = format!("{:x}", sha2::Sha256::digest(data));
        by_hash.entry(hash).or_default().push(path.clone());
    }
    for paths in by_hash.values().filter(|paths| paths.len() > 1) {
        warns.push(format!(
            "statement images share identical content: {}",
            paths.join(", ")
        ));
    }
    Ok(())
}

fn check_dangling(pkg: &Package) -> Result<()> {
    let known = known_paths(pkg);
    for path in &pkg.files {
        if !known.contains(path) && !is_allowed_extra(path) {
            bail!("unrecognized path {path}");
        }
    }
    Ok(())
}

fn check_testlib(pkg: &Package) -> Result<()> {
    if pkg
        .files
        .iter()
        .any(|p| !p.starts_with("archive/") && p.rsplit('/').next() == Some("testlib.h"))
    {
        bail!("testlib.h outside archive/");
    }
    Ok(())
}

fn known_paths(pkg: &Package) -> BTreeSet<String> {
    let mut s = BTreeSet::new();
    s.insert("task.toml".into());
    if pkg.files.contains("readme.md") {
        s.insert("readme.md".into());
    }
    for p in &pkg.files {
        if p.starts_with("tests/")
            || p.starts_with("examples/")
            || p.starts_with("statement/")
            || p.starts_with("solutions/")
            || p.starts_with("attached/")
            || p.starts_with("archive/")
            || p.starts_with("testspec/")
            || p == "checker.cpp"
            || p == "interactor.cpp"
            || p == "tgroups.txt"
        {
            s.insert(p.clone());
        }
    }
    s
}

fn is_allowed_extra(path: &str) -> bool {
    path.starts_with("testspec/") || path.starts_with("archive/") || path.starts_with(".taskzip/")
}

fn check_origin(meta: &TaskMeta, warns: &mut Vec<String>) -> Result<()> {
    let Some(o) = &meta.origin else {
        return Ok(());
    };
    if let Some(lang) = &o.lang {
        bcp47(lang)?;
    }
    check_divisions(&o.divisions)?;
    if o.stage.is_some() && o.olymp.is_none() {
        warns.push("origin.stage without origin.olymp".into());
    }
    if o.olymp.is_none() && o.org.is_none() && o.authors.is_empty() {
        warns.push("origin traceability weak".into());
    }
    if let (Some(c), Some(s)) = (o.contestants, o.solvers) {
        if s > c {
            bail!("origin.solvers > origin.contestants");
        }
    }
    Ok(())
}

fn check_divisions(divisions: &[String]) -> Result<()> {
    let slug = Regex::new(r"^[a-z0-9]+(-[a-z0-9]+)*$")?;
    let mut seen = BTreeSet::new();
    for division in divisions {
        if !slug.is_match(division) || !seen.insert(division) {
            bail!("invalid origin.divisions slug {:?}", division);
        }
    }
    Ok(())
}

fn check_metadata(meta: &TaskMeta, warns: &mut Vec<String>) -> Result<()> {
    let Some(m) = &meta.metadata else {
        return Ok(());
    };
    if m.difficulty.is_none() {
        bail!("[metadata] needs difficulty");
    }
    if let Some(d) = m.difficulty {
        if !(1..=5).contains(&d) {
            bail!("metadata.difficulty out of range");
        }
    }
    for t in &m.topics {
        if !vocab::TOPICS.contains(&t.as_str()) {
            warns.push(format!("invalid metadata.topics slug {:?}", t));
        }
    }
    for t in &m.techniques {
        if !vocab::TECHNIQUES.contains(&t.as_str()) {
            warns.push(format!("invalid metadata.techniques slug {:?}", t));
        }
    }
    for t in &m.data_structures {
        if !vocab::DATA_STRUCTURES.contains(&t.as_str()) {
            warns.push(format!("invalid metadata.data_structures slug {:?}", t));
        }
    }
    Ok(())
}

fn check_subtasks(meta: &TaskMeta) -> Result<()> {
    for st in &meta.subtasks {
        if let Some(d) = &st.description {
            for k in d.keys() {
                bcp47(k)?;
            }
        }
    }
    Ok(())
}

pub fn check_text(path: &str, text: &str, _input: bool) -> Result<()> {
    if text.contains('\r') {
        bail!("{path} must use LF");
    }
    for ch in text.chars() {
        if ch.is_control() && ch != '\n' && ch != '\t' {
            bail!("{path} control character");
        }
    }
    Ok(())
}

pub fn parse_range(spec: &str) -> Result<Vec<u32>> {
    let (a, b) = spec
        .split_once('-')
        .ok_or_else(|| anyhow::anyhow!("bad range {spec}"))?;
    let a: u32 = a.parse()?;
    let b: u32 = b.parse()?;
    if a > b {
        bail!("bad range {spec}");
    }
    Ok((a..=b).collect())
}
