"""An MCP server over stdio (JSON-RPC, one message per line) for the tools of `engine.Engine`.

Written on the standard library alone so that it starts fast and needs no package beyond the analysis ones.
Command line (`--home`, `--privacy`, `-k`, `--model-rows`) or environment: ANALYTICS_HOME (where the data of the projects is kept, outside them), ANALYTICS_PRIVACY (`shape` or `rows`),
ANALYTICS_K (the smallest group shown, 5), ANALYTICS_MODEL_ROWS (rows told to the model in `rows` mode, 30).
"""

from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path

from . import __version__
from .engine import Engine, ToolError

PROJECT = {"type": "string", "description": "Absolute path of the folder the conversation works in (its working directory): the project."}


def _tool(name, description, properties, required, read_only):
    return {
        "name": name,
        "description": description,
        "inputSchema": {"type": "object", "properties": properties, "required": required},
        "annotations": {"readOnlyHint": read_only},
    }


# The tools of the analyst (phase 33, 33.2b). The folder is opened and its CSV, Excel and Parquet files are imported by the engine itself:
# there is no tool to open or import. `run_python` comes with its sandbox (33.2b2).
TOOLS = [
    _tool(
        "describe",
        "Start here. The tables of the project (CSV, Excel and Parquet files of the folder, imported for you when new or changed) with their columns and types, "
        "the results already computed, and the notes kept about the data. With `table`: that table's profile (missing values, ranges, usual categories).",
        {"project": PROJECT, "table": {"type": "string", "description": "Optional: a table to profile."}},
        ["project"],
        True,
    ),
    _tool(
        "query",
        "Run ONE read-only DuckDB SELECT query on the tables of the project. The full result is kept and shown to the person as a table; you get its id and shape (and its first rows when the project lets you see them).",
        {"project": PROJECT, "sql": {"type": "string"}, "title": {"type": "string", "description": "A short title of the result, in the person's language."}},
        ["project", "sql"],
        True,
    ),
    _tool(
        "sample",
        "A few rows of a table or of a result (`r_3`), to understand a column or a format. Columns about a person show <masked>. Not available when the project does not let you see rows.",
        {"project": PROJECT, "source": {"type": "string", "description": "A table name or a result id such as r_3."}, "n": {"type": "integer", "description": "Rows, 1 to 50 (default 10)."}},
        ["project", "source"],
        True,
    ),
    _tool(
        "chart",
        "Draw a chart over a result already computed (bar, line, histogram or box). It is shown to the person in the answer; you get its id. "
        "`x` is the column of the labels (the groups for a box plot, none for a histogram); `y` the numeric column(s). "
        "The column names are written on the axes: first name them in the query in the person's language, as a person reads them "
        '(`AS "Nombre de consultations"`, not `nb_consultations`).',
        {
            "project": PROJECT,
            "result": {"type": "string", "description": "A result id such as r_3."},
            "kind": {"type": "string", "enum": ["bar", "line", "histogram", "box"]},
            "x": {"type": "string"},
            "y": {"type": "array", "items": {"type": "string"}},
            "title": {"type": "string"},
        },
        ["project", "result", "kind", "y"],
        True,
    ),
    _tool(
        "dashboard",
        "The dashboards of the project: tiles on a grid of 24 columns that the person sees beside the conversation and can move by hand. "
        "`board` names one (the answer lists them all); without it, the one changed last; `new` makes another. "
        "With nothing else it returns the current layout. `tiles`: each entry without `id` adds a tile reading a result (`figure`: one number, "
        "taken from the first row of `column`; `chart`: best from a result made with `chart`; `table`), an entry with `id` changes that tile. "
        "Each page is a 16:9 slide of 24 columns by 22 rows, white by default, and nothing goes past it: x + w <= 24 and y + h <= 22; a column is about 52 px, a row 32 px. "
        "x, y, w, h (parts allowed) and `page` (from 1) are optional: a tile without them takes the first free place. Give one subject per page, key figures at the top, and a new page rather than crowding one. "
        "Over another tile on purpose: give `z` (the higher is in front). Look: `fontSize` (10 to 72), `bold`, `italic`, `align`, `border`, `background`, `hideTitle`. `pages` names the pages, `paper` colours them. `remove`: tile ids. "
        "`replace`: true to lay the dashboard out again from nothing. A tile may also read no result: `heading` (its words in `title`, `size`), `text` (Markdown in `text`), `divider`. You never write a figure, in a heading or a text either: the engine reads figures from results, and words you write are not recomputed.",
        {
            "project": PROJECT,
            "board": {"type": "string", "description": "A dashboard id such as b2, or `new`."},
            "title": {"type": "string", "description": "The title of the dashboard, in the person's language."},
            "tiles": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "id": {"type": "string"},
                        "result": {"type": "string", "description": "A result id such as r_3."},
                        "kind": {"type": "string", "enum": ["figure", "chart", "table", "heading", "text", "divider"]},
                        "text": {"type": "string"},
                        "size": {"type": "string", "enum": ["small", "medium", "large"]},
                        "background": {"type": "string", "enum": ["solid", "transparent"]},
                        "column": {"type": "string"},
                        "title": {"type": "string"},
                        "x": {"type": "number"},
                        "y": {"type": "number"},
                        "w": {"type": "number"},
                        "h": {"type": "number"},
                        "page": {"type": "integer"},
                        "z": {"type": "integer"},
                        "fontSize": {"type": "integer"},
                        "bold": {"type": "boolean"},
                        "italic": {"type": "boolean"},
                        "align": {"type": "string", "enum": ["left", "center", "right"]},
                        "border": {"type": "string", "enum": ["thin", "none"]},
                        "hideTitle": {"type": "boolean"},
                    },
                },
            },
            "pages": {"type": "array", "items": {"type": "string"}},
            "paper": {"type": "string", "enum": ["white", "dark"]},
            "remove": {"type": "array", "items": {"type": "string"}},
            "replace": {"type": "boolean"},
        },
        ["project"],
        False,
    ),
    _tool(
        "remember",
        "Keep a note about the data of this project for the analyses to come: what a column means, a code, a unit, a rule. One short fact; never a value taken from the data.",
        {"project": PROJECT, "note": {"type": "string"}},
        ["project", "note"],
        False,
    ),
    _tool(
        "create_report",
        "Fallback for a document when no report skill is at hand: build a Word (docx), PowerPoint (pptx), Excel (xlsx) or PDF file in the project's `rapports` folder from results already computed. "
        "Each section has an optional heading and text (your words, paragraphs separated by a blank line) and an optional result id whose "
        "table and chart are put in by the engine: you never copy a figure. You get the path and counts, not the content.",
        {
            "project": PROJECT,
            "title": {"type": "string"},
            "format": {"type": "string", "enum": ["docx", "pptx", "xlsx", "pdf"]},
            "filename": {"type": "string", "description": "Optional base name of the file, no extension."},
            "sections": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "heading": {"type": "string"},
                        "text": {"type": "string"},
                        "result": {"type": "string", "description": "A result id such as r_3."},
                        "chart": {"type": "string", "enum": ["auto", "bar", "hist", "box", "none"]},
                        "table": {"type": "boolean"},
                        "caption": {"type": "string"},
                    },
                },
            },
        },
        ["project", "title", "format", "sections"],
        False,
    ),
]


def make_engine(argv: list[str] | None = None) -> Engine:
    """The engine, set by the command line first (the host starts it with arguments and no secret), then by the environment."""
    parser = argparse.ArgumentParser(prog="analytics_engine", description="Data-analysis tools over MCP (stdio).")
    parser.add_argument("--home", default=os.environ.get("ANALYTICS_HOME") or str(Path.home() / ".seshat-analytics"),
                        help="where the data of the projects is kept, outside them")
    parser.add_argument("--privacy", choices=["shape", "rows"], default=os.environ.get("ANALYTICS_PRIVACY", "rows"))
    parser.add_argument("-k", type=int, default=int(os.environ.get("ANALYTICS_K", "5")), help="the smallest group shown")
    parser.add_argument("--model-rows", type=int, default=int(os.environ.get("ANALYTICS_MODEL_ROWS", "30")))
    args = parser.parse_args(argv)
    return Engine(Path(args.home), privacy=args.privacy, k=args.k, model_rows=args.model_rows)


def call(engine: Engine, name: str, args: dict) -> dict:
    if name == "describe":
        return engine.describe(args["project"], args.get("table", ""))
    if name == "query":
        return engine.query(args["project"], args["sql"], args.get("title", ""))
    if name == "sample":
        return engine.sample(args["project"], args["source"], args.get("n", 10))
    if name == "chart":
        return engine.chart(args["project"], args["result"], args["kind"], args.get("x", ""), args.get("y"), args.get("title", ""))
    if name == "dashboard":
        return engine.dashboard(args["project"], args.get("tiles"), args.get("remove"), args.get("replace", False), args.get("title", ""), args.get("board", ""), args.get("pages"), args.get("paper", ""))
    if name == "app_dashboard":
        # Not in TOOLS: the agent is never offered it; the host calls it for the person's hand on the panel.
        given = {k: v for k, v in args.items() if k in ("tiles", "remove", "folder", "board", "title", "favorite", "base", "force", "pages", "paper")}
        return engine.app_dashboard(args["project_id"], args.get("action", "read"), **given)
    if name == "remember":
        return engine.remember(args["project"], args["note"])
    if name == "create_report":
        return engine.create_report(args["project"], args["title"], args["format"], args["sections"], args.get("filename", ""))
    raise ToolError(f"There is no tool {name}.")


def _answer(payload, error=False) -> dict:
    return {"content": [{"type": "text", "text": json.dumps(payload, ensure_ascii=False, default=str)}], "isError": error}


def handle(engine: Engine, message: dict) -> dict | None:
    mid, method = message.get("id"), message.get("method")
    if mid is None:
        return None
    if method == "initialize":
        result = {
            "protocolVersion": message.get("params", {}).get("protocolVersion", "2025-03-26"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "analytics", "version": __version__},
        }
    elif method == "tools/list":
        result = {"tools": TOOLS}
    elif method == "ping":
        result = {}
    elif method == "tools/call":
        params = message.get("params", {})
        try:
            result = _answer(call(engine, params.get("name", ""), params.get("arguments") or {}))
        except ToolError as problem:
            result = _answer({"error": str(problem)}, error=True)
        except KeyError as missing:
            result = _answer({"error": f"Missing argument {missing}."}, error=True)
        except Exception as problem:  # noqa: BLE001  a bug must reach the model as an error, not end the server
            result = _answer({"error": f"{type(problem).__name__}: {problem}"}, error=True)
    else:
        return {"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": f"unknown method {method}"}}
    return {"jsonrpc": "2.0", "id": mid, "result": result}


def main(argv: list[str] | None = None) -> None:
    # The host speaks UTF-8 on both pipes; the platform's default (Windows-1252 on a French Windows) would garble every accent.
    sys.stdin.reconfigure(encoding="utf-8")
    sys.stdout.reconfigure(encoding="utf-8")
    engine = make_engine(argv)
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            reply = handle(engine, json.loads(line))
        except json.JSONDecodeError:
            continue
        if reply is not None:
            sys.stdout.write(json.dumps(reply, ensure_ascii=False) + "\n")
            sys.stdout.flush()


if __name__ == "__main__":
    main()
