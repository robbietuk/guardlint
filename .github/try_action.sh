#!/usr/bin/env bash
# Tries .github/run_action.sh as GitHub would run it, for each event and way to set it up.
# Usage: try_action.sh X.Y.Z, a version of guardlint that is on PyPI
set -euo pipefail

here=$(realpath "$(dirname "$0")")
cd "$(mktemp -d)"
# These must not lead the action elsewhere.
export PIP_TARGET="$PWD/elsewhere" PIP_USER=1
export RUNNER_TEMP="$PWD/temp" GITHUB_ACTION_PATH="$PWD/action"
export GIT_AUTHOR_NAME=test GIT_AUTHOR_EMAIL=test@example.com
export GIT_COMMITTER_NAME=test GIT_COMMITTER_EMAIL=test@example.com
unset VIRTUAL_ENV CONDA_PREFIX
mkdir temp action
# The action has to take the version from here.
sed "s/^version = .*/version = \"$1\"/" "$here/../Cargo.toml" > action/Cargo.toml

# Usage: expect CODE TEXT [VARIABLE=VALUE...]. Runs in $project, and TEXT must be in the output.
expect() {
    local code=$1 text=$2 got=0
    shift 2
    (
        cd "$project"
        env SINCE= ENVIRONMENT= WORKING_DIRECTORY=. ARGS= PUSHED_FROM= PUSH_WAS_FORCED=false \
            QUEUED_ON= DEFAULT_BRANCH=main GITHUB_EVENT_NAME=pull_request GITHUB_BASE_REF=main \
            GITHUB_REF=refs/pull/1/merge "$@" bash "$here/run_action.sh"
    ) > output.txt 2>&1 || got=$?
    if [ "$got" != "$code" ] || ! grep --quiet --fixed-strings -e "$text" output.txt; then
        echo "::error::Expected exit code $code and '$text' with: $*"
        echo "Exit code $got, and:"
        cat output.txt
        exit 1
    fi
    echo "As expected with: $*"
}

# As actions/checkout does it: one commit, without a branch. Each gets a new folder, as $project.
checkout() {
    project=$(mktemp -d "$PWD/project.XXXXXX")
    git init --quiet "$project"
    git -C "$project" remote add origin "file://$PWD/server"
    git -C "$project" fetch --quiet --depth 1 origin "$1"
    git -C "$project" checkout --quiet --detach FETCH_HEAD
}

commit() {
    git -C server add .
    git -C server commit --quiet --message "$1"
}

git init --quiet --initial-branch main server
git -C server config uploadpack.allowAnySHA1InWant true
echo "getattr(a, 'old')" > server/old.py
commit "Start"
start=$(git -C server rev-parse HEAD)
git -C server tag v0
git -C server tag v1
git -C server switch --quiet --create change
echo "a = 1" > server/good.py
commit "Good"
good=$(git -C server rev-parse HEAD)
echo "getattr(a, 'new')" > server/new.py
commit "Bad"
bad=$(git -C server rev-parse HEAD)
git -C server switch --quiet main
echo "getattr(a, 'other')" > server/other.py
commit "Someone else's"
main=$(git -C server rev-parse HEAD)
# What GitHub checks out for a pull request.
for name in good bad; do
    git -C server switch --quiet --detach main
    git -C server merge --quiet --no-edit "${!name}"
    git -C server update-ref "refs/pull/$name/merge" HEAD
done
git -C server switch --quiet main

echo "Everything, and arguments"
checkout refs/pull/good/merge
expect 1 "file=old.py"
expect 1 "file=other.py" ARGS="  --exact-baseline
  other.py"
expect 0 "guardlint $1" ARGS="good.py"
# shellcheck disable=SC2016 # Nothing may run this.
expect 2 '$(touch' ARGS='$(touch ran) ; touch ran *'
if [ -e "$project/ran" ]; then exit 1; fi
if [ "$(git -C "$project" rev-parse --is-shallow-repository)" != true ]; then exit 1; fi

echo "A pull request"
expect 0 "" SINCE=auto
checkout refs/pull/bad/merge
expect 1 "file=new.py" SINCE=auto
if grep -e "file=old.py" -e "file=other.py" output.txt; then exit 1; fi
checkout refs/heads/change
expect 1 "file=new.py" SINCE=auto
if grep -e "file=old.py" output.txt; then exit 1; fi

echo "A push"
push=(SINCE=auto GITHUB_EVENT_NAME=push GITHUB_BASE_REF= GITHUB_REF=refs/heads/change)
none=0000000000000000000000000000000000000000
checkout "$bad"
expect 1 "file=new.py" "${push[@]}" PUSHED_FROM="$good"
checkout "$good"
expect 0 "" "${push[@]}" PUSHED_FROM="$start"
checkout "$bad"
expect 1 "file=new.py" "${push[@]}" PUSHED_FROM="$none"
if grep -e "file=old.py" output.txt; then exit 1; fi
expect 1 "file=new.py" "${push[@]}" PUSHED_FROM=1234567890123456789012345678901234567890 PUSH_WAS_FORCED=true
checkout "$main"
expect 1 "file=old.py" "${push[@]}" PUSHED_FROM="$none" GITHUB_REF=refs/heads/main
expect 1 "file=old.py" "${push[@]}" PUSHED_FROM="$none" GITHUB_REF=refs/tags/v1
expect 1 "file=old.py" "${push[@]}" PUSHED_FROM="$start" GITHUB_REF=refs/tags/v1
# A new branch without commits of its own.
expect 0 "already has this commit" "${push[@]}" PUSHED_FROM="$none"

echo "Other events, and a commit by name"
checkout refs/pull/bad/merge
# This one is not the server's, and has to stay as it is.
git -C "$project" tag v1
expect 1 "file=other.py" SINCE=v0 GITHUB_EVENT_NAME=workflow_dispatch
if [ "$(git -C "$project" rev-parse v1)" != "$(git -C "$project" rev-parse HEAD)" ]; then exit 1; fi
expect 1 "file=new.py" SINCE=auto GITHUB_EVENT_NAME=merge_group QUEUED_ON="$main"
if grep -e "file=other.py" output.txt; then exit 1; fi
expect 2 "Name a commit" SINCE=auto GITHUB_EVENT_NAME=workflow_dispatch
expect 1 "file=other.py" SINCE="$start" GITHUB_EVENT_NAME=workflow_dispatch
expect 2 "no commit" SINCE="--help"

echo "An environment that is not in .venv"
project="$PWD/with environment"
mkdir -p "$project/app"
python3 -m venv --without-pip "$project/my env"
packages=$(echo "$project/my env"/lib/python3*/site-packages)
printf 'class Client:\n    def send(self) -> None: ...\n' > "$packages/shop.py"
cat > "$project/app/guardlint.toml" <<'END'
[[ban]]
id = "no-send"
names = ["shop.Client.send"]
message = "Expected"
bad = ["import shop\nshop.Client().send()"]
END
printf 'import shop\n\n\ndef run(client: shop.Client) -> None:\n    client.send()\n' > "$project/app/a.py"
expect 0 "is not installed" WORKING_DIRECTORY=app ARGS="--select local"
expect 1 "line=5" WORKING_DIRECTORY=app ARGS="--select local" ENVIRONMENT="../my env"
expect 2 "no Python environment" WORKING_DIRECTORY=app ENVIRONMENT=missing
mkdir "$project/.venv" "$project/app/src"
expect 1 "line=5" WORKING_DIRECTORY=app ARGS="--select local" ENVIRONMENT="../my env"
mkdir "$project/app/.venv"
expect 2 "uses the .venv" WORKING_DIRECTORY=app ENVIRONMENT="../my env"
expect 2 "uses the .venv" WORKING_DIRECTORY=app/src ENVIRONMENT="../../my env"
# Settings further up, where `python` of something else does not count.
mkdir -p "$project/lib/src"
printf '[tool.guardlint]\ninclude = ["lib"]\n\n[tool.other]\npython = "3.12"\n' > "$project/pyproject.toml"
expect 2 "uses the .venv" WORKING_DIRECTORY=lib/src ENVIRONMENT="../../my env"
printf '[tool.other]\n\n[tool.guardlint]\npython = "my env"\n' > "$project/pyproject.toml"
expect 2 "have \`python\`" WORKING_DIRECTORY=lib/src ENVIRONMENT="../../my env"
