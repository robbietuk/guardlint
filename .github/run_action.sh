#!/usr/bin/env bash
# What the action in action.yml does, which sets the variables in capitals. It also has to work in
# the bash 3.2 of macOS, where an empty list counts as unset.
set -euo pipefail

fail() {
    echo "::error::$1"
    exit 2
}

# A release's tag is the version in its Cargo.toml, so this needs no change for a release. On a branch
# or at any other commit, it is the newest release from before that.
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
    if [ -d .venv ] && [ ! .venv -ef "$ENVIRONMENT" ]; then
        fail "environment: guardlint uses .venv when there is one. To use another, set \`python\` in its settings"
    fi
    # With -W, Git's bash on Windows gives a path that other programs understand.
    VIRTUAL_ENV="$(cd -- "$ENVIRONMENT" && { pwd -W 2> /dev/null || pwd; })"
    export VIRTUAL_ENV
fi

if [ "$SINCE" = auto ]; then
    case "$GITHUB_EVENT_NAME" in
        pull_request) SINCE="origin/$GITHUB_BASE_REF" ;;
        merge_group) SINCE="$QUEUED_ON" ;;
        push)
            SINCE="$PUSHED_FROM"
            # A new branch comes from nowhere, and after a forced push the old commit may be gone.
            if [ "$PUSH_WAS_FORCED" = true ] || [ -z "${PUSHED_FROM//0/}" ]; then
                SINCE="origin/$DEFAULT_BRANCH"
                if [ "$GITHUB_REF" = "refs/heads/$DEFAULT_BRANCH" ]; then
                    echo "::notice::Checking everything, because the commit before this push is not known"
                    SINCE=
                fi
            fi
            ;;
        *) fail "since: \`auto\` does not know where a run for $GITHUB_EVENT_NAME started. Name a commit" ;;
    esac
fi

arguments=()
if [ -n "$SINCE" ]; then
    # actions/checkout gets one commit only, unless told otherwise. This gets what `fetch-depth: 0` does.
    if [ "$(git rev-parse --is-shallow-repository)" = true ]; then
        git fetch --quiet --unshallow --tags origin '+refs/heads/*:refs/remotes/origin/*' \
            || fail "since: could not get the older commits. Give actions/checkout \`fetch-depth: 0\`"
    fi
    arguments+=("--since=$SINCE")
fi
# This stops at the end of the text, which counts as a failure.
read -r -d '' -a more <<< "$ARGS" || true

"$guardlint" check --format github \
    ${arguments[@]+"${arguments[@]}"} ${more[@]+"${more[@]}"}
