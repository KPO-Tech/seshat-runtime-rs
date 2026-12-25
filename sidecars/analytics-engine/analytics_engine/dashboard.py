"""The dashboards of a project (phase 33, 33.3c and 33.10a): tiles on a 24-column grid, each reading a stored result.

A dashboard is a file of the project (`.analytics/dashboards/b<N>.json`): titles, dates, ids and positions, never a value of the data.
A tile reads its own copy of its result (`results/d_N.json`, in the app's data folder), so that recomputing the dashboard never changes
what an earlier answer showed (`r_N`).
"""

from __future__ import annotations

import json
import math
import re
from datetime import datetime
from pathlib import Path

COLUMNS = 24
MAX_TILES = 24
MAX_HEIGHT = 24
SIZES = {"figure": (8, 4), "chart": (12, 8), "table": (24, 8)}
# Tiles that read no result: what the person or the agent writes around the figures (33.10c).
ELEMENTS = {"heading": (24, 2), "text": (12, 6), "divider": (24, 2)}
HEADINGS = ("small", "medium", "large")
BACKGROUNDS = ("solid", "transparent")
MAX_TEXT = 4000
# A page of 1280 by 720 holds this many rows; a dashboard has pages, shown one at a time.
PAGE_ROWS = 22
MAX_PAGES = 10
ALIGNS = ("left", "center", "right")
BORDERS = ("thin", "none")
# The page is white, as in Power BI and PowerPoint, unless the person keeps it dark.
PAPERS = ("white", "dark")
NUMERIC = re.compile(r"(U?(TINY|SMALL|BIG|HUGE)?INT|DOUBLE|FLOAT|DECIMAL|REAL)", re.I)


class DashboardError(Exception):
    pass


BOARD = re.compile(r"b([1-9]\d*)")


def directory(meta: Path) -> Path:
    return meta / "dashboards"


def path(meta: Path, board_id: str) -> Path:
    if not BOARD.fullmatch(str(board_id)):
        raise DashboardError(f"There is no dashboard {board_id}.")
    return directory(meta) / f"{board_id}.json"


def ids(meta: Path) -> list[str]:
    """The dashboards of the project. The single `dashboard.json` of before 33.10a becomes the first one, as it is."""
    folder = directory(meta)
    single, first = folder / "dashboard.json", folder / "b1.json"
    if single.exists() and not first.exists():
        single.replace(first)
    return sorted((f.stem for f in folder.glob("b*.json") if BOARD.fullmatch(f.stem)), key=lambda i: int(i[1:]))


def read(meta: Path, board_id: str) -> dict:
    f = path(meta, board_id)
    if not f.exists():
        raise DashboardError(f"There is no dashboard {board_id}.")
    board = json.loads(f.read_text("utf-8"))
    # Drawn on the 6 or 12 columns of before, with rows twice as high: the same picture on the finer grid.
    drawn = board.get("columns", 6)
    if drawn != COLUMNS:
        wider = COLUMNS // drawn
        for tile in board["tiles"]:
            tile.update(x=tile["x"] * wider, w=tile["w"] * wider, y=tile["y"] * 2, h=tile["h"] * 2)
        board["columns"] = COLUMNS
    if "pages" not in board:
        _paginate(board)
    for tile in board["tiles"]:
        tile.setdefault("page", 1)
    board.setdefault("favorite", False)
    board.setdefault("paper", "white")
    board.setdefault("updated", f.stat().st_mtime)
    return board


def _paginate(board: dict) -> None:
    """A dashboard of before the pages scrolled: what goes past a page's height begins the next one."""
    page, start = 1, 0
    for tile in sorted(board["tiles"], key=lambda t: (t["y"], t["x"])):
        if tile["y"] + tile["h"] - start > PAGE_ROWS and tile["y"] > start:
            page, start = page + 1, tile["y"]
        tile.update(y=tile["y"] - start, page=page)
    board["pages"] = [""] * page


def _pages(names: list, tiles: list[dict]) -> list[str]:
    """The names of the pages: as many as given, and as the tiles need."""
    names = [str(n or "").strip()[:60] for n in names][:MAX_PAGES]
    return names + [""] * (max([t.get("page", 1) for t in tiles] + [1]) - len(names))


def latest(meta: Path) -> str:
    """The dashboard changed last, "" when the project has none."""
    found = ids(meta)
    return max(found, key=lambda i: (read(meta, i)["updated"], int(i[1:]))) if found else ""


def write(meta: Path, board_id: str, board: dict, touched: bool = True) -> None:
    """Writes the dashboard; `touched` false keeps its date (a favourite is not a change of the dashboard)."""
    f = path(meta, board_id)
    f.parent.mkdir(parents=True, exist_ok=True)
    if touched:
        board["updated"] = datetime.now().timestamp()
    temporary = f.with_suffix(".tmp")
    temporary.write_text(json.dumps(board, indent=1, ensure_ascii=False), "utf-8")
    temporary.replace(f)


def new_id(meta: Path) -> str:
    """An id no dashboard of the project has had, the removed ones included."""
    ids(meta)  # the single file of before takes its place first
    used = [BOARD.fullmatch(f.stem) for f in [*directory(meta).glob("b*.json"), *directory(meta).glob("removed/b*.json")]]
    return f"b{max((int(m.group(1)) for m in used if m), default=0) + 1}"


def blank(title: str = "") -> dict:
    return {"title": str(title).strip()[:120], "favorite": False, "columns": COLUMNS, "paper": "white", "pages": [""], "tiles": []}


def remove(meta: Path, board_id: str) -> None:
    """The layout is kept aside, so a deletion made by mistake leaves what the dashboard was."""
    aside = directory(meta) / "removed"
    aside.mkdir(parents=True, exist_ok=True)
    path(meta, board_id).replace(aside / f"{board_id}.json")


def _free(tiles: list[dict], x: int, y: int, w: int, h: int) -> bool:
    return all(x + w <= t["x"] or t["x"] + t["w"] <= x or y + h <= t["y"] or t["y"] + t["h"] <= y for t in tiles)


def _on(tiles: list[dict], page: int) -> list[dict]:
    return [t for t in tiles if t.get("page", 1) == page]


def place(tiles: list[dict], w: int, h: int, x: int | None = None, y: int | None = None, page: int = 1) -> tuple[int, int, int]:
    """Where a tile goes: where it was asked to when that is free, else the first free place of that page from that row down, else
    on a following page."""
    if x is not None and y is not None and _free(_on(tiles, page), x, y, w, h):
        return x, y, page
    while True:
        there = _on(tiles, page)
        first = max(0, min(int(y or 0), PAGE_ROWS - math.ceil(h)))
        for row in range(first, max(first, PAGE_ROWS - math.ceil(h)) + 1):
            for column in range(COLUMNS - math.ceil(w) + 1):
                if _free(there, column, row, w, h):
                    return column, row, page
        if page >= MAX_PAGES:
            raise DashboardError(f"A dashboard has {MAX_PAGES} pages at most, and they are full.")
        page, y = page + 1, None


def arrange(board: dict, positions: list[dict]) -> dict:
    """The dashboard with tiles moved and resized by hand: places are free on the grid (parts of a column or row too), and a tile
    may stand over another, `z` saying which is in front."""
    tiles = {t["id"]: dict(t) for t in board["tiles"]}
    for spec in positions:
        tile = tiles.get(spec.get("id"))
        if tile is None:
            raise DashboardError(f"There is no tile {spec.get('id')}.")
        width = _length(spec, "w", 0.5, COLUMNS) or tile["w"]
        height = _length(spec, "h", 0.5, MAX_HEIGHT) or tile["h"]
        x = _length(spec, "x", 0, COLUMNS - width)
        y = _length(spec, "y", 0, 999)
        if spec.get("z") is not None:
            tile["z"] = _number(spec, "z", 0, 999)
        tile.update(x=min(tile["x"], COLUMNS - width) if x is None else x, y=tile["y"] if y is None else y, w=width, h=height)
        tile["page"] = _number(spec, "page", 1, MAX_PAGES) or tile.get("page", 1)
    placed = list(tiles.values())
    placed.sort(key=lambda t: (t.get("page", 1), t["y"], t["x"]))
    return {"title": board.get("title", ""), "tiles": placed}


def _look(tile: dict, spec: dict) -> None:
    """What a tile says and how it looks, when the entry names it."""
    if tile["kind"] == "heading":
        size = spec.get("size") or tile.get("size") or "medium"
        if size not in HEADINGS:
            raise DashboardError(f"The sizes of a heading are {', '.join(HEADINGS)}.")
        tile["size"] = size
    if tile["kind"] == "text" and ("text" in spec or "text" not in tile):
        tile["text"] = str(spec.get("text") or "")[:MAX_TEXT]
    if spec.get("background"):
        if spec["background"] not in BACKGROUNDS:
            raise DashboardError(f"The backgrounds of a tile are {', '.join(BACKGROUNDS)}.")
        tile["background"] = spec["background"]
    # How the person set its words and frame in the Format pane.
    for name in ("bold", "italic", "hideTitle"):
        if name in spec:
            tile[name] = bool(spec[name])
    for name, values in (("align", ALIGNS), ("border", BORDERS)):
        if spec.get(name):
            if spec[name] not in values:
                raise DashboardError(f"`{name}` of a tile is one of {', '.join(values)}.")
            tile[name] = spec[name]
    if spec.get("fontSize") is not None:
        tile["fontSize"] = _number(spec, "fontSize", 10, 72)


def saved(board: dict, title: str, specs: list[dict], force: bool, load, pages: list | None = None) -> tuple[dict, dict[str, dict]]:
    """The dashboard as the person saved it from edit mode, and the results its new tiles have to copy. The tiles named stay, where
    and as they say, those whose id begins with `new` are made, the others are gone. `force` writes over a dashboard changed
    meanwhile, where a tile of the draft may be there no more."""
    old = {t["id"]: t for t in board["tiles"]}
    highest = max((int(i[1:]) for i in old if i[1:].isdigit()), default=0)
    tiles, positions, copies = [], [], {}
    for spec in specs:
        tile_id = str(spec.get("id") or "")
        if tile_id in old:
            tile = dict(old[tile_id])
        elif tile_id.startswith("new"):
            # Made as the agent's tool makes one, on an empty board: its place is the draft's, set below with the others'.
            entry = {k: v for k, v in spec.items() if k not in ("id", "x", "y", "w", "h", "page")}
            made, copied, _ = change({"tiles": []}, [entry], [], False, load)
            highest += 1
            tile = {**made["tiles"][0], "id": f"t{highest}"}
            if copied:
                copies[tile["id"]] = next(iter(copied.values()))
        elif force:
            continue
        else:
            raise DashboardError(f"There is no tile {tile_id}.")
        _look(tile, spec)
        name = str(spec.get("title") or "").strip()[:120]
        if name:
            tile["title"] = name
        tiles.append(tile)
        positions.append({**spec, "id": tile["id"]})
    if len(tiles) > MAX_TILES:
        raise DashboardError(f"A dashboard holds {MAX_TILES} tiles at most.")
    made = arrange({"title": str(title).strip()[:120], "tiles": tiles}, positions)
    made["paper"] = board.get("paper", "white")
    made["pages"] = _pages(board.get("pages", []) if pages is None else pages, made["tiles"])
    return made, copies


def _number(spec: dict, name: str, low: int, high: int) -> int | None:
    value = spec.get(name)
    if value is None:
        return None
    try:
        return max(low, min(high, int(value)))
    except (TypeError, ValueError):
        raise DashboardError(f"`{name}` of a tile is a whole number.") from None


def _length(spec: dict, name: str, low: float, high: float) -> float | int | None:
    """A place or a size in grid units, which a hand may set between two lines."""
    value = spec.get(name)
    if value is None:
        return None
    try:
        made = round(max(low, min(high, float(value))), 4)
    except (TypeError, ValueError):
        raise DashboardError(f"`{name}` of a tile is a number.") from None
    return int(made) if made == int(made) else made


def _where(kept: list[dict], tile: dict, spec: dict, size: tuple[int, int]) -> tuple[int, int, int, int]:
    """The width, height and place of a tile the entry changes or makes."""
    # A tile already placed, whose entry says nothing of its place, stays there, over another one if the person put it so.
    if "x" in tile and size == (tile["w"], tile["h"]) and not any(spec.get(n) is not None for n in ("x", "y", "w", "h", "z", "page")):
        return tile["w"], tile["h"], tile["x"], tile["y"]
    # The page is the limit, for the agent as for the person's hand: nothing goes past its 24 columns or its 22 rows.
    width = _length(spec, "w", 0.5, COLUMNS) or size[0]
    height = min(_length(spec, "h", 0.5, PAGE_ROWS) or size[1], PAGE_ROWS)
    if tile.get("kind") == "text":
        height = max(height, 1.5)  # a lower box cuts its line of words
    x = _length(spec, "x", 0, COLUMNS - width)
    y = _length(spec, "y", 0, PAGE_ROWS - height)
    x = x if x is not None else (min(tile["x"], COLUMNS - width) if "x" in tile else None)
    y = y if y is not None else (min(tile["y"], PAGE_ROWS - height) if "y" in tile else None)
    page = _number(spec, "page", 1, MAX_PAGES) or tile.get("page", 1)
    # A `z` says the tile is meant to stand where asked, over another one.
    if spec.get("z") is not None:
        tile["z"] = _number(spec, "z", 0, 999)
        x, y = x or 0, y or 0
    else:
        x, y, page = place([t for t in kept if t["id"] != tile["id"]], width, height, x, y, page)
    tile["page"] = page
    return width, height, x, y


def _put(kept: list[dict], tile: dict, spec: dict, size: tuple[int, int]) -> None:
    width, height, x, y = _where(kept, tile, spec, size)
    tile.update(x=x, y=y, w=width, h=height)
    if tile not in kept:
        kept.append(tile)


def change(board: dict, tiles: list[dict], remove: list[str], replace: bool, load) -> tuple[dict, dict[str, dict], list[str]]:
    """The dashboard after the changes, without writing anything: the new board, the results each new or repointed tile has to copy
    (tile id -> stored result) and the ids of the tiles that are gone. `load` reads a stored result by id. One bad entry refuses all."""
    old = {t["id"]: t for t in board["tiles"]}
    kept = [] if replace else [dict(t) for t in board["tiles"]]
    for tile_id in remove:
        if tile_id not in old:
            raise DashboardError(f"There is no tile {tile_id}.")
    kept = [t for t in kept if t["id"] not in set(remove)]
    copies: dict[str, dict] = {}
    highest = max((int(i[1:]) for i in old if i[1:].isdigit()), default=0)
    for spec in tiles:
        if not isinstance(spec, dict):
            raise DashboardError("Each tile is an object.")
        tile_id = spec.get("id")
        if tile_id:
            tile = next((t for t in kept if t["id"] == tile_id), None)
            if tile is None:
                raise DashboardError(f"There is no tile {tile_id}.")
        else:
            highest += 1
            tile = {"id": f"t{highest}"}
        element = spec.get("kind") if spec.get("kind") in ELEMENTS else tile.get("kind") if tile.get("kind") in ELEMENTS else None
        if element:
            if tile.get("result") or spec.get("result"):
                raise DashboardError(f"A {element} reads no result.")
            resized = element != tile.get("kind")
            tile.update(kind=element, title=str(spec.get("title") or tile.get("title") or "")[:120])
            _look(tile, spec)
            _put(kept, tile, spec, ELEMENTS[element] if resized else (tile["w"], tile["h"]))
            continue
        source = spec.get("result") or tile.get("result")
        if not source:
            raise DashboardError("A new tile needs `result`, a result id such as r_3.")
        stored = load(source)
        kind = spec.get("kind") or tile.get("kind") or ("chart" if stored.get("chart") else "table")
        if kind not in SIZES:
            raise DashboardError(f"The kinds of tile are {', '.join(SIZES)}.")
        numeric = [c for c, t in zip(stored["columns"], stored["types"]) if NUMERIC.match(t)]
        if kind == "chart" and not numeric:
            raise DashboardError(f"The result {source} has no numeric column to draw.")
        column = spec.get("column") or (tile.get("column") if source == tile.get("result") else None)
        if kind == "figure":
            if not stored["rows"]:
                raise DashboardError(f"The result {source} has no row, so no figure.")
            column = column or (numeric[0] if numeric else stored["columns"][0])
            if column not in stored["columns"]:
                raise DashboardError(f"The result {source} has no column {column}; its columns are {', '.join(stored['columns'])}.")
        resized = kind != tile.get("kind")
        size = SIZES[kind] if resized else (tile["w"], tile["h"])
        width, height, x, y = _where(kept, tile, spec, size)
        if source != tile.get("result") or replace:
            copies[tile["id"]] = stored
        tile.update(kind=kind, result=source, title=str(spec.get("title") or tile.get("title") or stored.get("title") or source)[:120], x=x, y=y, w=width, h=height)
        if kind == "figure":
            tile["column"] = column
        else:
            tile.pop("column", None)
        _look(tile, spec)
        if tile not in kept:
            kept.append(tile)
    if len(kept) > MAX_TILES:
        raise DashboardError(f"A dashboard holds {MAX_TILES} tiles at most.")
    gone = [i for i in old if i not in {t["id"] for t in kept}]
    kept.sort(key=lambda t: (t["page"], t["y"], t["x"]))
    return {"title": board.get("title", ""), "paper": board.get("paper", "white"), "pages": _pages([] if replace else board.get("pages", []), kept), "tiles": kept}, copies, gone
