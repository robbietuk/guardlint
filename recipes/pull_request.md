guardlint is a command line linter for Python, written in Rust, for guardrails that Ruff doesn't have: banned functions and classes with types resolved, patterns, and rules in Python. It is on [PyPI](https://pypi.org/project/guardlint/) as wheels.

- One build serves every version of Python, because the program doesn't link to it.
- `THIRDPARTY.yml` lacks the texts of the crates that don't include one, so the project's own complete list of licenses is packaged too.
- Built with this recipe and conda-forge's pinning on linux-64, linux-aarch64, osx-64, osx-arm64 and win-64, and cross-compiled for linux-aarch64 and osx-arm64: https://github.com/robbietuk/guardlint/actions/runs/51809561086
- The recipe was written with Claude Code. I maintain guardlint and will maintain the feedstock.

Checklist

- [x] Title of this PR is meaningful: e.g. "Adding my_nifty_package", not "updated recipe".
- [x] Recipe uses the v1 `recipe.yaml` format, or this PR explains the exceptional requirement for deprecated v0.
- [x] License file is packaged (see the [v1 example recipe](https://github.com/conda-forge/staged-recipes/blob/main/recipes/example-v1/recipe.yaml) for an example).
- [x] Source is from official source.
- [x] Package does not vendor other packages. (If a package uses the source of another package, they should be separate packages or the licenses of all packages need to be packaged).
- [x] If static libraries are linked in, the license of the static library is packaged.
- [x] Package does not ship static libraries. If static libraries are needed, [follow CFEP-18](https://github.com/conda-forge/cfep/blob/main/cfep-18.md).
- [x] Build number is 0.
- [x] A tarball (`url`) rather than a repo (e.g. `git_url`) is used in your recipe (see [here](https://conda-forge.org/docs/maintainer/adding_pkgs.html#build-from-tarballs-not-repos) for more details).
- [x] GitHub users listed in the maintainer section have posted a comment confirming they are willing to be listed there.
- [x] When in trouble, please check our [knowledge base documentation](https://conda-forge.org/docs/maintainer/knowledge_base.html) before pinging a team.
