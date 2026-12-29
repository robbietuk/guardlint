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

## Trying again, and raising when no attempt worked

Nothing is hidden when the loop is followed by a raise. A broad `except` may still hide a mistake in the code.

```toml
select = ["exceptions/no-swallowed-errors"]
```

```python
import time

Anything = Exception

def fetch(url: str) -> str:
    for _ in range(3):
        try:
            return load(url)
        except ConnectionError:
            continue
    raise RuntimeError("no connection")

def fetch_later(url: str) -> str:
    attempts = 0
    while attempts < 3:
        attempts += 1
        try:
            answer = load(url)
        except (ConnectionError, TimeoutError):
            continue
        return answer
    log("gave up")
    raise RuntimeError("no connection")

def first_open(ports):
    for port in ports:
        try:
            server = serve(port)
            break
        except OSError:
            pass
        time.sleep(1)
    else:
        raise RuntimeError("no free port")
    return server

def fetch_or_none(url):
    for _ in range(3):
        try:
            return load(url)
        except ConnectionError:  #! exceptions/no-swallowed-errors "`ConnectionError` is caught and ignored"
            continue
    return None

def fetch_or_raise_if_strict(url, strict):
    for _ in range(3):
        try:
            return load(url)
        except ConnectionError:  #! exceptions/no-swallowed-errors
            continue
    if strict:
        raise RuntimeError("no connection")

def fetch_anyhow(url):
    for _ in range(3):
        try:
            return load(url)
        except Anything:  #! exceptions/no-swallowed-errors
            continue
    for _ in range(3):
        try:
            return load(url)
        except (OSError, Exception):  #! exceptions/no-swallowed-errors
            continue
    for _ in range(3):
        try:
            return load(url)
        except:  #! exceptions/no-swallowed-errors
            continue
    raise RuntimeError("no connection")

def fetch_forever(url):
    while True:
        try:
            return load(url)
        except ConnectionError:  #! exceptions/no-swallowed-errors
            continue
    raise RuntimeError("never")
```

## A loop that ends in a raise and still ignores an error

The error has to start the next attempt, and the raise has to get out.

```python
def first_ready(pumps):
    for pump in pumps:
        try:
            pump.wake()
        except OSError:  #! exceptions/no-swallowed-errors
            pass
        if pump.ready:
            return pump
    raise RuntimeError("no pump is ready")

def fetch_all(urls):
    for url in urls:
        for _ in range(3):
            try:
                save(load(url))
                break
            except ConnectionError:  #! exceptions/no-swallowed-errors
                continue
    raise SystemExit(0)

def fetch_in_a_block(url, lock):
    with lock:
        for _ in range(3):
            try:
                return load(url)
            except ConnectionError:  #! exceptions/no-swallowed-errors
                continue
        raise RuntimeError("no connection")
```

## A loop that goes on after a round that worked

One round is not another attempt at the same thing here, so the error of a middle item is lost.

```toml
select = ["exceptions/no-swallowed-errors"]
```

```python
def send_all(items):
    for item in items:
        try:
            send(item)
            if item.last:
                return
        except OSError:  #! exceptions/no-swallowed-errors
            continue
    raise ValueError("no last item")

def send_all_then_look(items):
    for item in items:
        try:
            send(item)
        except OSError:  #! exceptions/no-swallowed-errors
            continue
        if not item.last:
            continue
        return
    raise ValueError("no last item")

def send_or_leave(items):
    for item in items:
        if item.ready:
            try:
                return send(item)
            except OSError:  #! exceptions/no-swallowed-errors
                pass
        if item.last:
            return
    raise ValueError("no last item")

def send_with_an_else(items):
    for item in items:
        try:
            try:
                return send(item)
            except OSError:  #! exceptions/no-swallowed-errors
                pass
        except ValueError:
            continue
        else:
            return None
    raise ValueError("no item")

def send_with_a_finally(items):
    for item in items:
        try:
            return send(item)
        except OSError:  #! exceptions/no-swallowed-errors
            pass
        finally:
            return None
    raise ValueError("no item")

def ask_servers(servers, name):
    for server in servers:
        try:
            if server.prefix:
                if name.startswith(server.prefix):
                    name = name.removeprefix(server.prefix)
                else:
                    continue
            answer = server.ask(name)
            return answer.text
        except LookupError:
            continue
    raise LookupError(name)
```

## Every error under another name

```toml
select = ["exceptions/no-swallowed-errors"]
```

```python
ALL = (Exception,)
BROAD = (OSError, Exception)
AnyError = Exception
MORE = (OSError,) + ALL
SOME = (OSError, KeyError)

def fetch(url, kind):
    for _ in range(3):
        try:
            return load(url)
        except ALL:  #! exceptions/no-swallowed-errors
            continue
    for _ in range(3):
        try:
            return load(url)
        except BROAD:  #! exceptions/no-swallowed-errors
            continue
    for _ in range(3):
        try:
            return load(url)
        except AnyError:  #! exceptions/no-swallowed-errors
            continue
    for _ in range(3):
        try:
            return load(url)
        except MORE:  #! exceptions/no-swallowed-errors
            continue
    raise RuntimeError("no connection")

def fetch_some(url):
    for _ in range(3):
        try:
            return load(url)
        except SOME:
            continue
    raise RuntimeError("no connection")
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
