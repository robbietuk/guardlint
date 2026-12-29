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

## A function that raises when nothing else worked

Either its last statement raises, or the `else` of the loop with the `try` does.

```toml
select = ["exceptions/no-broken-promise"]
```

```python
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

def for_else_break(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for mirror in url:
        try:
            page = load(mirror)
            break
        except ConnectionError:
            log.warning(mirror)
    else:
        raise ConnectionError(url)
    return page.text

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

def last_error(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    last_error = None
    for i in range(3):
        try:
            return load(url)
        except ConnectionError as error:
            last_error = error
    raise last_error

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

def breaks_to_raise(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for mirror in url:
        try:
            return load(mirror)
        except ConnectionError:
            break
    else:
        return None
    raise ConnectionError(url)

def cleans_up(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    try:
        return load(url)
    except ConnectionError:
        try:
            url.close()
        except ConnectionError:
            pass
        raise

def makes_loaders(urls):
    for url in urls:
        def once():
            """Load. Must raise ConnectionError if there is no answer."""
            try:
                return load(url)
            except ConnectionError:  #! exceptions/no-broken-promise
                log.warning(url)
        use(once)
    else:
        raise ConnectionError(urls)

def breaks_in_handler(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for mirror in url:
        try:
            return load(mirror)
        except ConnectionError:  #! exceptions/no-broken-promise
            break
    else:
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

def returns_none(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for i in range(3):
        try:
            return load(url)
        except ConnectionError:  #! exceptions/no-broken-promise
            time.sleep(i)
    return None

def load_patiently(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for attempt in range(3):
        try:
            return load(url)
        except ConnectionError:
            log.warning("attempt %s failed", attempt)
            time.sleep(1)
    raise ConnectionError(url)

def load_with_backoff(url, tries):
    """Load. Must raise ConnectionError if no attempt worked."""
    delay = 1
    for attempt in range(tries):
        try:
            return load(url, timeout=delay)
        except ConnectionError:
            delay *= 2
            wait = 2**attempt
            time.sleep(wait)
    raise ConnectionError(url)

def load_from_any(mirrors):
    """Load. Must raise ConnectionError if no attempt worked."""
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
    """Load. Must raise ConnectionError if no attempt worked."""
    for attempt in range(3):
        try:
            return load(url)
        except ConnectionError:  #! exceptions/no-broken-promise
            log.warning("attempt %s failed", attempt)
            return None
    raise ConnectionError(url)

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
```

## Handlers that are reported although the error gets out

The rule doesn't follow flags, lists of errors, or a raise in any other place.

```toml
select = ["exceptions/no-broken-promise"]
```

```python
from typing import NoReturn

def give_up(url) -> NoReturn:
    raise ConnectionError(url)

def failed_dict(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    failed = {}
    for mirror in url:
        try:
            use(load(mirror))
        except ConnectionError as error:  #! exceptions/no-broken-promise
            failed[mirror] = str(error)
    if failed:
        raise ConnectionError(failed)

def flag(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    ok = False
    for i in range(3):
        try:
            page = load(url)
            ok = True
            break
        except ConnectionError:  #! exceptions/no-broken-promise
            time.sleep(i)
    if not ok:
        raise ConnectionError(url)
    return page

def none_checked(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    page = None
    for i in range(3):
        try:
            page = load(url)
            break
        except ConnectionError:  #! exceptions/no-broken-promise
            time.sleep(i)
    if page is None:
        raise ConnectionError(url)
    return page

def last_error_checked(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    last = None
    for i in range(3):
        try:
            page = load(url)
            break
        except ConnectionError as error:  #! exceptions/no-broken-promise
            last = error
    if last is not None:
        raise last
    return page

def limit_after(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    tries = 0
    while True:
        try:
            return load(url)
        except ConnectionError:  #! exceptions/no-broken-promise
            tries += 1
        if tries >= 3:
            raise ConnectionError(url)

def response_none(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for i in range(3):
        try:
            response = load(url)
        except ConnectionError:  #! exceptions/no-broken-promise
            response = None
        if response:
            return response.json()
    raise ConnectionError(url)

def success_in_else(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for i in range(3):
        try:
            page = load(url)
        except ConnectionError:  #! exceptions/no-broken-promise
            page = None
        else:
            return page
    raise ConnectionError(url)

def two_sources(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    try:
        return CACHE[url]
    except ConnectionError:  #! exceptions/no-broken-promise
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

def two_places(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    try:
        return load(url)
    except ConnectionError:  #! exceptions/no-broken-promise
        pass
    return load(url + "/mirror")

def two_places_try(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    try:
        return load(url)
    except ConnectionError:  #! exceptions/no-broken-promise
        log.warning("trying the mirror")
    try:
        return load(url + "/mirror")
    except ConnectionError as error:
        raise ConnectionError(url) from error

def under_lock(url, lock):
    """Load. Must raise ConnectionError if no attempt worked."""
    with lock:
        for wait in (1, 2):
            try:
                return load(url)
            except ConnectionError:  #! exceptions/no-broken-promise
                time.sleep(wait)
        raise ConnectionError(url)

def cleanup_around(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    session = open_session()
    try:
        for i in range(3):
            try:
                return session.load(url)
            except ConnectionError:  #! exceptions/no-broken-promise
                time.sleep(i)
        raise ConnectionError(url)
    finally:
        session.close()

def if_else_returns(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    try:
        page = load(url)
    except ConnectionError:  #! exceptions/no-broken-promise
        page = None
    if page:
        return page
    else:
        raise ConnectionError(url)

def by_kind(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    match url.scheme:
        case "http":
            for i in range(3):
                try:
                    return load(url)
                except ConnectionError:  #! exceptions/no-broken-promise
                    time.sleep(i)
            raise ConnectionError(url)
        case _:
            return load(url)

def never(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for i in range(3):
        try:
            return load(url)
        except ConnectionError:  #! exceptions/no-broken-promise
            time.sleep(i)
    give_up(url)
```

## Broken promises that are missed

```toml
select = ["exceptions/no-broken-promise"]
```

```python
import sys
from contextlib import suppress

def gives_up_quietly(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    page = None
    for mirror in url:
        if mirror.is_far:
            break
        try:
            return load(mirror)
        except ConnectionError:
            pass
    else:
        raise ConnectionError(url)

def other_name(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for mirror in url:
        try:
            page = load(mirror)
        except ConnectionError:
            page = ""
        text = page.strip()
        if text != "moved":
            return text
    raise ConnectionError(url)

def last_round(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    page = None
    for mirror in url:
        if page is not None:
            return page
        try:
            return load(mirror)
        except ConnectionError:
            page = ""
    raise ConnectionError(url)

def set_before(kind, text):
    """Read. Must raise ValueError if it is no number."""
    if kind == "int":
        number = 0
        try:
            number = int(text)
        except ValueError:
            log.warning(text)
        return number
    raise ValueError(kind)

def set_before_suppress(kind, text):
    """Read. Must raise ValueError if it is no number."""
    if kind == "int":
        number = 0
        with suppress(ValueError):
            number = int(text)
        return number
    raise ValueError(kind)

def appends(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    found = []
    for mirror in url:
        try:
            page = load(mirror)
            use(page)
        except ConnectionError:
            found.append("")
    if found:
        return found
    raise ConnectionError(url)

def sets_item(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    found = {}
    for mirror in url:
        try:
            page = load(mirror)
            use(page)
        except ConnectionError:
            found[mirror] = ""
    if found:
        return found
    raise ConnectionError(url)

def sets_attribute(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for mirror in url:
        try:
            page = load(mirror)
            use(page)
        except ConnectionError:
            url.page = ""
    if url.page is not None:
        return url
    raise ConnectionError(url)

def yields(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for mirror in url:
        try:
            page = load(mirror)
            use(page)
        except ConnectionError:
            yield ""
    raise ConnectionError(url)

def skips(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    found = []
    for mirror in url:
        try:
            found.append(load(mirror))
        except ConnectionError:
            continue
    if found:
        return found
    raise ConnectionError(url)

def breaks_sometimes(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for mirror in url:
        try:
            return load(mirror)
        except ConnectionError:
            if mirror.is_last:
                break
    else:
        raise ConnectionError(url)

def tired(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    for mirror in url:
        try:
            return load(mirror)
        except ConnectionError:
            log.warning(mirror)
        if mirror.is_last:
            return None
    raise ConnectionError(url)

def raises_sometimes(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    try:
        return load(url)
    except ConnectionError:
        if url.is_strict:
            raise
        return None

def quits(url):
    """Load. Must raise ConnectionError if no attempt worked."""
    try:
        return load(url)
    except ConnectionError:
        sys.exit(0)
```

## Other ways to hide a promised error

`suppress` is a handler with nothing in it.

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

def read_twice_quietly(text):
    """Read. Must raise ValueError if it is no number."""
    with quiet(Exception), quiet(ValueError):  #! exceptions/no-broken-promise "`ValueError` is caught"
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

def find_with_commas(text):
    """Find. Must raise KeyError, ValueError or OSError."""
    try:
        return find(text)
    except (KeyError, ValueError):  #! exceptions/no-broken-promise "promises `KeyError`"
        return None

def find_missing(text):
    """Find. Missing and ValueError must propagate."""
    try:
        return find(text)
    except places.Missing:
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

## The error is kept under a name that nothing reads

A loop that tries several addresses keeps the last error, and then forgets to raise it. Outside a function, or with `global`, other code may
read the name.

```python
def connect(hosts):
    last: Exception | None = None
    for host in hosts:
        try:
            return dial(host)
        except OSError as error:  #! exceptions/no-silent-fallback "`OSError` may be replaced by a fallback"
            last = error
    return None

def connect_or_fail(hosts):
    last = None
    for host in hosts:
        try:
            return dial(host)
        except OSError as error:
            last = error
    raise ConnectionError(hosts) from last

def typed(host):
    try:
        return dial(host)
    except OSError as error:  #! exceptions/no-silent-fallback
        why: OSError = error
        return None

def two_names(host, state):
    try:
        return dial(host)
    except OSError as error:
        state.last = last = error
        return None

def read_inside(host):
    problem = None
    def report():
        print(problem)
    try:
        return dial(host)
    except OSError as error:
        problem = error
    report()

def for_all(host):
    global latest
    try:
        return dial(host)
    except OSError as error:
        latest = error

def shown(host):
    try:
        return dial(host)
    except OSError as error:
        why = error
        return "{why}".format(**locals())

def by_name(host):
    try:
        return dial(host)
    except OSError as error:
        why = error
        return eval("why")

def one_of_two(host):
    try:
        return dial(host)
    except OSError as error:  #! exceptions/no-silent-fallback
        first = error
    except ValueError as error:
        second = error
    def inner():
        try:
            return dial(host)
        except OSError as error:  #! exceptions/no-silent-fallback
            third = error
    return inner() or second

def raises_next(host):
    failed = False
    try:
        answer = dial(host)
    except OSError as error:
        failed = True
        why = error
    if failed:
        raise ConnectionError(host)
    return answer

def raises_later(host, strict):
    failed = False
    try:
        answer = dial(host)
    except OSError as error:  #! exceptions/no-silent-fallback
        failed = True
        why = error
    if failed and strict:
        raise ConnectionError(host)

def counts(host):
    tries = 0
    while True:
        try:
            return dial(host)
        except OSError as error:
            tries += 1
            last = error
            if tries > 9:
                raise ConnectionError(host) from last

def counts_and_forgets(host):
    tries = 0
    while True:
        try:
            return dial(host)
        except OSError as error:
            last = error
            tries += 1
            if tries > 9:
                raise

def raises_the_last(host):
    for attempt in range(5):
        try:
            return dial(host)
        except OSError as error:
            last = error
            if attempt == 4:
                raise

def raises_or_keeps(host):
    for attempt in range(5):
        try:
            return dial(host)
        except OSError as error:
            if attempt == 4:
                raise
            else:
                last = error

def makes_something_up(host, strict):
    try:
        answer = dial(host)
    except OSError as error:  #! exceptions/no-silent-fallback
        last = error
        answer = None
        if strict:
            raise
    return answer

class Settings:
    problem = None
    try:
        port = read_port()
    except ValueError as error:
        problem = error

try:
    import plots
except ImportError as error:
    missing = error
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
