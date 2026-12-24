# Contributing

```sh
cargo test                                              # everything
cargo clippy --all-targets -- -D warnings && cargo fmt  # what CI checks
cargo run --release -- check path/to/code                         # try it
```

Rust 1.98 or newer is needed. The first build takes a few minutes, because it includes ty.

## Where things are

| Crate | Holds |
| --- | --- |
| `guardlint_core` | The engine and the `Plugin` and `Rule` traits. No rules |
| `guardlint_plugins` | The rules that ship with guardlint, one module for each plugin |
| `guardlint` | The command |

Only `guardlint_core/src/semantic.rs` may use ty.

## Adding a rule

First see whether [configuration](docs/configuration.md) can express it. If not, add it to a
module in `guardlint_plugins`. Every rule needs:

- a summary of what it bans, and help that says what to do instead;
- at least one bad snippet, and good ones for the look-alikes it must leave alone.

Report every match: whether it applies is decided afterwards. Record choices that someone
might question in [docs/decisions.md](docs/decisions.md).
