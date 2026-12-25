# The conda-forge recipe

`guardlint/` is ready to be submitted to [conda-forge](https://conda-forge.org), so that
`conda install -c conda-forge guardlint` works (issue 142). This branch is only for that. Once conda-forge accepts
the recipe, it lives in `conda-forge/guardlint-feedstock`, and the branch can go.

## Submit it

Submitting is public and makes `robbietuk` the maintainer of the package on conda-forge.

1. [Fork conda-forge/staged-recipes](https://github.com/conda-forge/staged-recipes/fork).
2. Run this, in a Mac's terminal or in PowerShell:

   ```sh
   git clone --depth 1 --branch claude/project-thread-ejes43 https://github.com/robbietuk/guardlint guardlint-recipe
   git clone --depth 1 https://github.com/robbietuk/staged-recipes
   cd staged-recipes
   git switch -c guardlint
   cp -r ../guardlint-recipe/recipes/guardlint recipes/
   git add recipes/guardlint
   git commit -m "Add guardlint"
   git push -u origin guardlint
   ```

3. [Open the pull request](https://github.com/conda-forge/staged-recipes/compare/main...robbietuk:staged-recipes:guardlint?expand=1&title=Adding%20guardlint).
   Replace its description with [this one](https://raw.githubusercontent.com/robbietuk/guardlint/claude/project-thread-ejes43/recipes/pull_request.md).
4. When its checks pass, comment `@conda-forge-admin, please ping conda-forge/help-python-rust`. A volunteer then
   reviews it, which can take days or weeks.
5. After the merge, accept the invitation that conda-forge sends by email.

For each new version, conda-forge's bot opens a pull request in the feedstock, for the maintainer to merge.

## Try it

`.github/workflows/conda-recipe.yml` builds the recipe on every platform with conda-forge's settings, and
`try_installed.py` then uses the installed package. Cross-compiled packages are only built: they can't run there.
