#!/usr/bin/env bash
# Tries the ways of installing and running guardlint that the tests of the code don't reach.
# Usage: try_package.sh path/to/guardlint.whl
set -euo pipefail

wheel=$(realpath "$1")
hooks=$(realpath "$(dirname "$0")/../.pre-commit-hooks.yaml")
export UV_NO_PROGRESS=1
cd "$(mktemp -d)"

echo "In an environment on top of another, as a module"
uv run --no-project --with "$wheel" python -m guardlint --version

echo "As a pre-commit hook, which has to stop a bad commit and let a good one through"
uv venv --quiet tools
uv pip install --quiet --python tools "$wheel" pre-commit
export PATH="$PWD/tools/bin:$PATH"
mkdir hook
(
    cd hook
    git init --quiet
    git config user.name test
    git config user.email test@example.com
    # The hook as this commit has it. `repo: local` takes the same settings.
    { echo "repos:"; echo "- repo: local"; echo "  hooks:"; sed "s/^/  /" "$hooks"; } > .pre-commit-config.yaml
    pre-commit install
    echo "getattr(a, 'b')" > a.py
    git add .
    if git commit --quiet --message bad > output.txt 2>&1; then
        echo "::error::The hook let a bad file through"
        exit 1
    fi
    cat output.txt
    grep --fixed-strings "attributes/no-dynamic-access" output.txt
    echo "a = 1" > a.py
    git add a.py
    git commit --quiet --message good
)

for version in 3.9 3.14; do
    echo "Rules in Python, run by Python $version"
    mkdir "rules-$version"
    (
        cd "rules-$version"
        uv venv --quiet --python "$version" .venv
        cat > guardlint.toml <<'END'
select = ["python"]
[python-plugins]
paths = ["rules.py"]
END
        cat > rules.py <<'END'
import sys

from guardlint import Use, rule


@rule(uses=["os.getenv"], help="Use the settings.", bad=["import os\nos.getenv('A')"], good=["x = 1"])
def no_getenv(use: Use):
    """Bans reading the environment."""
    yield f"found by Python {sys.version_info[0]}.{sys.version_info[1]}"
END
        printf 'import os\nos.getenv("A")\n' > a.py
        guardlint test
        if guardlint check a.py > output.txt; then
            echo "::error::The rule found nothing"
            exit 1
        fi
        grep --fixed-strings "found by Python $version" output.txt
    )
done
