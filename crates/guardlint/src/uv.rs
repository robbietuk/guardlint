//! Whether `uv run` has a guardlint to start in a project, going by its files alone.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result};
use toml::{Table, Value};

/// Whether `uv run` installs guardlint for the project around `folder`: as a dependency, in a group that is
/// installed by default, or with another package, which only `uv.lock` tells.
pub(crate) fn installs_guardlint(folder: &Path) -> Result<bool> {
    let Some(project) = read_nearest(folder, "pyproject.toml")? else {
        return Ok(false);
    };
    let is_named = |path: &[&str]| list(get(&project, path)).any(is_guardlint);
    let own_name = get(&project, &["project", "name"]);
    if own_name.is_some_and(is_guardlint)
        || is_named(&["project", "dependencies"])
        || is_named(&["tool", "uv", "dev-dependencies"])
    {
        return Ok(true);
    }
    let groups = get(&project, &["dependency-groups"]).and_then(Value::as_table);
    let mut wanted: Vec<String> = match get(&project, &["tool", "uv", "default-groups"]) {
        Some(Value::Array(names)) => names.iter().filter_map(Value::as_str).map(normal).collect(),
        Some(_) => groups
            .into_iter()
            .flatten()
            .map(|(name, _)| normal(name))
            .collect(),
        None => vec!["dev".to_string()],
    };
    // Groups can include others, which are added at the end.
    let mut next = 0;
    while let Some(name) = wanted.get(next).cloned() {
        next += 1;
        let group = groups
            .into_iter()
            .flatten()
            .find(|(key, _)| normal(key) == name);
        for entry in list(group.map(|(_, group)| group)) {
            if is_guardlint(entry) {
                return Ok(true);
            }
            let included = entry.get("include-group").and_then(Value::as_str);
            if let Some(included) = included.map(normal).filter(|name| !wanted.contains(name)) {
                wanted.push(included);
            }
        }
    }
    let lock = read_nearest(folder, "uv.lock")?;
    Ok(lock
        .is_some_and(|lock| comes_with_another(&lock, own_name.and_then(Value::as_str), &wanted)))
}

/// Whether guardlint is among the packages that the project needs, going by the lock. That also lists what only other
/// members of the workspace need, or what is only installed on request.
fn comes_with_another(lock: &Table, project: Option<&str>, groups: &[String]) -> bool {
    let mut packages: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    for package in list(lock.get("package")) {
        if let Some(name) = package.get("name").and_then(Value::as_str) {
            packages.entry(normal(name)).or_default().push(package);
        }
    }
    let in_groups = |table: Option<&'_ Value>| -> Vec<(String, Option<String>)> {
        let table = table.and_then(Value::as_table).into_iter().flatten();
        table
            .filter(|(group, _)| groups.contains(&normal(group)))
            .flat_map(|(_, needed)| needed_in(Some(needed)))
            .collect()
    };
    // At the root of a workspace that is no project itself, uv installs all members.
    let (members, mut next) = match project {
        Some(project) => (vec![normal(project)], Vec::new()),
        None => (
            list(get(lock, &["manifest", "members"]))
                .filter_map(Value::as_str)
                .map(normal)
                .collect(),
            in_groups(get(lock, &["manifest", "dependency-groups"])),
        ),
    };
    for member in members {
        for package in packages.get(&member).into_iter().flatten() {
            next.extend(in_groups(package.get("dev-dependencies")));
        }
        next.push((member, None));
    }
    // Each package once by itself, and once for each of its extras.
    let mut seen = BTreeSet::new();
    while let Some(needed) = next.pop() {
        let (name, extra) = &needed;
        if name == "guardlint" {
            return true;
        }
        if seen.contains(&needed) {
            continue;
        }
        for package in packages.get(name).into_iter().flatten() {
            next.extend(needed_in(match extra {
                Some(extra) => package
                    .get("optional-dependencies")
                    .and_then(|extras| extras.get(extra)),
                None => package.get("dependencies"),
            }));
        }
        seen.insert(needed);
    }
    false
}

/// The names in a list of dependencies in the lock, also with each extra that is wanted of them.
fn needed_in(dependencies: Option<&Value>) -> Vec<(String, Option<String>)> {
    let mut needed = Vec::new();
    for dependency in list(dependencies) {
        let Some(name) = dependency.get("name").and_then(Value::as_str) else {
            continue;
        };
        needed.push((normal(name), None));
        for extra in list(dependency.get("extra")).filter_map(Value::as_str) {
            needed.push((normal(name), Some(extra.to_string())));
        }
    }
    needed
}

fn list(value: Option<&Value>) -> impl Iterator<Item = &Value> {
    value.and_then(Value::as_array).into_iter().flatten()
}

/// Whether guardlint is in the environment that uv makes beside `pyproject.toml`.
pub(crate) fn is_in_environment(folder: &Path) -> bool {
    folder.ancestors().any(|folder| {
        let environment = folder.join(".venv");
        environment.join("bin/guardlint").is_file()
            || environment.join("Scripts/guardlint.exe").is_file()
    })
}

/// The file with this name in `folder` or the closest folder around it.
fn read_nearest(folder: &Path, name: &str) -> Result<Option<Table>> {
    let Some(path) = folder
        .ancestors()
        .map(|folder| folder.join(name))
        .find(|path| path.is_file())
    else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("could not read {}", path.display()))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let table = text
        .parse()
        .with_context(|| format!("could not read {}", path.display()))?;
    Ok(Some(table))
}

fn get<'a>(table: &'a Table, path: &[&str]) -> Option<&'a Value> {
    let (first, rest) = path.split_first()?;
    rest.iter()
        .try_fold(table.get(*first)?, |value, key| value.get(key))
}

/// Whether this is the name of guardlint, or a requirement for it such as `guardlint[x]>=0.4`.
fn is_guardlint(requirement: &Value) -> bool {
    let is_in_name = |letter: char| letter.is_ascii_alphanumeric() || "-_.".contains(letter);
    requirement.as_str().is_some_and(|requirement| {
        let name = requirement
            .trim_start()
            .split(|letter| !is_in_name(letter))
            .next();
        name.is_some_and(|name| normal(name) == "guardlint")
    })
}

/// The one spelling for all those that Python packaging takes for the same name.
fn normal(name: &str) -> String {
    let words: Vec<&str> = name
        .split(['-', '_', '.'])
        .filter(|word| !word.is_empty())
        .collect();
    words.join("-").to_ascii_lowercase()
}
