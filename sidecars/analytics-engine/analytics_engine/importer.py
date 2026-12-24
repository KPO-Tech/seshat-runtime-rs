"""Reading CSV and Excel files the way a French-speaking office writes them.

Everything is read as text first and each column is typed afterwards, so that nothing is guessed from a few rows:
`;` or tab as separator, a decimal comma, `jj/mm/aaaa` dates, Windows-1252 text, `NA` / `N/A` / `-` for a missing value.
"""

from __future__ import annotations

import csv
import io
import re
import unicodedata
from pathlib import Path

import duckdb
import pandas as pd

MISSING = {"", "na", "n/a", "nan", "null", "none", "nd", "n.d.", "-", "--", "#n/a", "#n/d"}
_INT = re.compile(r"^[+-]?\d{1,18}$")
_FLOAT_DOT = re.compile(r"^[+-]?(\d+\.\d*|\.\d+|\d+)([eE][+-]?\d+)?$")
_FLOAT_COMMA = re.compile(r"^[+-]?(\d+,\d*|,\d+|\d+)$")
_DATE_DMY = re.compile(r"^(\d{1,2})[/.-](\d{1,2})[/.-](\d{4})$")
_DATE_ISO = re.compile(r"^(\d{4})-(\d{2})-(\d{2})([ T]\d{2}:\d{2}(:\d{2})?)?$")
_SENSITIVE = re.compile(
    r"(^|_)(nom|prenom|prenoms|name|surname|telephone|tel|phone|email|mail|adresse|address|naissance|birth|nip|npi|cip|"
    r"ifu|passeport|cni|contact|gps|latitude|longitude)($|_)"
)


class ImportProblem(Exception):
    """A file that cannot be read, said so the person (and the model) can act on it."""


def clean_name(name: str) -> str:
    """A column or table name that is safe to put in SQL: ASCII, lower case, underscores."""
    text = unicodedata.normalize("NFKD", str(name)).encode("ascii", "ignore").decode()
    text = re.sub(r"[^0-9a-zA-Z]+", "_", text).strip("_").lower()
    if not text:
        text = "col"
    if text[0].isdigit():
        text = "c_" + text
    return text


def unique_names(names: list[str]) -> list[str]:
    seen: dict[str, int] = {}
    out = []
    for raw in names:
        base = clean_name(raw)
        count = seen.get(base, 0)
        seen[base] = count + 1
        out.append(base if count == 0 else f"{base}_{count + 1}")
    return out


def is_sensitive_name(name: str) -> bool:
    """Columns that name a person or a place of a person: never shown as values to a model."""
    return bool(_SENSITIVE.search(name))


def _decode(raw: bytes) -> str:
    if raw.startswith(b"\xef\xbb\xbf"):
        raw = raw[3:]
    try:
        return raw.decode("utf-8")
    except UnicodeDecodeError:
        return raw.decode("cp1252", errors="replace")


def _delimiter(sample: str) -> str:
    try:
        return csv.Sniffer().sniff(sample, delimiters=";,\t|").delimiter
    except csv.Error:
        counts = {d: sample.count(d) for d in ";,\t|"}
        return max(counts, key=counts.get) if max(counts.values()) else ","


def _as_str_frame(rows: list[list[str]]) -> pd.DataFrame:
    if not rows:
        raise ImportProblem("the file is empty")
    width = max(len(r) for r in rows)
    padded = [r + [""] * (width - len(r)) for r in rows]
    header, body = padded[0], padded[1:]
    return pd.DataFrame(body, columns=unique_names([h.strip() for h in header]), dtype=object)


def _type_column(series: pd.Series) -> pd.Series:
    values = [None if v is None or str(v).strip().lower() in MISSING else str(v).strip() for v in series]
    present = [v for v in values if v is not None]
    text = pd.Series(values, dtype=object)
    if not present:
        return text
    if all(_INT.match(v) for v in present):
        return pd.to_numeric(text, errors="coerce").astype("Int64")
    if all(_FLOAT_DOT.match(v) or _INT.match(v) for v in present):
        return pd.to_numeric(text, errors="coerce")
    if all(_FLOAT_COMMA.match(v) or _INT.match(v) for v in present):
        return pd.to_numeric(pd.Series([None if v is None else v.replace(",", ".") for v in values], dtype=object), errors="coerce")
    if all(_DATE_DMY.match(v) for v in present):
        return pd.to_datetime(text, format="mixed", dayfirst=True, errors="coerce")
    if all(_DATE_ISO.match(v) for v in present):
        return pd.to_datetime(text, errors="coerce")
    return text


def type_frame(frame: pd.DataFrame) -> pd.DataFrame:
    return pd.DataFrame({c: _type_column(frame[c]) for c in frame.columns})


def read_csv(path: Path) -> pd.DataFrame:
    text = _decode(path.read_bytes())
    delim = _delimiter(text[:20000])
    rows = list(csv.reader(io.StringIO(text), delimiter=delim))
    rows = [r for r in rows if any(cell.strip() for cell in r)]
    return type_frame(_as_str_frame(rows))


def read_excel(path: Path, sheet: str | None = None) -> dict[str, pd.DataFrame]:
    try:
        book = pd.read_excel(path, sheet_name=sheet if sheet else None, header=None, dtype=object, engine="openpyxl")
    except Exception as problem:  # noqa: BLE001
        raise ImportProblem(f"{path.name} cannot be read as an Excel file: {problem}") from problem
    sheets = book if isinstance(book, dict) else {sheet: book}
    out = {}
    for name, raw in sheets.items():
        raw = raw.dropna(how="all")
        if raw.empty:
            continue
        rows = [["" if pd.isna(v) else (v.isoformat() if hasattr(v, "isoformat") else str(v)) for v in row] for row in raw.itertuples(index=False)]
        out[str(name)] = type_frame(_as_str_frame(rows))
    return out


def read_parquet(path: Path) -> pd.DataFrame:
    """A Parquet file with its own column types kept (DuckDB reads it natively); the names are made safe for SQL like the others."""
    con = duckdb.connect()
    try:
        frame = con.execute("SELECT * FROM read_parquet(?)", [str(path)]).df()
    except duckdb.Error as problem:
        raise ImportProblem(f"{path.name} cannot be read as a Parquet file: {problem}") from problem
    finally:
        con.close()
    frame.columns = unique_names([str(c) for c in frame.columns])
    return frame


# What a folder's files are read as: the suffixes the engine imports by itself.
SUFFIXES = {".csv", ".tsv", ".txt", ".xlsx", ".xlsm", ".parquet"}


def read_file(path: Path, sheet: str | None = None) -> dict[str, pd.DataFrame]:
    """A file as one frame per table: one for a CSV, one per sheet for a workbook."""
    if not path.is_file():
        raise ImportProblem(f"{path} does not exist")
    suffix = path.suffix.lower()
    if suffix in {".csv", ".tsv", ".txt"}:
        return {path.stem: read_csv(path)}
    if suffix in {".xlsx", ".xlsm"}:
        return read_excel(path, sheet)
    if suffix == ".parquet":
        return {path.stem: read_parquet(path)}
    raise ImportProblem(f"{path.name}: only CSV, Excel (.xlsx) and Parquet files are read for now")
