#!/usr/bin/env bash
# What the action in action.yml does, which sets the variables in capitals. It also has to work in
# the bash 3.2 of macOS, where an empty list counts as unset.
set -euo pipefail

fail() {
    echo "::error::$1"
    exit 2
}

# A release's tag is the version in its Cargo.toml, so this needs no change for a release. On a branch
# or at any other commit, it is mostly the last release before that.
version="$(tr -d '\r' < "$GITHUB_ACTION_PATH/Cargo.toml" | sed -n 's/^version = "\(.*\)"/\1/p')"

# The project's own environment must stay as it is, and may have no pip.
tools="$RUNNER_TEMP/guardlint-$version"
if [ ! -f "$tools/installed" ]; then
    python=python3
    if ! command -v python3 > /dev/null; then python=python; fi
    # -I keeps modules in the project from taking the place of Python's own. The Python in PATH is the
    # project's and may be older than guardlint supports, but guardlint is a program that does not need it.
    "$python" -I -m venv "$tools"
    if [ -d "$tools/Scripts" ]; then bin="$tools/Scripts"; else bin="$tools/bin"; fi
    # These would put it somewhere else. The rest of pip's settings count, such as the address of an index.
    env -u PIP_TARGET -u PIP_USER -u PIP_PREFIX -u PIP_ROOT \
        "$bin/python" -I -m pip install --quiet --disable-pip-version-check --no-deps \
        --only-binary :all: --ignore-requires-python "guardlint==$version" \
        || fail "guardlint $version could not be installed from PyPI"
    echo "$bin" > "$tools/installed"
fi
guardlint="$(cat "$tools/installed")/guardlint"
"$guardlint" --version

cd -- "$WORKING_DIRECTORY" || fail "working-directory: could not go there"

if [ -n "$ENVIRONMENT" ]; then
    # guardlint says nothing about an active environment that it can't use, and finds less.
    if [ ! -e "$ENVIRONMENT/bin/python" ] && [ ! -e "$ENVIRONMENT/Scripts/python.exe" ] \
        && [ ! -e "$ENVIRONMENT/python.exe" ]; then
        fail "environment: there is no Python environment in $ENVIRONMENT"
    fi
    # guardlint takes two others first: `python` in its settings, and `.venv` next to them. As it does, this
    # looks for the nearest settings, then for the nearest pyproject.toml. It doesn't see `--config` in `args`.
    project=
    folder="$PWD"
    while true; do
        settings="$(cat "$folder/guardlint.toml" 2> /dev/null \
            || sed -n '/^\[tool\.guardlint/,$p' "$folder/pyproject.toml" 2> /dev/null || true)"
        if [ -n "$settings" ] || [ -e "$folder/guardlint.toml" ]; then
            project="$folder"
            break
        fi
        if [ -z "$project" ] && [ -f "$folder/pyproject.toml" ]; then project="$folder"; fi
        if [ "$folder" = "$(dirname "$folder")" ]; then break; fi
        folder="$(dirname "$folder")"
    done
    project="${project:-$PWD}"
    # `python` stands above the first other table, or it belongs to that one.
    if awk 'NR > 1 && /^ *\[/ { exit } /^ *python *=/ { found = 1 } END { exit !found }' <<< "$settings"; then
        fail "environment: this has no effect, because guardlint's settings in $project have \`python\`. Remove one"
    fi
    if [ -d "$project/.venv" ] && [ ! "$project/.venv" -ef "$ENVIRONMENT" ]; then
        fail "environment: this has no effect, because guardlint uses the .venv in $project. To use another, set \`python\` in its settings"
    fi
    # With -W, Git's bash on Windows gives a path that other programs understand.
    VIRTUAL_ENV="$(cd -- "$ENVIRONMENT" && { pwd -W 2> /dev/null || pwd; })"
    export VIRTUAL_ENV
fi

is_auto=
if [ "$SINCE" = auto ]; then
    is_auto=1
    case "$GITHUB_EVENT_NAME" in
        pull_request) SINCE="origin/$GITHUB_BASE_REF" ;;
        merge_group) SINCE="$QUEUED_ON" ;;
        push)
            SINCE="$PUSHED_FROM"
            # A new branch comes from nowhere, and after a forced push the old commit may be gone.
            if [ "$PUSH_WAS_FORCED" = true ] || [ -z "${PUSHED_FROM//0/}" ]; then
                SINCE="origin/$DEFAULT_BRANCH"
            fi
            # A tag is mostly on the default branch already, so nothing would be new.
            if [[ "$GITHUB_REF" = refs/tags/* ]] \
                || { [ "$GITHUB_REF" = "refs/heads/$DEFAULT_BRANCH" ] && [ "$SINCE" = "origin/$DEFAULT_BRANCH" ]; }; then
                echo "::notice::guardlint checks everything, because nothing says what this push adds"
                SINCE=
            fi
            ;;
        *) fail "since: \`auto\` does not know where a run for $GITHUB_EVENT_NAME started. Name a commit" ;;
    esac
fi

arguments=()
if [ -n "$SINCE" ]; then
    # actions/checkout gets one commit only, unless told otherwise. This also gets
    # the tags on the branches, and leaves those alone that are here already.
    if [ "$(git rev-parse --is-shallow-repository)" = true ]; then
        git fetch --quiet --unshallow origin '+refs/heads/*:refs/remotes/origin/*' \
            || fail "since: could not get the older commits. Give actions/checkout \`fetch-depth: 0\`"
    fi
    if [ -n "$is_auto" ] && git merge-base --is-ancestor HEAD "$SINCE" 2> /dev/null; then
        echo "::notice::guardlint has nothing new to check, because $SINCE already has this commit"
    fi
    arguments+=("--since=$SINCE")
fi
# This stops at the end of the text, which counts as a failure.
read -r -d '' -a more <<< "$ARGS" || true

"$guardlint" check --format github \
    ${arguments[@]+"${arguments[@]}"} ${more[@]+"${more[@]}"}
