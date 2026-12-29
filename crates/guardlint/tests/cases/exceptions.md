# Errors that are caught and hidden

```toml
select = ["exceptions/no-swallowed-errors", "exceptions/no-silent-fallback", "exceptions/no-error-hiding-helper"]
```

## A package that may be missing

Optional imports are the most common fallback in libraries.

```python
try:
    import lzma
except ImportError:  #! exceptions/no-silent-fallback "`ImportError` may be replaced by a fallback"
    lzma = None

try:
    from fastyaml import load
except ImportError:  #! exceptions/no-silent-fallback
    from slowyaml import load

try:
    import colours
except ImportError:  #! exceptions/no-silent-fallback
    def paint(text: str) -> str:
        raise RuntimeError("install colours")

try:
    import plots
except ImportError as error:
    raise SystemExit("install plots") from error
```

## A file that is deleted if it is there

`missing_ok=True` is the better way. A handler for a missing file that lets other errors out is still a handler that does nothing.

```python
import contextlib
import os
from contextlib import suppress as quiet

def clean(path: str) -> None:
    try:
        os.remove(path)
    except FileNotFoundError:  #! exceptions/no-swallowed-errors "`FileNotFoundError` is caught and ignored"
        pass
    with contextlib.suppress(FileNotFoundError):  #! exceptions/no-swallowed-errors
        os.remove(path)
    with quiet(FileNotFoundError), open(path) as file:  #! exceptions/no-swallowed-errors
        file.read()
```

## A docstring that promises an error of the project

The errors are compared by type, so it does not matter which name the docstring or the handler uses.

```toml
select = ["exceptions/no-broken-promise"]
```

```python shop/errors.py
class ShopError(Exception): ...
class SoldOut(ShopError): ...
```

```python shop/names.py
from shop.errors import SoldOut as OutOfStock
Legacy = OutOfStock
```

```python shop/orders.py
from shop import errors, names
from shop.errors import ShopError

EXPECTED = (KeyError, errors.SoldOut)

def order(item):
    """Order an item.

    Raises:
        errors.SoldOut: If there is none left.
    """
    try:
        return reserve(item)
    except ShopError:  #! exceptions/no-broken-promise "`ShopError` is caught and not raised again, but the docstring of `order` promises `errors.SoldOut`"
        return None

def order_two(item):
    """Order two.

    :raises ~shop.errors.SoldOut: If there are not two left.
    """
    try:
        return reserve(item, 2)
    except names.Legacy:  #! exceptions/no-broken-promise
        return None

def order_expected(item):
    """Order an item.

    Raises
    ------
    `ShopError`
        If there is none left.
    """
    try:
        return reserve(item)
    except EXPECTED:  #! exceptions/no-broken-promise
        return None

def order_or_none(item):
    """Order an item.

    Raises:
        errors.SoldOut: If there is none left.
    """
    try:
        return reserve(item)
    except (KeyError, OSError):
        return None
```

## A promise that another class of the same name does not break

```toml
select = ["exceptions/no-broken-promise"]
```

```python
import queue

class Empty(Exception): ...

def ask(question):
    """Ask.

    Raises:
        Empty: If nobody answers.
        IOError: If the line is dead.
        gone.Missing: If there is no such line.
    """
    try:
        return call(question)
    except queue.Empty:
        return None

def ask_again(question):
    """Ask.

    Raises:
        Empty: If nobody answers.
        IOError: If the line is dead.
        gone.Missing: If there is no such line.
    """
    try:
        return call(question)
    except Empty:  #! exceptions/no-broken-promise "promises `Empty`"
        return None
    except OSError:  #! exceptions/no-broken-promise "promises `IOError`"
        return None
    except lines.Missing:  #! exceptions/no-broken-promise "promises `gone.Missing`"
        return None
```

## Words in a docstring that are no promise

```toml
select = ["exceptions/no-broken-promise"]
```

```python
def is_number(text):
    """Whether int() would take it. For other text, int() raises ValueError.

    It does not raise ValueError itself, and must not raise TypeError.

    Raises:
        Nothing: ever.
        If the text is a KeyError: also nothing.

    Note:
        ValueError: what int() raises.
    """
    try:
        int(text)
    except (ValueError, TypeError, KeyError):
        return False
    return True

def outer(text):
    """Make a reader.

    Raises:
        ValueError: If the text is empty.
    """
    if not text:
        raise ValueError(text)
    def read():
        try:
            return int(text)
        except ValueError:
            return 0
    return read

def all_but_one(text):
    """Find. Any error except ValueError must propagate."""
    try:
        return find(text)
    except (KeyError, ValueError):
        return None

def all_but_an_example(text):
    """Find. Any error except e.g. ValueError must propagate."""
    try:
        return find(text)
    except (KeyError, ValueError):
        return None

def all_the_others(text):
    """Find. ValueError returns None, everything else must propagate."""
    try:
        return find(text)
    except (KeyError, ValueError):
        return None

def all_but_others(text):
    """Find. Any error except KeyError and other errors such as ValueError must propagate."""
    try:
        return find(text)
    except (KeyError, ValueError):
        return None

def quit_on_error(text):
    """Read.

    Raises:
        ValueError: If the text is no number.
    """
    import sys
    try:
        return int(text)
    except ValueError:
        sys.exit("no number")
```

## A promised error that is raised later

```toml
select = ["exceptions/no-broken-promise"]
```

```python
def read_all(texts):
    """Read.

    Raises:
        ValueError: If a text is no number.
    """
    errors = []
    for text in texts:
        try:
            use(int(text))
        except ValueError as error:
            errors.append(error)
    if errors:
        raise ValueError(errors)

def read_by_name(texts):
    """Read.

    Raises:
        ValueError: If a text is no number.
    """
    errors = {}
    for text in texts:
        try:
            use(int(text))
        except ValueError as error:
            errors[text] = error
    if errors:
        raise ValueError("some are no numbers")

def read_first(text):
    """Read.

    Raises:
        ValueError: If a text is no number.
    """
    number = None
    try:
        number = int(text)
    except ValueError:
        pass
    if number is None:
        raise ValueError(text)
    return number

def read_positive(text):
    """Read.

    Raises:
        ValueError: If a text is no number.
    """
    number: int | None = None
    try:
        number = int(text)
    except ValueError:
        pass
    if number is None:
        raise ValueError(text)
    if number < 0:
        raise ValueError("negative")
    return number

def read_with_a_flag(text):
    """Read.

    Raises:
        ValueError: If a text is no number.
    """
    try:
        number = int(text)
        failed = False
    except ValueError:
        failed: bool = True
    log(text)
    if failed:
        raise ValueError(text)
    return number

def read_kind(kind, text):
    """Read.

    Raises:
        ValueError: If a text is no number.
    """
    if kind == "int":
        try:
            number = int(text)
        except ValueError:  #! exceptions/no-broken-promise
            number = 0
        return number
    raise ValueError(kind)

def load_patiently(url):
    """Load.

    Raises:
        ConnectionError: If no attempt worked.
    """
    for attempt in range(3):
        try:
            return load(url)
        except ConnectionError:
            log.warning("attempt %s failed", attempt)
            time.sleep(1)
    raise ConnectionError(url)

def load_from_any(mirrors):
    """Load.

    Raises:
        ConnectionError: If no attempt worked.
    """
    for mirror in mirrors:
        try:
            page = load(mirror)
        except ConnectionError:  #! exceptions/no-broken-promise
            log.warning("%s failed", mirror)
            page = ""
        if not page.startswith("moved"):
            return page
    raise ConnectionError(mirrors)

def load_once(url):
    """Load.

    Raises:
        ConnectionError: If no attempt worked.
    """
    for attempt in range(3):
        try:
            return load(url)
        except ConnectionError:  #! exceptions/no-broken-promise
            log.warning("attempt %s failed", attempt)
            return None
    raise ConnectionError(url)

def load_with_backoff(url, tries):
    """Load.

    Raises:
        ConnectionError: If no attempt worked.
    """
    delay = 1
    for attempt in range(tries):
        try:
            return load(url, timeout=delay)
        except ConnectionError:
            delay *= 2
            wait = 2**attempt
            time.sleep(wait)
    raise ConnectionError(url)

def load_while(url, tries):
    """Load.

    Raises:
        ConnectionError: If no attempt worked.
    """
    while tries > 0:
        try:
            return load(url)
        except ConnectionError:
            tries -= 1
    raise ConnectionError(url)

def load_under_lock(url, lock):
    """Load.

    Raises:
        ConnectionError: If no attempt worked.
    """
    with lock:
        for wait in (1, 2):
            try:
                return load(url)
            except ConnectionError:
                time.sleep(wait)
        raise ConnectionError(url)

def load_or_explain(url):
    """Load.

    Raises:
        ConnectionError: If no attempt worked.
    """
    try:
        return load(url)
    except ConnectionError:
        log.warning("no answer")
    if url.startswith("http:"):
        raise ConnectionError("try https")
    else:
        raise ConnectionError(url)

def load_all(urls):
    """Load.

    Raises:
        ConnectionError: If no attempt worked.
    """
    failed = []
    for url in urls:
        try:
            use(load(url))
        except ConnectionError:
            failed.append(url)
    if failed:
        raise ConnectionError(failed)

def load_some(urls):
    """Load.

    Raises:
        ConnectionError: If no attempt worked.
    """
    pages = []
    for url in urls:
        try:
            pages.append(load(url))
        except ConnectionError:  #! exceptions/no-broken-promise
            pages.append("")
    if not pages:
        raise ConnectionError(urls)
    return pages

def load_in_one_branch(url):
    """Load.

    Raises:
        ConnectionError: If no attempt worked.
    """
    if url:
        try:
            return load(url)
        except ConnectionError:  #! exceptions/no-broken-promise
            log.warning("no answer")
    else:
        raise ConnectionError(url)

def read_stubborn(source):
    """Read.

    Raises:
        ValueError: If a text is no number.
    """
    failures = 0
    while True:
        if failures > 3:
            raise ValueError(source)
        try:
            return int(source.read())
        except ValueError:
            failures += 1

def read_and_forget(texts):
    """Read.

    Raises:
        ValueError: If a text is no number.
    """
    errors = []
    for text in texts:
        try:
            use(int(text))
        except ValueError as error:  #! exceptions/no-broken-promise
            errors.append(error)
    return errors

def read_or_zero(text):
    """Read.

    Raises:
        ValueError: If a text is no number.
    """
    number = 0
    try:
        number = int(text)
    except ValueError:  #! exceptions/no-broken-promise
        pass
    if number is None:
        raise ValueError(text)
    return number

def read_every(items):
    """Read.

    Raises:
        ValueError: If a text is no number.
    """
    for item in items:
        try:
            use(int(item))
            if item.last:
                return
        except ValueError:  #! exceptions/no-broken-promise
            continue
    if not items:
        raise ValueError(items)
```

## Trying again until the promised error is raised

```toml
select = ["exceptions/no-broken-promise"]
```

```python
import asyncio
import time
from typing import NoReturn

def give_up(url) -> NoReturn:
    raise ConnectionError(url)

def for_else(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for i in range(3):
        try:
            return load(url)
        except ConnectionError:
            pass
    else:
        raise ConnectionError(url)

def while_else_backoff(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    delay = 1
    while delay < 60:
        try:
            return load(url)
        except ConnectionError:
            time.sleep(delay)
            delay *= 2
    else:
        raise ConnectionError(url)

def for_try_else_break(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for mirror in url:
        try:
            page = load(mirror)
        except ConnectionError:
            continue
        else:
            break
    else:
        raise ConnectionError(url)
    return page

def break_if_page(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for mirror in url:
        try:
            page = load(mirror)
        except ConnectionError:
            page = None
        if page is not None:
            break
    else:
        raise ConnectionError(url)
    return page

def continue_then_break(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for mirror in url:
        try:
            page = load(mirror)
        except ConnectionError:
            time.sleep(1)
            continue
        if page.ok:
            break
    else:
        raise ConnectionError(url)
    return page

def gives_up_quietly(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    page = None
    for mirror in url:
        if mirror.is_far:
            break
        try:
            return load(mirror)
        except ConnectionError:  #! exceptions/no-broken-promise
            pass
    else:
        raise ConnectionError(url)

def breaks_in_handler(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for mirror in url:
        try:
            return load(mirror)
        except ConnectionError:  #! exceptions/no-broken-promise
            break
    else:
        raise ConnectionError(url)

def break_with_made_up(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for mirror in url:
        try:
            page = load(mirror)
        except ConnectionError:  #! exceptions/no-broken-promise
            page = "empty"
        if page:
            break
    else:
        raise ConnectionError(url)
    return page

def response_none(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for i in range(3):
        try:
            response = load(url)
        except ConnectionError:
            response = None
        if response:
            return response.json()
    raise ConnectionError(url)

def response_and_ok(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for i in range(3):
        try:
            response = load(url)
        except ConnectionError:
            response = None
        if response and response.ok:
            return response.json()
        time.sleep(i)
    raise ConnectionError(url)

def response_none_continue(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for i in range(3):
        try:
            response = load(url)
        except ConnectionError:
            response = None
        if response is None:
            time.sleep(i)
            continue
        return response
    raise ConnectionError(url)

def response_not(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for i in range(3):
        try:
            response = load(url)
        except ConnectionError:
            response = None
        if not response:
            time.sleep(i)
        else:
            return response
    raise ConnectionError(url)

def response_returned(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for i in range(3):
        try:
            response = load(url)
        except ConnectionError:  #! exceptions/no-broken-promise
            response = None
        if response is None or response.ok:
            return response
    raise ConnectionError(url)

def flag_loop(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    done = False
    tries = 0
    while not done and tries < 3:
        try:
            page = load(url)
            done = True
        except ConnectionError:
            tries += 1
    if not done:
        raise ConnectionError(url)
    return page

def group(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    errors = []
    for mirror in url:
        try:
            return load(mirror)
        except ConnectionError as error:
            errors.append(error)
    raise ExceptionGroup("all failed", errors)

def errors_as_text(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    errors = []
    for mirror in url:
        try:
            return load(mirror)
        except ConnectionError as error:
            errors.append(f"{mirror}: {error}")
    raise ConnectionError("; ".join(errors))

def limit_after(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    tries = 0
    while True:
        try:
            return load(url)
        except ConnectionError:
            tries += 1
        if tries >= 3:
            raise ConnectionError(url)

def limit_by_time_inside(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    start = time.monotonic()
    while True:
        try:
            return load(url)
        except ConnectionError:  #! exceptions/no-broken-promise
            time.sleep(1)
        if time.monotonic() > start + 60:
            raise ConnectionError(url)

def nested_else(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for mirror in url:
        for i in range(3):
            try:
                use(load(mirror))
                break
            except ConnectionError:
                continue
        else:
            raise ConnectionError(mirror)

def cleanup_around(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    session = open_session()
    try:
        for i in range(3):
            try:
                return session.load(url)
            except ConnectionError:
                time.sleep(i)
        raise ConnectionError(url)
    finally:
        session.close()

def never(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for i in range(3):
        try:
            return load(url)
        except ConnectionError:
            time.sleep(i)
    give_up(url)

async def async_for_else(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    async for mirror in url:
        try:
            async with open_session() as session:
                return await session.load(mirror)
        except ConnectionError:
            await asyncio.sleep(1)
    else:
        raise ConnectionError(url)

def failed_dict_true(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    failed = {}
    for mirror in url:
        try:
            use(load(mirror))
        except ConnectionError:
            failed[mirror] = "no answer"
    if failed:
        raise ConnectionError(failed)

def failed_len(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    failed = []
    for mirror in url:
        try:
            use(load(mirror))
        except ConnectionError:
            failed.append(mirror)
    if len(failed) == len(url):
        raise ConnectionError(failed)

def length_zero(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    pages = []
    for mirror in url:
        try:
            pages.append(load(mirror))
        except ConnectionError:  #! exceptions/no-broken-promise
            pages.append("")
    if len(pages) == 0:
        raise ConnectionError(url)
    return pages

def success_in_else(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for i in range(3):
        try:
            page = load(url)
        except ConnectionError:
            page = None
        else:
            return page
    raise ConnectionError(url)

def two_sources(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    try:
        return CACHE[url]
    except ConnectionError:
        pass
    for mirror in url:
        try:
            page = load(mirror)
            break
        except ConnectionError:
            continue
    else:
        raise ConnectionError(url)
    return page

def return_in_round(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for mirror in url:
        try:
            page = load(mirror)
        except ConnectionError:  #! exceptions/no-broken-promise
            page = ""
        if mirror.is_last:
            return page
    else:
        raise ConnectionError(url)

def reconnect(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for i in range(3):
        try:
            return url.load()
        except ConnectionError:
            url = reconnect(url)
    raise ConnectionError(url)

def finally_in_loop(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for i in range(3):
        try:
            return load(url)
        except ConnectionError:
            log.warning(i)
        finally:
            url.close()
    raise ConnectionError(url)

def if_else_returns(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    try:
        page = load(url)
    except ConnectionError:
        page = None
    if page:
        return page
    else:
        raise ConnectionError(url)

def not_page_raises(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    try:
        page = load(url)
    except ConnectionError:
        page = ""
    if not page:
        raise ConnectionError(url)
    return page

def stale_cache(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    try:
        return load(url)
    except ConnectionError:
        log.warning(url)
    stale = CACHE.get(url)
    if stale is not None:
        return stale
    raise ConnectionError(url)

def by_kind(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    match url.scheme:
        case "http":
            for i in range(3):
                try:
                    return load(url)
                except ConnectionError:
                    time.sleep(i)
            raise ConnectionError(url)
        case _:
            return load(url)
```

## Promised errors that are reported although they get out

These are known gaps.

```toml
select = ["exceptions/no-broken-promise"]
```

```python
def two_places(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    try:
        return load(url)
    except ConnectionError:  #! exceptions/no-broken-promise
        pass
    return load(url + "/mirror")

def assert_after(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    page = None
    try:
        page = load(url)
    except ConnectionError:  #! exceptions/no-broken-promise
        log.warning(url)
    assert page is not None
    return page

def status(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    status = "new"
    try:
        page = load(url)
        status = "ok"
    except ConnectionError:  #! exceptions/no-broken-promise
        status = "failed"
    if status == "failed":
        raise ConnectionError(url)
    return page

def cached_first(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    page = CACHE.get(url)
    if page is None:
        try:
            page = load(url)
        except ConnectionError:  #! exceptions/no-broken-promise
            log.warning(url)
    if page is None:
        raise ConnectionError(url)
    return page

def failures_assigned(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    failures = 0
    for mirror in url:
        try:
            use(load(mirror))
        except ConnectionError:  #! exceptions/no-broken-promise
            failures = failures + 1
    if failures:
        raise ConnectionError(url)
```

## Other ways to hide a promised error

`suppress` is a handler with nothing in it, and an exit without an error tells nobody.

```toml
select = ["exceptions/no-broken-promise"]
```

```python
import contextlib
import sys
from contextlib import suppress as quiet

def read(text):
    """Read.

    Raises:
        ValueError: If a text is no number.
    """
    with contextlib.suppress(ValueError):  #! exceptions/no-broken-promise "`ValueError` is caught and not raised again"
        return int(text)

def read_quietly(text, lock):
    """Read.

    Raises:
        ValueError: If a text is no number.
    """
    with lock, quiet(KeyError, Exception):  #! exceptions/no-broken-promise "`KeyError, Exception` is caught"
        return int(text)

def read_strictly(text):
    """Read.

    Raises:
        ValueError: If a text is no number.
    """
    with contextlib.suppress(OSError):
        return int(text)
    with contextlib.suppress(ValueError):
        return int(text, 16)
    raise ValueError(text)

def main(text):
    """Read.

    Raises:
        ValueError: If a text is no number.
    """
    try:
        return int(text)
    except ValueError:  #! exceptions/no-broken-promise
        sys.exit(0)

def main_too(text):
    """Read.

    Raises:
        ValueError: If a text is no number.
    """
    try:
        return int(text)
    except ValueError:  #! exceptions/no-broken-promise
        raise SystemExit

def main_loud(text):
    """Read.

    Raises:
        ValueError: If a text is no number.
    """
    try:
        return int(text)
    except ValueError:
        sys.exit(2)
```

## A promise on one line

```toml
select = ["exceptions/no-broken-promise"]
```

```python
def one(text):
    """Read.

    Raises: ValueError if it is no number.
    """
    try:
        return int(text)
    except ValueError:  #! exceptions/no-broken-promise
        return 0

def two(text):
    """Read.

    Raises:
        ValueError if it is no number.
    """
    try:
        return int(text)
    except ValueError:  #! exceptions/no-broken-promise
        return 0

def three(text):
    """Read.

    :raises: ValueError: It is no number.
    """
    try:
        return int(text)
    except ValueError:  #! exceptions/no-broken-promise
        return 0

def capital(text):
    """Read. Must raise ValueError if it is no number."""
    try:
        return int(text)
    except ValueError:  #! exceptions/no-broken-promise
        return 0

def four(text):
    """Read.

    Raises: nothing. ValueError is handled.
    """
    try:
        return int(text)
    except ValueError:
        return 0

def find_either(text):
    """Find. KeyError and ValueError must propagate."""
    try:
        return find(text)
    except (KeyError, ValueError):  #! exceptions/no-broken-promise "promises `KeyError` and `ValueError`"
        return None

def find_other(text):
    """Find. OSError returns None; any other error (for example ValueError for a bad text) must propagate."""
    try:
        return find(text)
    except (KeyError, ValueError):  #! exceptions/no-broken-promise "promises `ValueError`"
        return None

def find_or(text):
    """Find. Must raise KeyError or ValueError."""
    try:
        return find(text)
    except (KeyError, ValueError):  #! exceptions/no-broken-promise "promises `KeyError` and `ValueError`"
        return None

def find_if(text):
    """Raises KeyError or ValueError if it is bad."""
    try:
        return find(text)
    except (KeyError, ValueError):  #! exceptions/no-broken-promise "promises `KeyError` and `ValueError`"
        return None

def find_unlike(text):
    """Find. Unlike ValueError, KeyError must propagate."""
    try:
        return find(text)
    except (KeyError, ValueError):  #! exceptions/no-broken-promise "promises `KeyError`"
        return None

def find_and(text):
    """Find. Return 0 for ValueError, and KeyError must propagate."""
    try:
        return find(text)
    except (KeyError, ValueError):  #! exceptions/no-broken-promise "promises `KeyError`"
        return None

def find_ignored(text):
    """Find. Must raise KeyError, ValueError is ignored."""
    try:
        return find(text)
    except (KeyError, ValueError):  #! exceptions/no-broken-promise "promises `KeyError`"
        return None
```

## Another function called suppress

Projects have their own `suppress` and `suppress_warnings`, which hide no error.

```python
import warnings
from contextlib import contextmanager

@contextmanager
def suppress(*kinds: type[Warning]):
    with warnings.catch_warnings():
        for kind in kinds:
            warnings.simplefilter("ignore", kind)
        yield

with suppress(DeprecationWarning):
    run()
```

## An error that is only expected with one number

`raise` at the end lets every other error out, and the decision reads the error.

```python
import errno

def size(path):
    try:
        return stat(path).size
    except OSError as error:
        if error.errno == errno.ENOENT:
            return 0
        raise

def size_or_zero(path, strict):
    try:
        return stat(path).size
    except OSError:  #! exceptions/no-silent-fallback
        if strict:
            raise
        return 0
```

## A key error that becomes a default only if one was given

The method raises for some callers and gives others the default without a word.

```python
MISSING = object()

class Shelf:
    def book(self, key, default=MISSING):
        try:
            return self.books[key]
        except KeyError:  #! exceptions/no-silent-fallback
            if default is not MISSING:
                return default
            else:
                raise
```

## An error that a match decides about

```python
def fetch(kind):
    try:
        return load()
    except TimeoutError:
        match kind:
            case "strict":
                raise
            case _:
                raise LookupError(kind)

def fetch_or_none(kind):
    try:
        return load()
    except TimeoutError:  #! exceptions/no-silent-fallback
        match kind:
            case "strict":
                raise
            case "loose":
                return None
```

## Cleaning up before the error goes on

Undoing half of the work and raising again hides nothing, wherever the `raise` stands.

```python
def save(db, row):
    try:
        db.insert(row)
    except BaseException:
        db.pending = None
        with db.lock:
            db.dirty = False
            raise

def close(door):
    try:
        door.shut()
    except OSError:
        try:
            door.unlock()
        finally:
            raise
```

## A second try inside the handler

The outer error is lost once the second way fails too. Each handler is judged by itself.

```python
def number(text):
    try:
        return int(text)
    except ValueError:  #! exceptions/no-silent-fallback
        try:
            return float(text)
        except ValueError:  #! exceptions/no-silent-fallback
            return None

def shut(pump):
    try:
        pump.stop()
    except OSError as error:
        note(error)
        try:
            pump.kill()
        except OSError:  #! exceptions/no-swallowed-errors
            pass
```

## Only one of several handlers is quiet

```python
def ask(url):
    try:
        answer = get(url)
    except ConnectionError as error:
        log.warning("no answer from %s: %s", url, error)
        return None
    except (KeyError, ValueError):  #! exceptions/no-silent-fallback "`(KeyError, ValueError)` may be"
        return None
    except Exception:
        log.exception("asking failed")
        raise
    else:
        return answer
    finally:
        close(url)
```

## Values that are tested by trying

The result of a test such as `is_iterable` is an answer, but the rule can't know that.
A flag in `else` changes nothing about the handler.

```python
def is_iterable(value: object) -> bool:
    try:
        iter(value)
    except TypeError:  #! exceptions/no-silent-fallback
        return False
    return True

try:
    probe()
except RuntimeError:  #! exceptions/no-silent-fallback
    works = False
else:
    works = True
```

## The error is kept for later

A thread or a loop collects errors and reports them at the end.

```python
import sys

def work(jobs, failures):
    for job in jobs:
        try:
            job.run()
        except Exception as error:
            failures[job.name] = error

def run_in_thread(future, job):
    try:
        future.set_result(job())
    except BaseException as error:
        future.set_exception(error)

def capture(job):
    try:
        job()
    except ValueError:
        kind, value, trace = sys.exc_info()
        return kind, value, trace
```

## The name of the error is deleted or used by something else

```python
def first(items):
    try:
        return items[0]
    except IndexError as error:  #! exceptions/no-silent-fallback
        del error
        return None

def second(items):
    try:
        return items[1]
    except IndexError as error:  #! exceptions/no-silent-fallback
        error = "none"
        return None
```

## Waiting for a task that was cancelled

Code with `asyncio` cancels a task and then waits for it.

```python
import asyncio

async def stop(task):
    task.cancel()
    try:
        await task
    except asyncio.CancelledError:  #! exceptions/no-swallowed-errors "`asyncio.CancelledError` is caught"
        pass

async def ask(queue, seconds):
    try:
        async with asyncio.timeout(seconds):
            return await queue.get()
    except TimeoutError:  #! exceptions/no-silent-fallback
        return None

async def tell(queue, item):
    try:
        await queue.put(item)
    except RuntimeError:
        await report("the queue is closed")
        return False
```

## A stream that ends when the other side hangs up

`break` gives no value, so the message is about the loop.

```python
def lines(socket):
    while True:
        try:
            chunk = socket.read(1024)
        except ConnectionResetError:  #! exceptions/no-silent-fallback "ends the loop, and nothing records it"
            break
        except TimeoutError:  #! exceptions/no-swallowed-errors
            continue
        yield chunk
    try:
        yield socket.rest()
    except OSError:  #! exceptions/no-silent-fallback "may be replaced by a fallback"
        yield b""
```

## A group of errors

```python
def run_all(jobs):
    try:
        run(jobs)
    except* ConnectionError as group:
        for error in group.exceptions:
            print(error)
    except* TimeoutError:  #! exceptions/no-silent-fallback
        late = True
    except* KeyError:  #! exceptions/no-swallowed-errors
        pass
```

## A handler on the same line as except

Small scripts put it all on one line, and formatters split long lists of errors.

```python
try: x = int(text)
except ValueError: x = 0  #! exceptions/no-silent-fallback

try:
    y = int(text)
except (  #! exceptions/no-silent-fallback "`( TypeError, ValueError, )` may be"
    TypeError,
    ValueError,
):
    y = 0
```

## A message in the handler that nobody sees

A comment, a string or an empty function in a handler tells nobody about the error.

```python
def draw(shape):
    try:
        shape.draw()
    except AttributeError:  #! exceptions/no-swallowed-errors
        # happens while the window closes
        "nothing to draw"

def undo(shape):
    try:
        shape.undo()
    except AttributeError:  #! exceptions/no-silent-fallback
        def later():
            print("no undo")
```

## Errors that may have a fallback are still not ignored

`allow` is for `no-silent-fallback` alone, and compares the spelling.

```toml
select = ["exceptions/no-swallowed-errors", "exceptions/no-silent-fallback"]
[rules."exceptions/no-silent-fallback"]
allow = ["ImportError", "queue.Empty"]
```

```python
import queue
from queue import Empty

try:
    import numpy
except ImportError:
    numpy = None

try:
    import scipy
except ModuleNotFoundError:  #! exceptions/no-silent-fallback
    scipy = None

try:
    import torch
except ImportError:  #! exceptions/no-swallowed-errors
    pass

def take(jobs):
    try:
        return jobs.get_nowait()
    except queue.Empty:
        return None

def take_other(jobs):
    try:
        return jobs.get_nowait()
    except Empty:  #! exceptions/no-silent-fallback
        return None
```

## Asking an object that may not know the answer

A wrapper around a C library asks for many optional values through one helper.

```python
from collections.abc import Callable

def maybe(ask: Callable[[], float]) -> float | None:
    try:
        return ask()
    except Exception:  #! exceptions/no-silent-fallback
        return None

def describe(camera):
    lens = maybe(lambda: camera.lens())  #! exceptions/no-error-hiding-helper "`maybe` hides errors"
    return {
        "zoom": maybe(lambda: lens.zoom()) or 1.0,  #! exceptions/no-error-hiding-helper
        "names": [maybe(getter) for getter in camera.getters],  #! exceptions/no-error-hiding-helper
    }

answers = map(maybe, [])
```

## A helper that waits for a function with a time limit

The function is called inside another call, and the helper is used before it is defined.

```python
import asyncio

async def main():
    await within(connect, 1)  #! exceptions/no-error-hiding-helper
    await asyncio.gather(
        within(load, 2),  #! exceptions/no-error-hiding-helper
        within(show, 3),  #! exceptions/no-error-hiding-helper
    )

async def within(step, seconds):
    try:
        return await asyncio.wait_for(step(), seconds)
    except (Exception, asyncio.CancelledError):  #! exceptions/no-silent-fallback
        return None
```

## Helpers that say what went wrong

They print, return or pass on the error, so a caller can find out.

```python
def printed(step):
    try:
        return step()
    except Exception:
        print("a step failed")

def returned(step):
    try:
        return step(), None
    except Exception as error:
        return None, error

def told(step, on_error):
    try:
        return step()
    except Exception as error:
        return on_error(error)

def ignored_in_tests(step):
    try:
        return step()
    except ArithmeticError:  #! exceptions/no-silent-fallback
        return 0

printed(a)
returned(a)
told(a, print)
ignored_in_tests(a)
```

## The error is recorded without its name

`sys.exception()` is the newer form of `sys.exc_info()`. Some libraries have a class for the current error.

```python
import sys

def ask(call):
    try:
        return call()
    except ValueError:
        return Failure(sys.exception())

def ask_too(call):
    try:
        return call()
    except ValueError:
        problem = ExceptionInfo.from_current()
    return problem

def ask_for_more(call):
    try:
        return call()
    except ValueError:
        return ExceptionInfo(internal=True)

def ask_a_future(call, future):
    try:
        return call()
    except ValueError:  #! exceptions/no-silent-fallback
        return future.exception()

def run(step):
    try:
        return step()
    except Exception:
        return sys.exception()

run(load)

def current_user(call):
    try:
        return call()
    except ValueError:  #! exceptions/no-silent-fallback
        return Session.from_current()
```

## The error is recorded with an import from sys

```python
from sys import exception

def ask(call):
    try:
        return call()
    except ValueError:
        return Failure(exception())

def ask_too(call):
    try:
        return call()
    except ValueError:  #! exceptions/no-silent-fallback
        return exception("no answer")
```

## The call that records the error is returned

It says as much as the same call on a line of its own. Other calls that are returned only build the fallback.

```python
import sys

def stop(pump):
    try:
        pump.stop()
    except ProcessLookupError:
        return log.warning("the pump had stopped already")

async def stop_later(self, pump):
    try:
        await pump.stop()
    except ProcessLookupError:
        return await self.logger.warning("the pump had stopped already")

def stop_quietly(pump):
    try:
        pump.stop()
    except ProcessLookupError:
        return logging.getLogger("pumps").info("the pump had stopped already")

def stop_at(pump, level):
    try:
        pump.stop()
    except ProcessLookupError:
        return log.log(level, "the pump had stopped already")

def main(path):
    try:
        return run(path)
    except KeyboardInterrupt:
        return sys.exit(130)

def answer(path):
    try:
        return run(path)
    except KeyError:  #! exceptions/no-silent-fallback
        return Answer.error("no such path")

def last_entry(path):
    try:
        return run(path)
    except KeyError:  #! exceptions/no-silent-fallback
        return log.last()
```

## A helper that is called on an object, or that has a function as its default

```python
class Runner:
    def safe(self, step):
        try:
            return step()
        except Exception:  #! exceptions/no-silent-fallback
            return None

Runner().safe(load)  #! exceptions/no-error-hiding-helper
runner = Runner()
runner.safe(load)  #! exceptions/no-error-hiding-helper
find_runner().safe(load)

def quiet(step=lambda: None):
    try:
        return step()
    except Exception:  #! exceptions/no-silent-fallback
        return None

quiet(load)  #! exceptions/no-error-hiding-helper
quiet()
```

## A helper that has a function of its own as the default

Only a call that gives another function has errors of its own to hide.

```python
def first(rows, key=lambda row: row.name):
    try:
        return key(rows[0])
    except Exception:  #! exceptions/no-silent-fallback
        return None

first([])
first([], load)  #! exceptions/no-error-hiding-helper
first([], key=load)  #! exceptions/no-error-hiding-helper

class Table:
    def first(self, rows, key=lambda row: row.name):
        try:
            return key(rows[0])
        except Exception:  #! exceptions/no-silent-fallback
            return None

    def name(self, rows):
        return self.first(rows) or self.first(rows, load)  #! exceptions/no-error-hiding-helper
```
