```toml
select = []
[[ban]]
id = "x"
names = ["sqlite3.Connection.commit"]
message = "No."
```
## o
```python
from typing import Protocol
class Repo: ...
class P(Protocol):
    def commit(self): ...
def strict(thing: object, r: Repo, p: P, n: object | None):
    thing.commit()
    if hasattr(thing, "commit"):
        thing.commit()  #! local/x possible
    if hasattr(r, "commit"): r.commit()
    p.commit()
    if hasattr(n, "commit"): n.commit() #! local/x possible
    if callable(getattr(thing, "commit", None)): thing.commit()
    if not isinstance(thing, str) and hasattr(thing, "commit"): thing.commit() #! local/x possible
    if isinstance(thing, int): thing.commit()
```
