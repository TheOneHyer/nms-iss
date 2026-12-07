"""Source scan for operations forbidden in observe-only probes.

The scan covers ``probes/iss_probe`` and ``probes/topics``.  It is deliberately
static: it reads source only and never imports probe runtime modules.  The
native function-name set comes from the installed ``nmspy`` source, whose
``function_hook`` declarations describe the callable game function objects.
"""

from __future__ import annotations

import ast
from dataclasses import dataclass
import io
from pathlib import Path
import sysconfig
import tokenize
import unittest

PROBES_ROOT = Path(__file__).resolve().parents[1]
SCAN_ROOTS = (PROBES_ROOT / "iss_probe", PROBES_ROOT / "topics")
FORBIDDEN_API_NAMES = frozenset(
    {"memmove", "memset", "WriteProcessMemory", "VirtualProtect"}
)
NMSPY_HOOK_DECORATORS = frozenset({"function_hook", "static_function_hook"})


@dataclass(frozen=True)
class Violation:
    """One forbidden construct found in a probe source file."""

    path: str
    line: int
    rule: str
    detail: str

    def __str__(self) -> str:
        return f"{self.path}:{self.line}: {self.rule}: {self.detail}"


def _decorator_name(node: ast.AST) -> str | None:
    target = node.func if isinstance(node, ast.Call) else node
    if isinstance(target, ast.Name):
        return target.id
    if isinstance(target, ast.Attribute):
        return target.attr
    return None


def _is_nmspy_hook(node: ast.FunctionDef | ast.AsyncFunctionDef) -> bool:
    return any(
        _decorator_name(decorator) in NMSPY_HOOK_DECORATORS
        for decorator in node.decorator_list
    )


def _load_nmspy_function_names() -> tuple[frozenset[str], frozenset[str]]:
    """Return all and module-level names of nmspy's game function objects.

    Reading the installed sources avoids importing ``nmspy`` and therefore
    does not touch pyMHF's game-facing runtime.  The probe venv is the
    execution environment for this suite, so ``sysconfig`` locates the same
    pinned package that the probes would load.
    """
    package = Path(sysconfig.get_paths()["purelib"]) / "nmspy"
    if not package.is_dir():
        raise RuntimeError(f"nmspy package source not found under {package}")

    all_names: set[str] = set()
    module_level_names: set[str] = set()
    for path in package.rglob("*.py"):
        source = path.read_text(encoding="utf-8")
        tree = ast.parse(source, filename=str(path))
        for node in tree.body:
            if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
                if _is_nmspy_hook(node):
                    module_level_names.add(node.name)
        for node in ast.walk(tree):
            if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
                if _is_nmspy_hook(node):
                    all_names.add(node.name)

    if not all_names:
        raise RuntimeError(f"no nmspy function hooks found under {package}")
    return frozenset(all_names), frozenset(module_level_names)


def _probe_sources() -> list[Path]:
    files: list[Path] = []
    for root in SCAN_ROOTS:
        if root.is_dir():
            files.extend(root.rglob("*.py"))
    return sorted(files)


def _contains_from_address(node: ast.AST) -> bool:
    for child in ast.walk(node):
        if not isinstance(child, ast.Call):
            continue
        function = child.func
        if isinstance(function, ast.Name) and function.id == "from_address":
            return True
        if isinstance(function, ast.Attribute) and function.attr == "from_address":
            return True
    return False


def _imported_native_functions(
    tree: ast.AST, module_level_functions: frozenset[str]
) -> set[str]:
    """Names imported from nmspy that are callable module-level functions."""
    imported: set[str] = set()
    for node in ast.walk(tree):
        if not isinstance(node, ast.ImportFrom):
            continue
        if node.module != "nmspy" and not (
            node.module is not None and node.module.startswith("nmspy.")
        ):
            continue
        for alias in node.names:
            if alias.name in module_level_functions:
                imported.add(alias.asname or alias.name)
    return imported


def _call_description(node: ast.Call) -> str:
    try:
        return ast.unparse(node.func)
    except Exception:
        return "<expression>"


def _is_direct_native_call(
    node: ast.Call,
    native_functions: frozenset[str],
    imported_native_functions: set[str],
) -> bool:
    function = node.func

    if isinstance(function, ast.Attribute):
        return function.attr in native_functions

    if isinstance(function, ast.Name):
        return function.id in imported_native_functions

    # ``getattr(obj, "Update")()`` invokes the same function object through
    # another spelling.  A plain getattr without a following call is harmless.
    if (
        isinstance(function, ast.Call)
        and isinstance(function.func, ast.Name)
        and function.func.id == "getattr"
        and len(function.args) >= 2
    ):
        attribute = function.args[1]
        return (
            isinstance(attribute, ast.Constant)
            and isinstance(attribute.value, str)
            and attribute.value in native_functions
        )

    return False


def scan_source(
    source: str,
    *,
    path: str,
    native_functions: frozenset[str],
    module_level_functions: frozenset[str],
) -> list[Violation]:
    """Return all forbidden constructs in one Python source string."""
    violations: list[Violation] = []

    # Tokenize rather than search raw text so comments and docstrings that
    # explain the policy do not trigger the scan.
    tokens = tokenize.generate_tokens(io.StringIO(source).readline)
    for token in tokens:
        if token.type == tokenize.NAME and token.string in FORBIDDEN_API_NAMES:
            violations.append(
                Violation(
                    path,
                    token.start[0],
                    "forbidden-api",
                    f"{token.string} is not available to observe-only probes",
                )
            )

    tree = ast.parse(source, filename=path)
    imported_native_functions = _imported_native_functions(
        tree, module_level_functions
    )

    for node in ast.walk(tree):
        targets: list[ast.AST] = []
        if isinstance(node, ast.Assign):
            targets = list(node.targets)
        elif isinstance(node, (ast.AnnAssign, ast.AugAssign)):
            targets = [node.target]

        if any(_contains_from_address(target) for target in targets):
            violations.append(
                Violation(
                    path,
                    node.lineno,
                    "from_address-assignment",
                    "assignment through a from_address view writes memory",
                )
            )

        if isinstance(node, ast.Call) and _is_direct_native_call(
            node, native_functions, imported_native_functions
        ):
            violations.append(
                Violation(
                    path,
                    node.lineno,
                    "direct-nmspy-call",
                    f"direct call of nmspy function object "
                    f"{_call_description(node)!r}; use an observe() hook",
                )
            )

    return sorted(violations, key=lambda item: (item.line, item.rule, item.detail))


class ForbiddenApiScanTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        (
            cls.native_functions,
            cls.module_level_functions,
        ) = _load_nmspy_function_names()

    def test_probe_sources_contain_no_forbidden_operations(self) -> None:
        files = _probe_sources()
        self.assertTrue(
            any(path.parent == PROBES_ROOT / "iss_probe" for path in files),
            "the probe library sources were not found",
        )

        violations: list[Violation] = []
        for path in files:
            with tokenize.open(path) as handle:
                source = handle.read()
            violations.extend(
                scan_source(
                    source,
                    path=str(path.relative_to(PROBES_ROOT)),
                    native_functions=self.native_functions,
                    module_level_functions=self.module_level_functions,
                )
            )

        self.assertEqual(
            violations,
            [],
            "forbidden probe operations:\n" + "\n".join(map(str, violations)),
        )

    def test_forbidden_api_identifiers_are_rejected(self) -> None:
        for name in sorted(FORBIDDEN_API_NAMES):
            with self.subTest(api=name):
                violations = scan_source(
                    f"import ctypes\nctypes.{name}(0, 0, 0)\n",
                    path="<api>",
                    native_functions=frozenset(),
                    module_level_functions=frozenset(),
                )
                self.assertEqual([item.rule for item in violations], ["forbidden-api"])

    def test_from_address_writes_are_rejected_but_reads_are_allowed(self) -> None:
        writes = (
            "ctypes.c_uint32.from_address(addr).value = 1\n",
            "(ctypes.c_ubyte * 4).from_address(addr)[0] = 1\n",
            "ctypes.c_uint32.from_address(addr).value += 1\n",
        )
        for source in writes:
            with self.subTest(source=source.strip()):
                violations = scan_source(
                    "import ctypes\n" + source,
                    path="<from_address>",
                    native_functions=frozenset(),
                    module_level_functions=frozenset(),
                )
                self.assertEqual(
                    [item.rule for item in violations],
                    ["from_address-assignment"],
                )

        reads = (
            "value = ctypes.c_uint32.from_address(addr).value\n",
            "view = (ctypes.c_ubyte * 4).from_address(addr)\n",
        )
        for source in reads:
            with self.subTest(source=source.strip()):
                self.assertEqual(
                    scan_source(
                        "import ctypes\n" + source,
                        path="<from_address>",
                        native_functions=frozenset(),
                        module_level_functions=frozenset(),
                    ),
                    [],
                )

    def test_direct_nmspy_function_calls_are_rejected(self) -> None:
        native = frozenset(
            {"Add", "Translate_internal", "Update", "nvgArc", "UpdateGravity"}
        )
        module_level = frozenset({"nvgArc"})
        sources = (
            "inventory.Add(item)\n",
            "instance.Translate_internal(p_value, None)\n",
            "planet.UpdateGravity(1.0)\n",
            "getattr(planet, 'UpdateGravity')(1.0)\n",
            "from nmspy.data.nanovg import nvgArc\nnvgArc(ctx)\n",
        )
        for source in sources:
            with self.subTest(source=source.strip()):
                violations = scan_source(
                    source,
                    path="<direct-call>",
                    native_functions=native,
                    module_level_functions=module_level,
                )
                self.assertEqual(
                    [item.rule for item in violations],
                    ["direct-nmspy-call"],
                )

        # Hook decorators are the permitted observation path. Constructing a
        # data structure is not calling its native method.
        permitted = (
            "@nms.cGcInventoryStore.Add.before\n"
            "def on_add(self, *args):\n"
            "    pass\n",
            "from nmspy.data.exported_types import cGcInventoryElement\n"
            "element = cGcInventoryElement()\n",
        )
        for source in permitted:
            with self.subTest(source=source.strip()):
                self.assertEqual(
                    scan_source(
                        source,
                        path="<permitted>",
                        native_functions=native,
                        module_level_functions=module_level,
                    ),
                    [],
                )


if __name__ == "__main__":
    unittest.main()