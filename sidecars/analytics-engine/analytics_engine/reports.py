"""Reports: a Word, PowerPoint or Excel file built from results already computed (phase 32, A6).

Why the engine builds them and not a skill's script: the full results live outside the project, out of the agent's reach, and in `shape`
mode the model has never seen a cell. A document needs the cells, so it is built here, from the stored results named by their ids; the
model gives the words (titles, text, which result goes where) and receives the path and the size of the file, nothing of its content.
Files go to `<project>/rapports/`.
"""

from __future__ import annotations

import io
import json
import re
import shutil
import subprocess
from pathlib import Path

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt  # noqa: E402
from matplotlib.ticker import MaxNLocator  # noqa: E402

FORMATS = ("docx", "pptx", "xlsx", "pdf")
MAX_TABLE_ROWS = 25
SLIDE_TABLE_ROWS = 16
NUMERIC = re.compile(r"^U?(TINY|SMALL|BIG|HUGE)?INT|DOUBLE|FLOAT|DECIMAL|REAL|NUMERIC", re.I)
BLUE, GREY = "#2f6fdb", "#5b6472"
PALETTE = (BLUE, "#f2994a", "#27ae60", "#9b51e0", "#eb5757", "#56ccf2")


class ReportError(Exception):
    pass


def _numeric(type_: str) -> bool:
    return bool(NUMERIC.search(type_))


def _fmt(value) -> str:
    if value is None:
        return ""
    if isinstance(value, float):
        whole, _, cents = f"{value:,.2f}".partition(".")
        cents = cents.rstrip("0")
        return whole.replace(",", " ") + (f",{cents}" if cents else "")
    if isinstance(value, int):
        return f"{value:,}".replace(",", " ")
    return str(value)


def label(name: str) -> str:
    """A column name as a heading: `cout_moyen` reads "Cout moyen", `taux_pct` reads "Taux (%)"."""
    words = str(name).replace("_", " ").strip()
    words = re.sub(r"\s*\bpct$", " (%)", words, flags=re.I).strip()
    return words[:1].upper() + words[1:]


def slug(text: str) -> str:
    plain = re.sub(r"[^a-z0-9]+", "-", text.lower().encode("ascii", "ignore").decode() or "rapport").strip("-")
    return plain or "rapport"


def chart_kind(result: dict, asked: str) -> str:
    """Which chart a result gets: what was asked when it fits, else the one its shape suggests ('' for none)."""
    columns, types, rows = result["columns"], result["types"], result["rows"]
    numeric = [i for i, t in enumerate(types) if _numeric(t)]
    labelled = bool(types) and not _numeric(types[0]) and len(numeric) >= 1 and len(columns) >= 2
    if asked == "none":
        return ""
    # A result that is already a chart is drawn as that chart: what the person saw is what the report shows.
    stored = _stored_chart(result)
    if stored:
        return stored[0]
    if asked == "hist" and numeric:
        return "hist"
    if asked == "box" and labelled:
        return "box"
    if asked == "bar" and labelled:
        return "bar"
    if labelled and 2 <= len(rows) <= 30:
        return "bar"
    if len(columns) == 1 and numeric and len(rows) >= 8:
        return "hist"
    if labelled and len(rows) > 30:
        return "box"
    return ""


def _stored_chart(result: dict) -> tuple[str, int, list[int]] | None:
    """The chart a result carries (made by the `chart` tool) as (kind, label column, value columns); None when it has none."""
    spec = result.get("chart") or {}
    columns = result["columns"]
    kind = {"bar": "bar", "line": "line", "histogram": "hist", "box": "box"}.get(spec.get("kind", ""))
    values = [columns.index(name) for name in spec.get("y") or [] if name in columns]
    if not kind or not values:
        return None
    x = columns.index(spec["x"]) if spec.get("x") in columns else 0
    return kind, x, values


def _number(value):
    return value if isinstance(value, (int, float)) else 0


def draw_chart(result: dict, kind: str, title: str = "") -> bytes | None:
    """A PNG of the result, drawn from its cells; None when the shape does not fit the kind."""
    columns, types, rows = result["columns"], result["types"], result["rows"]
    numeric = [i for i, t in enumerate(types) if _numeric(t)]
    stored = _stored_chart(result)
    if stored and stored[0] == kind:
        x, series = stored[1], stored[2]
    else:
        x = 0
        series = [i for i in numeric if i != 0][:1]
        if kind == "hist":
            series = numeric[:1]
    if not series or not rows:
        return None
    fig, ax = plt.subplots(figsize=(7.2, 3.6), dpi=150)
    try:
        labels = [str(r[x]) for r in rows]
        if kind == "bar":
            height = 0.8 / len(series)
            for n, at in enumerate(series):
                places = [i + (n - (len(series) - 1) / 2) * height for i in range(len(rows))]
                ax.barh(places, [_number(r[at]) for r in rows], height=height, color=PALETTE[n % len(PALETTE)], label=label(columns[at]))
            ax.set_yticks(range(len(rows)), labels)
            ax.invert_yaxis()
            ax.set_xlabel(label(columns[series[0]]) if len(series) == 1 else "")
        elif kind == "line":
            for n, at in enumerate(series):
                ax.plot(labels, [_number(r[at]) for r in rows], marker="o", color=PALETTE[n % len(PALETTE)], label=label(columns[at]))
            ax.set_ylabel(label(columns[series[0]]) if len(series) == 1 else "")
            ax.xaxis.set_major_locator(MaxNLocator(12, integer=True))
            plt.setp(ax.get_xticklabels(), rotation=35, ha="right")
        elif kind == "hist":
            values = [r[series[0]] for r in rows if isinstance(r[series[0]], (int, float))]
            if len(values) < 2:
                return None
            ax.hist(values, bins=min(30, max(5, int(len(values) ** 0.5))), color=BLUE, edgecolor="white")
            ax.set_xlabel(label(columns[series[0]]))
            ax.set_ylabel("Effectif")
        elif kind == "box":
            at = series[0]
            groups: dict[str, list[float]] = {}
            for r in rows:
                if isinstance(r[at], (int, float)):
                    groups.setdefault(str(r[x]), []).append(r[at])
            if not groups:
                return None
            ax.boxplot(list(groups.values()), tick_labels=list(groups.keys()), showmeans=True, patch_artist=True, boxprops={"facecolor": "#cfe0fb"}, medianprops={"color": BLUE})
            ax.set_ylabel(label(columns[at]))
            plt.setp(ax.get_xticklabels(), rotation=35, ha="right")
        else:
            return None
        if kind in ("bar", "line") and len(series) > 1:
            ax.legend(frameon=False, fontsize=9)
        if title:
            ax.set_title(title, fontsize=11, color=GREY)
        ax.spines[["top", "right"]].set_visible(False)
        fig.tight_layout()
        buffer = io.BytesIO()
        fig.savefig(buffer, format="png")
        return buffer.getvalue()
    finally:
        plt.close(fig)


def _shown(result: dict) -> list[list]:
    return result["rows"][:MAX_TABLE_ROWS]


WIDE_COLUMNS = 6  # a table of more columns than this gets a landscape page of its own


def _table_font(columns: int) -> float:
    """Smaller type for more columns, so that a header such as "Coût moyen par consultation" is not cut."""
    return 10.0 if columns <= 4 else 9.0 if columns <= 6 else 8.0 if columns <= 9 else 7.0


def _turn_page(doc, landscape: bool) -> None:
    """Starts a new section whose pages are landscape (or portrait again), margins kept."""
    from docx.enum.section import WD_ORIENT, WD_SECTION

    section = doc.add_section(WD_SECTION.NEW_PAGE)
    wanted = WD_ORIENT.LANDSCAPE if landscape else WD_ORIENT.PORTRAIT
    if section.orientation != wanted:
        section.orientation = wanted
        section.page_width, section.page_height = section.page_height, section.page_width


def build_docx(path: Path, title: str, sections: list[dict], results: dict[str, dict]) -> dict:
    from docx import Document
    from docx.shared import Inches, Pt, RGBColor

    doc = Document()
    doc.styles["Normal"].font.name = "Calibri"
    doc.styles["Normal"].font.size = Pt(11)
    doc.add_heading(title, level=0)
    figures = tables = 0
    for section in sections:
        if section.get("heading"):
            doc.add_heading(section["heading"], level=1)
        for paragraph in [p for p in (section.get("text") or "").split("\n\n") if p.strip()]:
            doc.add_paragraph(paragraph.strip())
        result = results.get(section.get("result"))
        if not result:
            continue
        kind = chart_kind(result, section.get("chart", "auto"))
        png = draw_chart(result, kind, section.get("caption") or result.get("title", "")) if kind else None
        if png:
            doc.add_picture(io.BytesIO(png), width=Inches(6.2))
            figures += 1
        if section.get("table", True) and result["rows"]:
            names, body = [label(c) for c in result["columns"]], _shown(result)
            if len(result["rows"]) == 1 and len(names) > 2:
                names, body = ["Indicateur", "Valeur"], [list(pair) for pair in zip(names, body[0])]
            wide = len(names) > WIDE_COLUMNS
            if wide:
                _turn_page(doc, landscape=True)
            table = doc.add_table(rows=1, cols=len(names))
            table.style = "Light Grid Accent 1"
            table.autofit = True
            size = Pt(_table_font(len(names)))
            for i, name in enumerate(names):
                table.rows[0].cells[i].text = name
            for row in body:
                cells = table.add_row().cells
                for i, value in enumerate(row):
                    cells[i].text = _fmt(value)
            for row in table.rows:
                for cell in row.cells:
                    for paragraph in cell.paragraphs:
                        for run in paragraph.runs:
                            run.font.size = size
            tables += 1
            if wide:
                _turn_page(doc, landscape=False)
            if len(result["rows"]) > MAX_TABLE_ROWS:
                note = doc.add_paragraph(f"{MAX_TABLE_ROWS} premières lignes sur {len(result['rows'])}.")
                note.runs[0].font.size = Pt(9)
                note.runs[0].font.color.rgb = RGBColor(0x5B, 0x64, 0x72)
        if section.get("caption"):
            caption = doc.add_paragraph(section["caption"])
            caption.runs[0].italic = True
    doc.save(path)
    return {"figures": figures, "tables": tables}


def _style_title(slide, Inches, Pt) -> None:
    """A left-aligned dark blue title with an accent bar: the default layout centres a small black one."""
    from pptx.dml.color import RGBColor
    from pptx.enum.shapes import MSO_SHAPE
    from pptx.enum.text import PP_ALIGN

    title = slide.shapes.title
    title.left, title.top, title.width, title.height = Inches(0.8), Inches(0.35), Inches(11.9), Inches(0.9)
    paragraph = title.text_frame.paragraphs[0]
    paragraph.alignment = PP_ALIGN.LEFT
    paragraph.font.size, paragraph.font.bold = Pt(30), True
    paragraph.font.color.rgb = RGBColor(0x1F, 0x3B, 0x73)
    bar = slide.shapes.add_shape(MSO_SHAPE.RECTANGLE, Inches(0.5), Inches(0.45), Inches(0.12), Inches(0.7))
    bar.fill.solid()
    bar.fill.fore_color.rgb = RGBColor(0x2F, 0x6F, 0xDB)
    bar.line.fill.background()


def build_pptx(path: Path, title: str, sections: list[dict], results: dict[str, dict]) -> dict:
    from pptx import Presentation
    from pptx.util import Inches, Pt

    deck = Presentation()
    deck.slide_width, deck.slide_height = Inches(13.333), Inches(7.5)
    cover = deck.slides.add_slide(deck.slide_layouts[0])
    cover.shapes.title.text = title
    if len(cover.placeholders) > 1:
        cover.placeholders[1].text = sections[0].get("text", "")[:120] if sections and not sections[0].get("result") and not sections[0].get("heading") else ""
    figures = tables = 0
    for section in sections:
        if not (section.get("heading") or section.get("result")):
            continue
        slide = deck.slides.add_slide(deck.slide_layouts[5])
        slide.shapes.title.text = section.get("heading") or results.get(section.get("result"), {}).get("title", "")
        _style_title(slide, Inches, Pt)
        top = Inches(1.5)
        text = (section.get("text") or "").strip()
        result = results.get(section.get("result"))
        if text:
            box = slide.shapes.add_textbox(Inches(0.6), top, Inches(12.1), Inches(1.1 if result else 4.5))
            box.text_frame.word_wrap = True
            box.text_frame.text = text[:600]
            for paragraph in box.text_frame.paragraphs:
                paragraph.font.size = Pt(18)
            top += Inches(1.2)
        if result:
            kind = chart_kind(result, section.get("chart", "auto"))
            png = draw_chart(result, kind, "") if kind else None
            if png:
                slide.shapes.add_picture(io.BytesIO(png), Inches(0.6), top, height=Inches(7.0) - top - Inches(0.2))
                figures += 1
            elif section.get("table", True) and result["rows"]:
                rows = _shown(result)[:SLIDE_TABLE_ROWS]
                # The rows share the height left on the slide: the type shrinks with them so twelve départements or more still fit.
                room = Inches(7.1) - top - (Inches(0.35) if len(result["rows"]) > len(rows) else 0)
                height = min(Inches(0.4), int(room / (len(rows) + 1)))
                size = Pt(14 if height >= Inches(0.36) else 12 if height >= Inches(0.3) else 10 if height >= Inches(0.26) else 9)
                grid = slide.shapes.add_table(len(rows) + 1, len(result["columns"]), Inches(0.6), top, Inches(12.1), height * (len(rows) + 1)).table
                for row_shape in grid.rows:
                    row_shape.height = height
                for i, name in enumerate(result["columns"]):
                    grid.cell(0, i).text = label(name)
                for r, row in enumerate(rows, start=1):
                    for i, value in enumerate(row):
                        grid.cell(r, i).text = _fmt(value)
                for row_cells in grid.rows:
                    for cell in row_cells.cells:
                        cell.margin_top = cell.margin_bottom = Inches(0.02)
                        for paragraph in cell.text_frame.paragraphs:
                            paragraph.font.size = size
                if len(result["rows"]) > len(rows):
                    note = slide.shapes.add_textbox(Inches(0.6), top + height * (len(rows) + 1) + Inches(0.05), Inches(12.1), Inches(0.3))
                    note.text_frame.text = f"{len(rows)} premières lignes sur {len(result['rows'])}."
                    note.text_frame.paragraphs[0].font.size = Pt(11)
                tables += 1
    deck.save(path)
    return {"figures": figures, "tables": tables, "slides": len(deck.slides)}


def build_xlsx(path: Path, title: str, sections: list[dict], results: dict[str, dict]) -> dict:
    from openpyxl import Workbook
    from openpyxl.styles import Font, PatternFill

    book = Workbook()
    book.remove(book.active)
    names: set[str] = set()
    for section in sections:
        result = results.get(section.get("result"))
        if not result:
            continue
        name = re.sub(r"[\[\]\*\?/\\:]", " ", section.get("heading") or result.get("title") or result["id"])[:28] or result["id"]
        while name in names:
            name = f"{name[:25]}_{len(names)}"
        names.add(name)
        sheet = book.create_sheet(name)
        sheet.append(result["columns"])
        for cell in sheet[1]:
            cell.font = Font(bold=True, color="FFFFFF")
            cell.fill = PatternFill("solid", fgColor="2F6FDB")
        for row in result["rows"]:
            sheet.append(row)
        for column in sheet.columns:
            sheet.column_dimensions[column[0].column_letter].width = min(40, max(10, max(len(_fmt(c.value)) for c in column[:200]) + 2))
        sheet.freeze_panes = "A2"
    if not book.sheetnames:
        raise ReportError("A workbook needs at least one section with a result.")
    book.save(path)
    return {"sheets": len(book.sheetnames)}


def to_pdf(docx_path: Path) -> Path:
    """A PDF from a Word file, by LibreOffice when the machine has it."""
    soffice = shutil.which("soffice") or shutil.which("libreoffice")
    if not soffice:
        for candidate in (r"C:\Program Files\LibreOffice\program\soffice.exe", r"C:\Program Files (x86)\LibreOffice\program\soffice.exe"):
            if Path(candidate).exists():
                soffice = candidate
    if not soffice:
        raise ReportError("A PDF needs LibreOffice on this machine, and it was not found. The Word file is made; open it in Word and save it as PDF.")
    out = docx_path.parent
    done = subprocess.run([soffice, "--headless", "--convert-to", "pdf", "--outdir", str(out), str(docx_path)], capture_output=True, timeout=180)
    pdf = docx_path.with_suffix(".pdf")
    if done.returncode != 0 or not pdf.exists():
        raise ReportError("LibreOffice could not make the PDF.")
    return pdf


def build(folder: Path, results_dir: Path, title: str, fmt: str, sections: list[dict], filename: str = "") -> dict:
    if fmt not in FORMATS:
        raise ReportError(f"Format {fmt!r}: choose one of {', '.join(FORMATS)}.")
    if not sections:
        raise ReportError("A report needs at least one section.")
    results: dict[str, dict] = {}
    for section in sections:
        rid = section.get("result")
        if rid and rid not in results:
            if not re.fullmatch(r"r_\d+", str(rid)):
                raise ReportError(f"{rid!r} is not a result id.")
            file = results_dir / f"{rid}.json"
            if not file.exists():
                raise ReportError(f"There is no result {rid}: call list_results.")
            results[rid] = json.loads(file.read_text("utf-8"))
    out_dir = folder / "rapports"
    out_dir.mkdir(parents=True, exist_ok=True)
    base = slug(filename or title)
    target = out_dir / f"{base}.{'docx' if fmt == 'pdf' else fmt}"
    builder = {"docx": build_docx, "pdf": build_docx, "pptx": build_pptx, "xlsx": build_xlsx}[fmt]
    summary = builder(target, title, sections, results)
    if fmt == "pdf":
        pdf = to_pdf(target)
        target.unlink(missing_ok=True)
        target = pdf
    return {"path": str(target), "format": fmt, "bytes": target.stat().st_size, **summary}
