//! Functions and types of the standard library that have a newer counterpart.

use guardlint_core::ast::{Expr, ExprCall, Keyword, PythonVersion};
use guardlint_core::{
    FileContext, Reporter, Resolution, Rule, RuleInfo, Target, UnknownObject, Use,
};

use super::newer;
use crate::last_name;

pub(super) fn rules() -> Vec<Box<dyn Rule>> {
    vec![
        Box::new(OldName {
            info: newer(
                PythonVersion::PY311,
                "no-manual-event-loop",
                "Bans getting, making and running an event loop by hand.",
                "Use `asyncio.run(main())`. To run several coroutines on one loop from code that is \
                 not async, use `with asyncio.Runner() as runner: runner.run(first())`. Inside a \
                 coroutine, use `asyncio.get_running_loop()`.",
                &[
                    "import asyncio\nloop = asyncio.get_event_loop()",
                    "from asyncio import new_event_loop as make\nloop = make()",
                    "import asyncio\ndef f(loop: asyncio.AbstractEventLoop) -> None:\n    loop.run_until_complete(g())",
                    "def f(loop):\n    loop.run_until_complete(g())",
                    "import asyncio\ndef loop() -> asyncio.AbstractEventLoop: ...\nloop().run_until_complete(g())",
                ],
                &[
                    "import asyncio\nasyncio.run(main())",
                    "import asyncio\nwith asyncio.Runner(loop_factory=asyncio.new_event_loop) as runner:\n    runner.run(main())",
                    "import asyncio\nasync def f() -> None:\n    loop = asyncio.get_running_loop()",
                    "class Pool:\n    def run_until_complete(self) -> None: ...\nPool().run_until_complete()",
                ],
            ),
            targets: vec![
                Target::new("asyncio.get_event_loop"),
                Target::new("asyncio.new_event_loop"),
                likely("asyncio.AbstractEventLoop.run_until_complete"),
                likely("asyncio.BaseEventLoop.run_until_complete"),
            ],
            // `asyncio.Runner(loop_factory=asyncio.new_event_loop)` is fine.
            applies: |call| call.is_some_and(|call| !is_on_a_new_loop(call)),
            message: "handles the event loop by hand",
        }),
        Box::new(OldName {
            info: newer(
                PythonVersion::PY311,
                "no-gather",
                "Bans asyncio.gather and asyncio.ensure_future, which TaskGroup replaces.",
                "Start each task in `async with asyncio.TaskGroup() as group:` with \
                 `task = group.create_task(work())`, and read `task.result()` after the block. If one \
                 fails, the others are cancelled and the errors arrive together, so catch them with \
                 `except*`. `create_task` only takes coroutines: await a future inside one. `gather(..., return_exceptions=True)` has no such counterpart and is not \
                 reported.",
                &[
                    "import asyncio\nasync def f() -> None:\n    await asyncio.gather(a(), b())",
                    "from asyncio import gather\nasync def f() -> None:\n    await gather(*jobs, return_exceptions=False)",
                    "import asyncio\nasync def f() -> None:\n    task = asyncio.ensure_future(a())",
                ],
                &[
                    "import asyncio\nasync def f() -> None:\n    async with asyncio.TaskGroup() as group:\n        group.create_task(a())",
                    "import asyncio\nasync def f() -> None:\n    await asyncio.gather(*jobs, return_exceptions=True)",
                    "import asyncio\nasync def f(**options) -> None:\n    await asyncio.gather(*jobs, **options)",
                    "def gather() -> None: ...\ngather()",
                ],
            ),
            targets: vec![
                Target::new("asyncio.gather"),
                Target::new("asyncio.ensure_future"),
            ],
            applies: |call| {
                // `**options` may hold it too.
                let may_keep_errors = |keyword: &Keyword| match keyword.arg.as_deref() {
                    Some("return_exceptions") => !is_literal(&keyword.value, false),
                    Some(_) => false,
                    None => true,
                };
                !call.is_some_and(|call| call.arguments.keywords.iter().any(may_keep_errors))
            },
            message: "starts work that nothing cancels when other work fails, unlike `asyncio.TaskGroup`",
        }),
        Box::new(OldName {
            info: newer(
                PythonVersion::PY39,
                "no-default-executor",
                "Bans run_in_executor(None, ...), which asyncio.to_thread replaces.",
                "Use `await asyncio.to_thread(work, 1, key=2)`. It takes keyword arguments and keeps \
                 context variables. To start the work without waiting for it, pass that to \
                 `create_task`.",
                &[
                    "import asyncio\nasync def f() -> None:\n    loop = asyncio.get_running_loop()\n    await loop.run_in_executor(None, work, 1)",
                    "import asyncio\nasync def f() -> None:\n    await asyncio.get_running_loop().run_in_executor(executor=None, func=work)",
                    "async def f(loop):\n    await loop.run_in_executor(None, work)",
                ],
                &[
                    "import asyncio\nasync def f() -> None:\n    await asyncio.to_thread(work, 1)",
                    "import asyncio\nasync def f(pool) -> None:\n    await asyncio.get_running_loop().run_in_executor(pool, work)",
                ],
            ),
            targets: vec![
                likely("asyncio.AbstractEventLoop.run_in_executor"),
                likely("asyncio.BaseEventLoop.run_in_executor"),
            ],
            applies: |call| {
                call.and_then(|call| call.arguments.find_argument_value("executor", 0))
                    .is_some_and(Expr::is_none_literal_expr)
            },
            message: "with `None` is `asyncio.to_thread` in more words",
        }),
        Box::new(OldName {
            info: newer(
                PythonVersion::PY313,
                "no-typeguard",
                "Bans typing.TypeGuard, which TypeIs replaces.",
                "Return `TypeIs[X]`. Type checkers then also narrow the `else` branch, and keep what \
                 they knew about the value. The function must return True for every `X`, and `X` must be a \
                 subtype of the parameter's type. Where it is not, as with `list[object]` and \
                 `list[str]`, `TypeGuard` is right.",
                &[
                    "from typing import TypeGuard\ndef is_name(x: object) -> TypeGuard[str]: ...",
                    "import typing_extensions as t\ndef is_name(x: object) -> t.TypeGuard[str]: ...",
                ],
                &[
                    "from typing import TypeIs\ndef is_name(x: object) -> TypeIs[str]: ...",
                    "class TypeGuard: ...\nguard = TypeGuard()",
                ],
            ),
            targets: vec![
                Target::new("typing.TypeGuard"),
                Target::new("typing_extensions.TypeGuard"),
            ],
            applies: |_| true,
            message: "narrows only when the function returns True, unlike `TypeIs`",
        }),
        Box::new(OldName {
            info: newer(
                PythonVersion::PY312,
                "no-os-walk",
                "Bans os.walk, which Path.walk replaces.",
                "Use `for folder, folders, files in Path(top).walk():`, where `folder` is a Path. \
                 `topdown` is called `top_down`, `onerror` is `on_error`, and `followlinks` is \
                 `follow_symlinks`. Unless that is set, `Path.walk` lists links to folders with the files, not with the folders.",
                &[
                    "import os\nfor root, dirs, files in os.walk('.'): ...",
                    "from os import walk\nfound = list(walk('.', topdown=False))",
                ],
                &[
                    "from pathlib import Path\nfor folder, folders, files in Path().walk(): ...",
                    "import ast\nast.walk(tree)",
                ],
            ),
            targets: vec![Target::new("os.walk")],
            applies: |_| true,
            message: "gives the folder as text, where `Path.walk` gives a `Path`",
        }),
        Box::new(OldName {
            info: newer(
                PythonVersion::PY311,
                "no-os-chdir",
                "Bans os.chdir, which contextlib.chdir replaces.",
                "Use `with contextlib.chdir(folder):`, which changes back afterwards, also after an \
                 error. Better still, pass the folder along, as in `subprocess.run(..., cwd=folder)`: \
                 the current folder is shared by every thread.",
                &[
                    "import os\nos.chdir('build')",
                    "from os import chdir as cd\ncd('build')",
                ],
                &[
                    "import contextlib\nwith contextlib.chdir('build'): ...",
                    "import subprocess\nsubprocess.run(['make'], cwd='build')",
                ],
            ),
            targets: vec![Target::new("os.chdir")],
            applies: |_| true,
            message: "changes the folder for the whole program, and does not change it back by itself",
        }),
    ]
}

/// A method whose name says enough to report it on an object with no known type.
fn likely(name: &str) -> Target {
    Target {
        unknown: UnknownObject::Likely,
        ..Target::new(name)
    }
}

/// `asyncio.new_event_loop().run_until_complete(...)`: the inner call has a finding already.
fn is_on_a_new_loop(call: &ExprCall) -> bool {
    let object = call.func.as_attribute_expr().map(|method| &*method.value);
    let Some(maker) = object.and_then(Expr::as_call_expr) else {
        return false;
    };
    // `uvloop.new_event_loop()` has no finding.
    let is_asyncio = match &*maker.func {
        Expr::Attribute(function) => last_name(&function.value) == Some("asyncio"),
        _ => true,
    };
    is_asyncio
        && matches!(
            last_name(&maker.func),
            Some("get_event_loop" | "new_event_loop")
        )
}

fn is_literal(expr: &Expr, value: bool) -> bool {
    expr.as_boolean_literal_expr()
        .is_some_and(|literal| literal.value == value)
}

/// Something with a newer counterpart, wherever it is used.
struct OldName {
    info: RuleInfo,
    targets: Vec<Target>,
    /// Whether this call has a newer counterpart. `None` when the name is not being called.
    applies: fn(Option<&ExprCall>) -> bool,
    /// What is wrong with it, after its name.
    message: &'static str,
}

impl Rule for OldName {
    fn info(&self) -> &RuleInfo {
        &self.info
    }

    fn targets(&self) -> &[Target] {
        &self.targets
    }

    fn on_use(&self, _: &FileContext, found: &Use, report: &mut Reporter) {
        if !(self.applies)(found.call) {
            return;
        }
        let mut parts = found.target.name.rsplit('.');
        let name = parts.next().unwrap_or_default();
        let message = format!("`{name}` {}", self.message);
        if found.resolution.is_certain() {
            report.report(found.range, message);
            return;
        }
        let doubt = match found.resolution {
            Resolution::MixedIn => {
                "this class doesn't define it, but one that inherits from it may have it"
            }
            Resolution::Protocol => "its loop fits the Protocol that the object is typed as",
            Resolution::SomeTypes => "it may be of another type",
            _ => "the object has no known type",
        };
        report.report_possible(
            found.range,
            format!("{message}, if this is asyncio's: {doubt}"),
        );
    }
}
