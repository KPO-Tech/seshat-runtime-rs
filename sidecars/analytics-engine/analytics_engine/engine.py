"""The tools: what the agent may do with the data of a project, and what each answer tells the model.

Where things live (decision of phase 32, 2026-12-19):
- `home/<project id>/` holds what has cells in it: the DuckDB file and the full results (`results/r_N.json`). `home` is outside the
  project, in the app's data folder, kept out of reach of the file tools and of commands by the host.
- `<project>/.analytics/` holds what has none: the manifest (names, shapes), the audit log and the exports folder.
What the model receives is decided here, in `Engine.model_view`, by the privacy mode: never by a prompt.
"""

from __future__ import annotations

import hashlib
import json
import re
import time
from datetime import date, datetime
from decimal import Decimal
from pathlib import Path

import duckdb
import numpy as np
import pandas as pd

from . import dashboard, importer, reports

MAX_STORED_ROWS = 200_000
SHAPE, ROWS = "shape", "rows"


class ToolError(Exception):
    """A refusal or a failure that the model is told, in words it can act on."""


def _plain(value):
    if value is None:
        return None
    if isinstance(value, (datetime, date)):
        return value.isoformat()
    if isinstance(value, Decimal):
        return float(value)
    if isinstance(value, (np.integer,)):
        return int(value)
    if isinstance(value, (np.floating, float)):
        return None if value != value else float(value)
    if isinstance(value, (bytes, bytearray)):
        return "<binary>"
    return value


class Project:
    def __init__(self, home: Path, folder: Path):
        self.folder = folder
        self.id = hashlib.sha1(str(folder).lower().encode()).hexdigest()[:12]
        self.root = home / self.id
        self.db = self.root / "project.duckdb"
        self.results = self.root / "results"
        self.meta = folder / ".analytics"

    def make(self) -> None:
        self.results.mkdir(parents=True, exist_ok=True)
        (self.meta / "exports").mkdir(parents=True, exist_ok=True)

    def sensitive_file(self) -> Path:
        return self.root / "sensitive.json"

    def sensitive(self) -> dict[str, list[str]]:
        f = self.sensitive_file()
        return json.loads(f.read_text("utf-8")) if f.exists() else {}


class Engine:
    def __init__(self, home: Path, privacy: str = SHAPE, k: int = 5, model_rows: int = 30):
        if privacy not in (SHAPE, ROWS):
            raise ValueError("privacy must be 'shape' or 'rows'")
        self.home = Path(home)
        self.privacy, self.k, self.model_rows = privacy, k, model_rows
        self._last_sync: dict[str, dict] = {}
        self.home.mkdir(parents=True, exist_ok=True)

    # ---- projects -----------------------------------------------------------------------------------------------

    def _registry(self) -> dict[str, str]:
        f = self.home / "projects.json"
        return json.loads(f.read_text("utf-8")) if f.exists() else {}

    def project(self, folder: str) -> Project:
        path = Path(folder).resolve()
        project = Project(self.home, path)
        if project.id not in self._registry():
            raise ToolError("This folder is not an open project: call open_project first.")
        return project

    def ensure(self, folder: str) -> Project:
        """The project of a folder, opened on first use and brought up to date with the data files in it: the tools take the folder the
        conversation works in, so there is nothing to open or import by hand."""
        path = Path(folder).resolve()
        if not path.is_dir():
            raise ToolError(f"{folder} is not a folder.")
        project = Project(self.home, path)
        if project.id not in self._registry():
            self.open_project(str(path))
        self._last_sync[project.id] = self.sync(project)
        return project

    def sync(self, project: Project) -> dict:
        """Imports the data files of the folder that are new or changed since the last time (CSV, Excel, Parquet; not the folders that
        hold the engine's own files or the reports). What was seen is kept in `.analytics/sync.json`: sizes and dates, no value."""
        seen_file = project.meta / "sync.json"
        seen = json.loads(seen_file.read_text("utf-8")) if seen_file.exists() else {}
        todo, current = [], {}
        for path in sorted(project.folder.rglob("*")):
            relative = path.relative_to(project.folder)
            if any(part.startswith(".") or part == "rapports" for part in relative.parts[:-1]) or relative.name.startswith("."):
                continue
            if len(relative.parts) > 4 or not path.is_file() or path.suffix.lower() not in importer.SUFFIXES:
                continue
            stat = path.stat()
            key = relative.as_posix()
            current[key] = [stat.st_size, int(stat.st_mtime)]
            if seen.get(key) != current[key]:
                todo.append({"path": key})
        if not todo:
            return {"imported": [], "problems": []}
        result = self.import_files(str(project.folder), todo)
        failed = {p["file"] for p in result["problems"]}
        for key in failed:
            current.pop(key, None)
        project.meta.mkdir(parents=True, exist_ok=True)
        seen_file.write_text(json.dumps(current), "utf-8")
        return result

    def open_project(self, folder: str) -> dict:
        path = Path(folder).resolve()
        if not path.is_dir():
            raise ToolError(f"{folder} is not a folder.")
        project = Project(self.home, path)
        project.make()
        registry = self._registry()
        registry[project.id] = str(path)
        (self.home / "projects.json").write_text(json.dumps(registry, indent=1), "utf-8")
        self._audit(project, "open_project")
        return {"project": str(path), "tables": self._tables(project)}

    def _audit(self, project: Project, event: str, **data) -> None:
        project.meta.mkdir(parents=True, exist_ok=True)
        with open(project.meta / "audit.jsonl", "a", encoding="utf-8") as f:
            f.write(json.dumps({"t": round(time.time(), 3), "event": event, **data}, ensure_ascii=False, default=str) + "\n")

    def _write_manifest(self, project: Project) -> None:
        """Names, titles and shapes only: nothing in it is a value of the data."""
        manifest = {
            "tables": self._tables(project),
            "results": [
                {k: r[k] for k in ("id", "title", "sql", "rows", "columns", "created")} for r in self._result_index(project)
            ],
        }
        (project.meta / "manifest.json").write_text(json.dumps(manifest, indent=1, ensure_ascii=False), "utf-8")

    # ---- import -------------------------------------------------------------------------------------------------

    def import_files(self, folder: str, files: list[dict]) -> dict:
        project = self.project(folder)
        done, problems = [], []
        con = duckdb.connect(str(project.db))
        try:
            for spec in files:
                src = Path(spec["path"])
                src = src if src.is_absolute() else project.folder / src
                try:
                    frames = importer.read_file(src, spec.get("sheet"))
                except importer.ImportProblem as problem:
                    problems.append({"file": str(spec["path"]), "problem": str(problem)})
                    continue
                digest = hashlib.sha256(src.read_bytes()).hexdigest()[:16]
                for raw_name, frame in frames.items():
                    table = importer.clean_name(spec.get("table") or (raw_name if len(frames) == 1 else f"{src.stem}_{raw_name}"))
                    con.register("incoming", frame)
                    con.execute(f'CREATE OR REPLACE TABLE "{table}" AS SELECT * FROM incoming')
                    con.unregister("incoming")
                    flagged = [c for c in frame.columns if importer.is_sensitive_name(c)]
                    marks = project.sensitive()
                    marks[table] = sorted(set(marks.get(table, [])) | set(flagged))
                    project.sensitive_file().write_text(json.dumps(marks), "utf-8")
                    done.append({"table": table, "rows": len(frame), "columns": len(frame.columns), "sensitive_columns": flagged})
                    self._audit(project, "import", file=str(src), sha256=digest, table=table, rows=len(frame))
        finally:
            con.close()
        self._write_manifest(project)
        return {"imported": done, "problems": problems}

    # ---- looking -------------------------------------------------------------------------------------------------

    def _tables(self, project: Project) -> list[dict]:
        if not project.db.exists():
            return []
        con = duckdb.connect(str(project.db), read_only=True)
        try:
            out = []
            sens = project.sensitive()
            for (name,) in con.execute("SELECT table_name FROM information_schema.tables WHERE table_schema='main' ORDER BY 1").fetchall():
                cols = con.execute(
                    "SELECT column_name, data_type FROM information_schema.columns WHERE table_schema='main' AND table_name=? ORDER BY ordinal_position",
                    [name],
                ).fetchall()
                count = con.execute(f'SELECT count(*) FROM "{name}"').fetchone()[0]
                out.append({"table": name, "rows": count, "columns": [{"name": c, "type": t, "sensitive": c in sens.get(name, [])} for c, t in cols]})
            return out
        finally:
            con.close()

    def describe(self, folder: str, table: str = "") -> dict:
        """The tables with their columns, the results already computed and the notes kept about the data; with `table`, that table's
        profile (missing values, ranges, the usual categories; nothing of a column about a person). New or changed files are imported first."""
        project = self.ensure(folder)
        if table:
            return self.profile(folder, table)
        out = {"tables": self._tables(project), "results": self._result_index(project), "memory": self._memory(project)}
        news = self._last_sync.get(project.id)
        if news and (news["imported"] or news["problems"]):
            out["imported_now"] = news
        return out

    # ---- notes about the data ------------------------------------------------------------------------------------

    def _memory_file(self, project: Project) -> Path:
        return project.meta / "memoire.md"

    def _memory(self, project: Project) -> list[str]:
        f = self._memory_file(project)
        return [line[2:] for line in f.read_text("utf-8").splitlines() if line.startswith("- ")] if f.exists() else []

    def remember(self, folder: str, note: str) -> dict:
        """Keeps a note about the data of the project (what a column means, a code, a unit, a rule), read again by every analysis of it.
        It holds no value of the data: a note that is long or looks like a list of values is refused."""
        project = self.ensure(folder)
        note = " ".join(str(note).split())
        if not note:
            raise ToolError("The note is empty.")
        if len(note) > 400:
            raise ToolError("A note is one short fact (400 characters at most): about a column, a code, a unit or a rule, never a list of values.")
        project.meta.mkdir(parents=True, exist_ok=True)
        with open(self._memory_file(project), "a", encoding="utf-8") as f:
            f.write(f"- {note}\n")
        self._audit(project, "remember", chars=len(note))
        return {"kept": note, "notes": len(self._memory(project))}

    # ---- rows ----------------------------------------------------------------------------------------------------

    def sample(self, folder: str, source: str, n: int = 10) -> dict:
        """A few rows of a table or of a stored result, to understand a column or a format. Only at the `rows` level; columns about a
        person show `<masked>`."""
        project = self.ensure(folder)
        if self.privacy != ROWS:
            raise ToolError("Rows are not given to you in this project: work from describe and query, and ask the person if you need to see some.")
        n = max(1, min(int(n), 50))
        if re.fullmatch(r"r_\d+", source):
            f = project.results / f"{source}.json"
            if not f.exists():
                raise ToolError(f"There is no result {source}.")
            stored = json.loads(f.read_text("utf-8"))
            columns, types, rows = stored["columns"], stored["types"], stored["rows"][:n]
            hidden = {c for c in columns if importer.is_sensitive_name(c)}
        else:
            marks = set(project.sensitive().get(source, []))
            con = duckdb.connect(str(project.db), read_only=True)
            try:
                cursor = con.execute(f'SELECT * FROM "{source}" LIMIT {n}')
            except duckdb.Error as problem:
                con.close()
                raise ToolError(f"There is no table {source}: {problem}") from problem
            columns = [d[0] for d in cursor.description]
            types = [str(d[1]) for d in cursor.description]
            rows = [[_plain(v) for v in row] for row in cursor.fetchall()]
            con.close()
            hidden = {c for c in columns if c in marks or importer.is_sensitive_name(c)}
        rows = [["<masked>" if c in hidden else v for c, v in zip(columns, row)] for row in rows]
        self._audit(project, "sample", source=source, rows=len(rows))
        return {"source": source, "columns": columns, "types": types, "rows": rows, "masked_columns": sorted(hidden)}

    # ---- charts --------------------------------------------------------------------------------------------------

    CHART_KINDS = ("bar", "line", "histogram", "box")

    def chart(self, folder: str, result: str, kind: str, x: str = "", y: list[str] | None = None, title: str = "") -> dict:
        """A chart over a stored result: a new result that keeps the rows and says how to draw them. The person sees it in the answer; the
        model gets the id and the shape. `x` is the label (or the group for a box plot); `y` the numeric columns."""
        project = self.ensure(folder)
        if kind not in self.CHART_KINDS:
            raise ToolError(f"The kinds of chart are {', '.join(self.CHART_KINDS)}.")
        f = project.results / f"{result}.json"
        if not re.fullmatch(r"r_\d+", result) or not f.exists():
            raise ToolError(f"There is no result {result}: run a query first.")
        stored = json.loads(f.read_text("utf-8"))
        y = [y] if isinstance(y, str) else list(y or [])
        for name in ([x] if x else []) + y:
            if name not in stored["columns"]:
                raise ToolError(f"The result {result} has no column {name}; its columns are {', '.join(stored['columns'])}.")
        if kind != "histogram" and not x:
            raise ToolError("Give x, the column of the labels (or of the groups for a box plot).")
        if not y:
            raise ToolError("Give y, the numeric column(s) to draw.")
        new_id = self._next_id(project)
        derived = {**stored, "id": new_id, "title": title or stored.get("title", ""), "chart": {"kind": kind, "x": x, "y": y}, "from": result,
                   "created": datetime.now().isoformat(timespec="seconds")}
        (project.results / f"{new_id}.json").write_text(json.dumps(derived, ensure_ascii=False), "utf-8")
        self._audit(project, "chart", id=new_id, source=result, kind=kind)
        view = self.model_view(derived)
        view["chart"] = derived["chart"]
        return view

    def mark_sensitive(self, folder: str, table: str, columns: list[str]) -> dict:
        project = self.project(folder)
        marks = project.sensitive()
        marks[table] = sorted(set(marks.get(table, [])) | set(columns))
        project.sensitive_file().write_text(json.dumps(marks), "utf-8")
        self._audit(project, "mark_sensitive", table=table, columns=columns)
        return {"table": table, "sensitive_columns": marks[table]}

    def profile(self, folder: str, table: str) -> dict:
        """Counts, ranges and the few categories that are not about a person; sensitive columns show nothing but their counts."""
        project = self.project(folder)
        sens = project.sensitive().get(table, [])
        con = duckdb.connect(str(project.db), read_only=True)
        try:
            cols = con.execute(
                "SELECT column_name, data_type FROM information_schema.columns WHERE table_schema='main' AND table_name=? ORDER BY ordinal_position",
                [table],
            ).fetchall()
            if not cols:
                raise ToolError(f"There is no table {table}.")
            total = con.execute(f'SELECT count(*) FROM "{table}"').fetchone()[0]
            out = []
            for name, dtype in cols:
                q = f'"{name}"'
                nulls, distinct = con.execute(f'SELECT count(*) - count({q}), count(DISTINCT {q}) FROM "{table}"').fetchone()
                item = {"column": name, "type": dtype, "nulls": nulls, "distinct": distinct, "sensitive": name in sens}
                if name not in sens:
                    if re.match(r"(TINY|SMALL|BIG|HUGE)?INT|DOUBLE|FLOAT|DECIMAL|REAL", dtype):
                        mn, mx, mean, sd, med = con.execute(
                            f'SELECT min({q}), max({q}), avg({q}), stddev_samp({q}), median({q}) FROM "{table}"'
                        ).fetchone()
                        item.update(min=_plain(mn), max=_plain(mx), mean=_plain(mean), std=_plain(sd), median=_plain(med))
                    elif dtype.startswith(("DATE", "TIMESTAMP")):
                        mn, mx = con.execute(f'SELECT min({q}), max({q}) FROM "{table}"').fetchone()
                        item.update(min=_plain(mn), max=_plain(mx))
                    elif 0 < distinct <= 20:
                        top = con.execute(
                            f'SELECT {q}, count(*) AS n FROM "{table}" WHERE {q} IS NOT NULL GROUP BY 1 HAVING count(*) >= ? ORDER BY 2 DESC, 1',
                            [self.k],
                        ).fetchall()
                        item["categories"] = [{"value": v, "n": n} for v, n in top]
                        item["categories_hidden_below"] = self.k
                out.append(item)
            return {"table": table, "rows": total, "columns": out}
        finally:
            con.close()

    # ---- queries ------------------------------------------------------------------------------------------------

    def query(self, folder: str, sql: str, title: str = "", max_rows: int = MAX_STORED_ROWS) -> dict:
        project = self.ensure(folder)
        if not project.db.exists():
            raise ToolError("There is no data file in this folder yet (CSV, Excel or Parquet): ask the person to put one there.")
        columns, types, rows, truncated = self._run(project, sql, max_rows)
        result_id = self._next_id(project)
        stored = {
            "id": result_id,
            "project_id": project.id,
            "title": title,
            "sql": sql,
            "created": datetime.now().isoformat(timespec="seconds"),
            "columns": columns,
            "types": types,
            "truncated": truncated,
            "rows": rows,
        }
        (project.results / f"{result_id}.json").write_text(json.dumps(stored, ensure_ascii=False), "utf-8")
        self._audit(project, "query", id=result_id, sql=sql, rows=len(rows), model_sees=self.privacy)
        self._write_manifest(project)
        return self.model_view(stored)

    def _run(self, project: Project, sql: str, max_rows: int) -> tuple[list[str], list[str], list[list], bool]:
        """One read-only SELECT on the tables of the project: its columns, types, rows and whether there were more."""
        con = duckdb.connect(str(project.db), read_only=True)
        try:
            con.execute("SET enable_external_access=false")
            con.execute("SET lock_configuration=true")
            try:
                statements = con.extract_statements(sql)
            except duckdb.Error as problem:
                raise ToolError(f"The query does not parse: {problem}") from problem
            if len(statements) != 1 or statements[0].type != duckdb.StatementType.SELECT:
                raise ToolError("Only one read-only SELECT query is allowed.")
            try:
                cursor = con.execute(sql)
                rows = cursor.fetchmany(max_rows + 1)
            except duckdb.Error as problem:
                self._audit(project, "query_failed", sql=sql, error=str(problem)[:300])
                raise ToolError(f"The query failed: {problem}") from problem
            columns = [d[0] for d in cursor.description]
            types = [str(d[1]) for d in cursor.description]
        finally:
            con.close()
        return columns, types, [[_plain(v) for v in row] for row in rows[:max_rows]], len(rows) > max_rows

    def _next_id(self, project: Project) -> str:
        numbers = [int(p.stem[2:]) for p in project.results.glob("r_*.json") if p.stem[2:].isdigit()]
        return f"r_{max(numbers, default=0) + 1}"

    def model_view(self, stored: dict) -> dict:
        """What the model is told of a result. `shape`: its form and nothing of its cells. `rows`: also its first rows (only for
        synthetic data or with the person's agreement)."""
        view = {
            "result_id": stored["id"],
            "project_id": stored["project_id"],
            "rows": len(stored["rows"]),
            "columns": stored["columns"],
            "types": stored["types"],
            "truncated": stored["truncated"],
        }
        if self.privacy == ROWS:
            hidden = {i for i, c in enumerate(stored["columns"]) if importer.is_sensitive_name(c)}
            view["values"] = [["<masked>" if i in hidden else v for i, v in enumerate(row)] for row in stored["rows"][: self.model_rows]]
            if hidden:
                view["masked_columns"] = [stored["columns"][i] for i in sorted(hidden)]
            view["values_shown"] = len(view["values"])
        else:
            view["values"] = "hidden"
            view["note"] = (
                "The full result is shown to the person on their screen. You are not given its cells: refer to it by result_id, "
                "and do not state any figure you were not given."
            )
        return view

    def _result_index(self, project: Project) -> list[dict]:
        out = []
        for f in sorted(project.results.glob("r_*.json"), key=lambda p: int(p.stem[2:])):
            r = json.loads(f.read_text("utf-8"))
            out.append({"id": r["id"], "title": r["title"], "sql": r["sql"], "rows": len(r["rows"]), "columns": r["columns"], "created": r["created"]})
        return out

    def _results_to_place(self, project: Project) -> list[dict]:
        """The stored results as edit mode offers them: what each is and the kind of tile it makes, never a value."""
        out = []
        for entry in self._result_index(project):
            stored = self._load_result(project, entry["id"])
            numeric = any(dashboard.NUMERIC.match(t) for t in stored["types"])
            kind = "chart" if stored.get("chart") else "figure" if len(stored["rows"]) == 1 and numeric else "table"
            out.append({"result": entry["id"], "title": entry["title"], "kind": kind, "rows": entry["rows"], "columns": entry["columns"], "created": entry["created"]})
        return out

    # ---- the dashboard -------------------------------------------------------------------------------------------

    def _load_result(self, project: Project, result_id: str) -> dict:
        f = project.results / f"{result_id}.json"
        if not re.fullmatch(r"[rd]_\d+", str(result_id)) or not f.exists():
            raise ToolError(f"There is no result {result_id}: run a query first.")
        return json.loads(f.read_text("utf-8"))

    def dashboard(self, folder: str, tiles: list[dict] | None = None, remove: list[str] | None = None, replace: bool = False, title: str = "", board: str = "", pages: list[str] | None = None, paper: str = "") -> dict:
        """A dashboard of the project, changed by what is given (nothing: only read). `board` names it: none is the one changed
        last (made when a change finds none), `new` is another one. The answer is the layout, never a value."""
        project = self.ensure(folder)
        changes = bool(tiles or remove or replace or title or pages or paper)
        try:
            board_id = "" if board == "new" else board or dashboard.latest(project.meta)
            current = dashboard.read(project.meta, board_id) if board_id else dashboard.blank()
            if not changes and board != "new":
                return self._told(project, board_id, current)
            new, copies, gone = dashboard.change(current, tiles or [], remove or [], bool(replace), lambda i: self._load_result(project, i))
        except dashboard.DashboardError as problem:
            raise ToolError(str(problem)) from problem
        new = {**current, **new}
        if title:
            new["title"] = str(title)[:120]
        if pages:
            new["pages"] = dashboard._pages(pages, new["tiles"])
        if paper in dashboard.PAPERS:
            new["paper"] = paper
        if not board_id:
            board_id = dashboard.new_id(project.meta)
            new["created"] = datetime.now().isoformat(timespec="seconds")
        before = {t["id"]: t.get("data") for t in current["tiles"]}
        number = self._last_copy(project)
        for tile in new["tiles"]:
            stored = copies.get(tile["id"])
            if stored is None:
                continue
            data = before.get(tile["id"])
            if not data:
                number += 1
                data = f"d_{number}"
            tile["data"] = data
            self._copy_result(project, data, stored, tile["result"])
        dashboard.write(project.meta, board_id, new)
        for tile_id in gone:
            if before.get(tile_id):
                (project.results / f"{before[tile_id]}.json").unlink(missing_ok=True)
        self._audit(project, "dashboard", board=board_id, tiles=len(new["tiles"]), removed=len(gone))
        return self._told(project, board_id, new)

    def _told(self, project: Project, board_id: str, board: dict) -> dict:
        """A dashboard as it is answered: itself, and the ids and titles of the project's others."""
        others = [{"board": i, "title": dashboard.read(project.meta, i).get("title", "")} for i in dashboard.ids(project.meta)]
        return {"project_id": project.id, "board": board_id, "title": board.get("title", ""), "favorite": bool(board.get("favorite")), "updated": board.get("updated"), "pages": board.get("pages", [""]), "paper": board.get("paper", "white"), "tiles": board["tiles"], "boards": others}

    def _last_copy(self, project: Project) -> int:
        return max((int(p.stem[2:]) for p in project.results.glob("d_*.json") if p.stem[2:].isdigit()), default=0)

    def _copy_result(self, project: Project, data: str, stored: dict, source: str) -> None:
        (project.results / f"{data}.json").write_text(json.dumps({**stored, "id": data, "from": source}, ensure_ascii=False), "utf-8")

    def recompute_dashboard(self, folder: str, board: str = "") -> dict:
        """Runs again the query of every tile on the data as it is now. A tile whose query fails keeps what it showed, and is named."""
        project = self.ensure(folder)
        board_id = board or dashboard.latest(project.meta)
        tiles = dashboard.read(project.meta, board_id)["tiles"] if board_id else []
        done, problems = [], []
        for tile in (t for t in tiles if t.get("data")):
            try:
                stored = self._load_result(project, tile["data"])
                columns, types, rows, truncated = self._run(project, stored["sql"], MAX_STORED_ROWS)
            except ToolError as problem:
                problems.append({"tile": tile["id"], "title": tile["title"], "problem": str(problem)})
                continue
            stored.update(columns=columns, types=types, rows=rows, truncated=truncated, created=datetime.now().isoformat(timespec="seconds"))
            (project.results / f"{tile['data']}.json").write_text(json.dumps(stored, ensure_ascii=False), "utf-8")
            done.append(tile["id"])
        self._audit(project, "recompute_dashboard", board=board_id, tiles=len(done), failed=len(problems))
        return {"recomputed": done, "problems": problems}

    def app_dashboard(self, project_id: str, action: str = "read", **given) -> dict:
        """What the app's pages do with the dashboards (never the agent's tool): the project is named by its id, so that only a
        project the engine already knows can be reached. `read`, `change` (as the tool), `results` and `save` (edit mode), `recompute`,
        `create`, `rename`, `duplicate`, `delete`, `favorite`, each on the dashboard `board`; `list` gives them all.
        `locate` is the one that starts from a folder (the panel opened from a conversation): it gives a dashboard of a known
        project, else an empty one carrying the folder's id, and opens and imports nothing."""
        board = str(given.get("board") or "")
        if action == "list":
            return self._boards()
        if action == "locate":
            if not given.get("folder"):
                raise ToolError("No folder was named.")
            path = Path(given["folder"]).resolve()
            pid = Project(self.home, path).id
            if pid not in self._registry():
                return {"project_id": pid, "board": "", "title": "", "favorite": False, "tiles": [], "boards": []}
            folder = self._registry()[pid]
            meta = Path(folder) / ".analytics"
            # A dashboard that is no longer there gives the latest instead of a failure: it was deleted from the page.
            return self.dashboard(folder, board=board if board in dashboard.ids(meta) else "")
        folder = self._registry().get(str(project_id))
        if folder is None:
            raise ToolError("There is no such project.")
        if action == "read":
            return self.dashboard(folder, board=board)
        if action == "change":
            return self.dashboard(folder, given.get("tiles"), given.get("remove"), board=board)
        if action == "results":
            return {"results": self._results_to_place(self.ensure(folder))}
        if action == "recompute":
            report = self.recompute_dashboard(folder, board)
            return {**self.dashboard(folder, board=board), **report}
        project = self.ensure(folder)
        try:
            if action == "create":
                made = dashboard.blank(given.get("title", ""))
                made["created"] = datetime.now().isoformat(timespec="seconds")
                board_id = dashboard.new_id(project.meta)
                dashboard.write(project.meta, board_id, made)
                self._audit(project, "dashboard_created", board=board_id)
                return self._told(project, board_id, made)
            board_id = board or dashboard.latest(project.meta)
            current = dashboard.read(project.meta, board_id)
            if action == "save":
                force = bool(given.get("force"))
                if not force and given.get("base") != current["updated"]:
                    return {**self._told(project, board_id, current), "conflict": True}
                made, copies = dashboard.saved(current, given.get("title", ""), given.get("tiles") or [], force, lambda i: self._load_result(project, i), given.get("pages"))
                if given.get("paper") in dashboard.PAPERS:
                    made["paper"] = given["paper"]
                new = {**current, **made}
                number = self._last_copy(project)
                for tile in new["tiles"]:
                    if tile["id"] in copies:
                        number += 1
                        tile["data"] = f"d_{number}"
                        self._copy_result(project, tile["data"], copies[tile["id"]], tile["result"])
                dashboard.write(project.meta, board_id, new)
                kept = {t["id"] for t in new["tiles"]}
                for tile in current["tiles"]:
                    if tile["id"] not in kept and tile.get("data"):
                        (project.results / f"{tile['data']}.json").unlink(missing_ok=True)
            elif action == "rename":
                new = {**current, "title": str(given.get("title", "")).strip()[:120]}
                dashboard.write(project.meta, board_id, new)
            elif action == "favorite":
                new = {**current, "favorite": bool(given.get("favorite"))}
                dashboard.write(project.meta, board_id, new, touched=False)
            elif action == "duplicate":
                new = self._duplicate(project, current, given.get("title", ""))
                board_id = dashboard.new_id(project.meta)
                dashboard.write(project.meta, board_id, new)
            elif action == "delete":
                dashboard.remove(project.meta, board_id)
                for tile in current["tiles"]:
                    if tile.get("data"):
                        (project.results / f"{tile['data']}.json").unlink(missing_ok=True)
                self._audit(project, "dashboard_deleted", board=board_id)
                return {"project_id": project.id, "board": board_id, "deleted": True}
            else:
                raise ToolError(f"There is no dashboard action {action}.")
        except dashboard.DashboardError as problem:
            raise ToolError(str(problem)) from problem
        self._audit(project, f"dashboard_{action}", board=board_id, tiles=len(new["tiles"]))
        return self._told(project, board_id, new)

    def _duplicate(self, project: Project, board: dict, title: str) -> dict:
        """The same tiles in a new dashboard, each with its own copy of what it shows."""
        number = self._last_copy(project)
        tiles = []
        for tile in board["tiles"]:
            if not tile.get("data"):
                tiles.append(dict(tile))
                continue
            number += 1
            data = f"d_{number}"
            self._copy_result(project, data, self._load_result(project, tile["data"]), tile["result"])
            tiles.append({**tile, "data": data})
        name = str(title).strip()[:120] or board.get("title", "")
        return {"title": name, "favorite": False, "columns": dashboard.COLUMNS, "pages": list(board.get("pages", [""])), "paper": board.get("paper", "white"), "created": datetime.now().isoformat(timespec="seconds"), "tiles": tiles}

    def _boards(self) -> dict:
        """Every dashboard of every known project: its title and layout, never a value, and nothing is opened or imported. The
        projects come too, so that a dashboard can be made in one that has none."""
        found, projects = [], []
        for pid, folder in self._registry().items():
            meta = Path(folder) / ".analytics"
            if not meta.is_dir():
                continue  # a folder that is gone
            projects.append({"project_id": pid, "folder": folder})
            for board_id in dashboard.ids(meta):
                try:
                    board = dashboard.read(meta, board_id)
                    tiles = [{k: t[k] for k in ("id", "kind", "page", "x", "y", "w", "h")} for t in board["tiles"]]
                except (OSError, ValueError, KeyError, TypeError):
                    continue  # a file edited by hand into something else
                found.append(
                    {"project_id": pid, "board": board_id, "folder": folder, "title": board.get("title", ""), "favorite": bool(board["favorite"]), "tiles": tiles, "updated": board["updated"]}
                )
        return {"boards": sorted(found, key=lambda b: b["updated"], reverse=True), "projects": projects}

    def create_report(self, folder: str, title: str, fmt: str, sections: list[dict], filename: str = "") -> dict:
        """A Word, PowerPoint, Excel or PDF file from results already computed. The cells go from the stored results into the file
        without passing through the model; the model is told the path and what the file holds (counts), never its content."""
        project = self.ensure(folder)
        if not any(project.results.glob("r_*.json")):
            raise ToolError("Nothing is computed yet: run a query first.")
        try:
            made = reports.build(project.folder, project.results, title, fmt, sections, filename)
        except reports.ReportError as problem:
            raise ToolError(str(problem)) from problem
        self._audit(project, "report", path=made["path"], format=fmt, sections=len(sections))
        return made

    def list_results(self, folder: str) -> dict:
        return {"results": self._result_index(self.project(folder))}
