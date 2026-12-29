# Tests that can't fail

```toml
select = ["tests"]
ignore = ["tests/no-existence-test"]
```

## What a test knows before it runs any code

A case, a setting or a program that is installed is no result, so an `if` about it decides which test this is.

```python test_known.py
import os
import shutil
import sys
from os import environ, getenv

import pytest

@pytest.mark.parametrize("case", CASES)
def test_annotated(case):
    expected: str | None = case.get("expected")
    if expected is not None:
        assert render(case) == expected

@pytest.mark.parametrize(argnames="case", argvalues=CASES)
def test_named(case):
    expected = case.get("expected")
    if expected is not None:
        assert render(case) == expected

@pytest.mark.parametrize("case", CASES)
class TestRender:
    def test_class(self, case):
        expected = case.get("expected")
        if expected is not None:
            assert render(case) == expected

    class TestInside:
        def test_inside(self, case):
            expected = case.get("expected")
            if expected is not None:
                assert render(case) == expected

class TestOther:
    def test_other(self, case):
        expected = case.get("expected")
        if expected is not None:  #! tests/no-guarded-assert
            assert render(case) == expected

def test_walrus():
    if ci := os.environ.get("CI"):
        assert render(ci) == 1

def test_walrus_result():
    if page := render("a"):  #! tests/no-guarded-assert
        assert page.size == 1

def test_imported_names():
    ci = environ.get("CI")
    if ci:
        assert render(ci) == 1
    home = getenv("HOME")
    if home:
        assert render(home) == 1
    user = environ["USER"]
    if user:
        assert render(user) == 1

def test_option(request):
    size = request.config.getoption("--size")
    if size:
        assert render(size) == 1

def test_program():
    git = shutil.which("git")
    if git:
        assert render(git) == 1

def test_encoding():
    assert sys.getdefaultencoding() in ("utf-8", "ascii")

def test_annotated_result():
    page: Page | None = render("a")
    if page is not None:  #! tests/no-guarded-assert
        assert page.size == 1
```

## Names that only look like settings

```python test_not_known.py
def test_own_environ():
    environ = make_environ("a")
    path = environ.get("PATH")
    if path:  #! tests/no-guarded-assert
        assert path.size == 1

def test_own_getenv(getenv):
    path = getenv("PATH")
    if path:  #! tests/no-guarded-assert
        assert path.size == 1

def test_own_option():
    parser = make_parser("a")
    size = parser.getoption("size")
    if size:  #! tests/no-guarded-assert
        assert size.default == 1

def test_real_option(pytestconfig):
    size = pytestconfig.getoption("--size")
    if size:
        assert render(size) == 1
```

## Asserting that something is absent, in any order

```python test_absent.py
def test_absent(folder):
    out = render(folder)
    if out.exists():
        assert [] == list(out.iterdir())
        assert 0 == len(out.name)
        assert out.read_text().count("secret") == 0
        assert out.names == frozenset()

def test_present(folder):
    out = render(folder)
    if out.exists():  #! tests/no-guarded-assert
        assert out.read_text().count("title") == 1
```

## Two conditions that cover every case together

```python test_both.py
def test_both():
    page = render("a")
    if page.is_draft:
        assert page.title == "Draft"
    if not page.is_draft:
        assert page.title == "Ready"

def test_none():
    page = render("a")
    if page.owner is not None:
        assert page.title == "Mine"
    if page.owner is None:
        assert page.title == "Free"

def test_number():
    page = render("a")
    if page.size >= 10:
        assert page.title == "Long"
    if page.size < 10:
        assert page.title == "Short"

def test_one_only_prints():
    page = render("a")
    if page.is_draft:  #! tests/no-guarded-assert
        assert page.title == "Draft"
    if not page.is_draft:
        print("no draft")

def test_one_is_deeper(verbose):
    page = render("a")
    if page.is_draft:  #! tests/no-guarded-assert
        assert page.title == "Draft"
    if verbose:
        if not page.is_draft:  #! tests/no-guarded-assert
            assert page.title == "Ready"

def test_one_only_acts():
    page = render("a")
    if page.is_draft:  #! tests/no-guarded-assert
        assert page.title == "Draft"
    if not page.is_draft:
        page.publish()

def test_set_again():
    page = render("a")
    if page.is_draft:  #! tests/no-guarded-assert
        assert page.title == "Draft"
    page = render("b")
    if not page.is_draft:  #! tests/no-guarded-assert
        assert page.title == "Ready"

def test_one_is_in_a_loop(names):
    page = render("a")
    if page.is_draft:  #! tests/no-guarded-assert
        assert page.title == "Draft"
    for name in names:
        if not page.is_draft:  #! tests/no-guarded-assert
            assert page.title == name

def test_a_loop_sets_it(names):
    page = render("a")
    if page.is_draft:  #! tests/no-guarded-assert
        assert page.title == "Draft"
    for name in names:
        page.is_draft = False
        if not page.is_draft:  #! tests/no-guarded-assert
            assert page.title == name

def test_one_is_in_a_handler():
    page = render("a")
    try:
        if page.is_draft:  #! tests/no-guarded-assert
            assert page.title == "Draft"
    except KeyError:
        if not page.is_draft:  #! tests/no-guarded-assert
            assert page.title == "Ready"

def test_both_in_a_block():
    page = render("a")
    with offline():
        if page.is_draft:
            assert page.title == "Draft"
        if not page.is_draft:
            assert page.title == "Ready"

def test_first_sets_it():
    page = render("a")
    if page.is_draft:
        assert page.title == "Draft"
        page.is_draft = False
    if not page.is_draft:
        assert page.title == "Ready"

def test_leaves_between():
    page = render("a")
    if page.is_draft:  #! tests/no-guarded-assert
        assert page.title == "Draft"
    if page.size > 10:
        return
    if not page.is_draft:  #! tests/no-guarded-assert
        assert page.title == "Ready"

def test_leaves_in_a_handler():
    page = render("a")
    if page.is_draft:  #! tests/no-guarded-assert
        assert page.title == "Draft"
    try:
        page.publish()
    except OSError:
        return
    if not page.is_draft:  #! tests/no-guarded-assert
        assert page.title == "Ready"

def test_leaves_a_loop(names):
    page = render("a")
    for name in names:
        if page.is_draft:  #! tests/no-guarded-assert
            assert page.title == "Draft"
        if name == "last":
            break
        if not page.is_draft:  #! tests/no-guarded-assert
            assert page.title == "Ready"

def test_leaves_in_else():
    page = render("a")
    if page.is_draft:
        assert page.title == "Draft"
    elif page.size > 10:
        return
    if not page.is_draft:  #! tests/no-guarded-assert
        assert page.title == "Ready"

def test_a_call_between():
    page = render("a")
    if page.is_draft:  #! tests/no-guarded-assert
        assert page.title == "Draft"
    page.publish()
    if not page.is_draft:  #! tests/no-guarded-assert
        assert page.title == "Ready"

def test_asks_anew():
    if page := render("a"):  #! tests/no-guarded-assert
        assert page.title == "Draft"
    if not (page := render("a")):  #! tests/no-guarded-assert
        assert page.title == "Ready"

def test_different():
    page = render("a")
    if page.is_draft:  #! tests/no-guarded-assert
        assert page.title == "Draft"
    if not page.is_old:  #! tests/no-guarded-assert
        assert page.title == "Ready"
```

## Skipping when an assertion fails

```python test_skip.py
import pytest

def test_speed():
    try:
        assert measure() < 1
    except AssertionError:  #! tests/no-skip-on-error "so the test does not fail when that does"
        pytest.skip("slow machine")

def test_expected_failure():
    try:
        assert measure() < 1
    except AssertionError:  #! tests/no-skip-on-error "so the test does not fail when that does"
        pytest.xfail("slow machine")

def test_reason_is_asserted():
    r = fetch("a")
    try:
        assert r.ok
    except AssertionError:
        assert "no network" in r.text
        pytest.skip("no network")

def test_other_reasons_fail():
    r = fetch("a")
    try:
        assert r.ok
    except AssertionError:
        if "closed" in r.text:
            pytest.skip("closed")
        assert r.ok

def test_other_error():
    try:
        connect()
    except AssertionError:
        pytest.skip("the driver asserts that a server runs")

def test_raised():
    try:
        connect()
    except Exception as error:  #! tests/no-skip-on-error "any error skips the test"
        raise pytest.skip.Exception("no server") from error

def test_only_one():
    try:
        connect()
    except Exception as error:
        if "refused" not in str(error):
            raise
        raise pytest.skip.Exception("no server") from error
```
