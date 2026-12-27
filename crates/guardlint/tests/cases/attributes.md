# Attributes

```toml
select = ["attributes/no-dynamic-access"]
```

## Reading the first option that an object has

```python
def label(item: object) -> str:
    for name in ("title", "name"):
        if hasattr(item, name):  #! attributes/no-dynamic-access "not a plain string"
            return str(getattr(item, name))  #! attributes/no-dynamic-access
    return "?"
```
