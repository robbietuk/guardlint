//! Whether `uv run` has a guardlint to start in a project, going by its files alone.

use std::path::Path;

use anyhow::{Context, Result};
use toml::{Table, Value};

/// Whether `uv run` installs guardlint for the project around `folder`: as a dependency, in a group that is
/// installed by default, or with another package, which only `uv.lock` tells.
pub(crate) fn installs_guardlint(folder: &Path) -> Result<bool> {
    let Some(project) = read_nearest(folder, "pyproject.toml")? else {
        return Ok(false);
    };
    let list = |path: &[&str]| get(&project, path).and_then(Value::as_array);
    let is_named = |path: &[&str]| list(path).is_some_and(|list| list.iter().any(is_guardlint));
    let own_name = get(&project, &["project", "name"]);
    if own_name.is_some_and(is_guardlint)
        || is_named(&["project", "dependencies"])
        || is_named(&["tool", "uv", "dev-dependencies"])
    {
        return Ok(true);
    }
    let table = |path: &[&str]| get(&project, path).and_then(Value::as_table);
    let groups = table(&["dependency-groups"]);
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
        for entry in group
            .and_then(|(_, group)| group.as_array())
            .into_iter()
            .flatten()
        {
            if is_guardlint(entry) {
                return Ok(true);
            }
            let included = entry.get("include-group").and_then(Value::as_str);
            if let Some(included) = included.map(normal).filter(|name| !wanted.contains(name)) {
                wanted.push(included);
            }
        }
    }
    // The lock lists what is only installed on request too.
    let on_request = [groups, table(&["project", "optional-dependencies"])];
    let mut on_request = on_request.into_iter().flatten().flatten();
    if on_request.any(|(_, list)| {
        list.as_array()
            .is_some_and(|list| list.iter().any(is_guardlint))
    }) {
        return Ok(false);
    }
    let lock = read_nearest(folder, "uv.lock")?;
    let packages = lock
        .as_ref()
        .and_then(|lock| lock.get("package")?.as_array());
    let mut packages = packages.into_iter().flatten();
    Ok(packages.any(|package| package.get("name").is_some_and(is_guardlint)))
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
