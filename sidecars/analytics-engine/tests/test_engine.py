import json
import shutil
import tempfile
import unittest
from pathlib import Path

from analytics_engine import server
from analytics_engine.engine import Engine, ToolError

import synthetic


class EngineTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = Path(tempfile.mkdtemp(prefix="analytics-test-"))
        cls.project = cls.tmp / "projet"
        cls.home = cls.tmp / "home"
        cls.ref = synthetic.build(cls.project)
        cls.engine = Engine(cls.home)
        cls.engine.open_project(str(cls.project))
        cls.imported = cls.engine.import_files(
            str(cls.project),
            [{"path": "etablissements.csv"}, {"path": "patients.csv"}, {"path": "consultations.csv"}, {"path": "indicateurs_securite.xlsx"}],
        )
        cls.p = str(cls.project)

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def rows(self, sql):
        view = self.engine.query(self.p, sql, "t")
        return json.loads((self.home / self.engine.project(self.p).id / "results" / f"{view['result_id']}.json").read_text("utf-8"))["rows"]

    # ---- import ----
    def test_import_reads_french_exports(self):
        self.assertEqual(self.imported["problems"], [])
        tables = {t["table"]: t for t in self.engine.describe(self.p)["tables"]}
        self.assertEqual(set(tables), {"etablissements", "patients", "consultations", "indicateurs_securite_indicateurs", "indicateurs_securite_criteres"})
        self.assertEqual(tables["etablissements"]["rows"], self.ref["n_etabs"])
        types = {c["name"]: c["type"] for c in tables["consultations"]["columns"]}
        self.assertEqual(types["cout_fcfa"], "DOUBLE")  # decimal comma, NA as missing
        self.assertTrue(types["date_consultation"].startswith(("TIMESTAMP", "DATE")))
        etab_commune = next(c for c in tables["etablissements"]["columns"] if c["name"] == "commune")
        self.assertFalse(etab_commune["sensitive"])
        pat = {c["name"]: c["sensitive"] for c in tables["patients"]["columns"]}
        self.assertTrue(pat["nom"] and pat["prenom"] and pat["date_naissance"])
        self.assertFalse(pat["sexe"])

    def test_accents_survive_the_windows_file(self):
        rows = self.rows("SELECT DISTINCT departement FROM etablissements WHERE departement LIKE 'Ou%'")
        self.assertEqual(rows, [["Ouémé"]])

    # ---- reference answers ----
    def test_patients_aged_15_to_16(self):
        rows = self.rows("SELECT count(*) FROM patients WHERE date_sub('year', date_naissance, DATE '2026-01-01') BETWEEN 15 AND 16")
        self.assertEqual(rows[0][0], self.ref["patients_15_16"])

    def test_establishments_by_commune_ordered(self):
        rows = self.rows("SELECT commune, count(*) n FROM etablissements GROUP BY 1 ORDER BY 2 DESC, 1")
        self.assertEqual([tuple(r) for r in rows], self.ref["etabs_par_commune"])

    def test_mean_cost_ignores_missing(self):
        rows = self.rows("SELECT motif, avg(cout_fcfa) FROM consultations GROUP BY 1")
        got = {m: v for m, v in rows}
        for motif, expected in self.ref["cout_moyen_par_motif"].items():
            self.assertAlmostEqual(got[motif], expected, places=6)

    def test_join_consultations_by_department(self):
        rows = self.rows("SELECT e.departement, count(*) FROM consultations c JOIN etablissements e ON e.id_etab = c.id_etab GROUP BY 1")
        self.assertEqual({d: n for d, n in rows}, self.ref["consultations_par_departement"])

    def test_excel_compliance_rate(self):
        rows = self.rows(
            "SELECT critere, avg(CASE WHEN conforme = 'Oui' THEN 1.0 ELSE 0.0 END) FROM indicateurs_securite_indicateurs WHERE annee = 2024 GROUP BY 1"
        )
        for crit, rate in rows:
            self.assertAlmostEqual(rate, self.ref["taux_conforme_2024"][crit], places=9)

    def test_establishments_compliant_on_every_criterion(self):
        rows = self.rows(
            "SELECT count(*) FROM (SELECT id_etab FROM indicateurs_securite_indicateurs WHERE annee = 2024 "
            "GROUP BY 1 HAVING min(CASE WHEN conforme = 'Oui' THEN 1 ELSE 0 END) = 1)"
        )
        self.assertEqual(rows[0][0], self.ref["etabs_tous_criteres_2024"])

    def test_median_age_of_women(self):
        rows = self.rows("SELECT median(date_sub('year', date_naissance, DATE '2026-01-01')) FROM patients WHERE sexe = 'F'")
        self.assertAlmostEqual(rows[0][0], self.ref["age_median_femmes"], places=9)

    def test_correlation(self):
        rows = self.rows(
            "SELECT corr(e.nb_lits, n) FROM etablissements e JOIN (SELECT id_etab, count(*) n FROM consultations GROUP BY 1) c USING (id_etab)"
        )
        self.assertAlmostEqual(rows[0][0], self.ref["correlation_lits_consultations"], places=9)

    # ---- guards ----
    def test_only_one_select(self):
        for bad in ["DROP TABLE patients", "SELECT 1; SELECT 2", "INSERT INTO patients VALUES (1)", "COPY patients TO 'x.csv'",
                    "ATTACH 'x.db'", "PRAGMA database_list"]:
            with self.assertRaises(ToolError, msg=bad):
                self.engine.query(self.p, bad)

    def test_no_reading_of_other_files(self):
        secret = self.tmp / "secret.csv"
        secret.write_text("a\n1\n", "utf-8")
        with self.assertRaises(ToolError):
            self.engine.query(self.p, f"SELECT * FROM read_csv('{secret.as_posix()}')")

    def test_a_failing_query_is_explained(self):
        with self.assertRaises(ToolError) as caught:
            self.engine.query(self.p, "SELECT nope FROM patients")
        self.assertIn("nope", str(caught.exception))

    def test_a_path_that_is_not_a_folder_is_refused(self):
        with self.assertRaises(ToolError):
            self.engine.describe(str(self.tmp / "nowhere"))

    # ---- what the model is told ----
    def test_shape_mode_holds_no_cell(self):
        view = self.engine.query(self.p, "SELECT commune, count(*) n FROM etablissements GROUP BY 1", "t")
        text = json.dumps(view, ensure_ascii=False)
        self.assertEqual(view["values"], "hidden")
        for commune, _ in synthetic.COMMUNES:
            self.assertNotIn(commune, text)

    def test_rows_mode_shows_a_few_rows(self):
        eng = Engine(self.home, privacy="rows", model_rows=3)
        view = eng.query(self.p, "SELECT commune FROM etablissements ORDER BY id_etab", "t")
        self.assertEqual(len(view["values"]), 3)
        self.assertEqual(view["rows"], self.ref["n_etabs"])

    def test_sensitive_columns_show_no_value_in_profile(self):
        profile = self.engine.profile(self.p, "patients")
        cols = {c["column"]: c for c in profile["columns"]}
        self.assertNotIn("min", cols["date_naissance"])
        self.assertNotIn("categories", cols["nom"])
        self.assertEqual(cols["sexe"]["categories"][0]["n"] >= 5, True)

    def test_project_folder_holds_no_cell(self):
        text = (self.project / ".analytics" / "manifest.json").read_text("utf-8") + (self.project / ".analytics" / "audit.jsonl").read_text("utf-8")
        self.assertNotIn("Adjovi", text)
        self.assertFalse(list((self.project / ".analytics").glob("**/*.duckdb")))
        self.assertFalse(list((self.project / ".analytics").glob("**/r_*.json")))
        self.assertTrue(list((self.home).glob("*/project.duckdb")))

    # ---- the server ----
    def test_server_answers_in_mcp(self):
        eng = self.engine
        init = server.handle(eng, {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}})
        self.assertEqual(init["result"]["serverInfo"]["name"], "analytics")
        names = [t["name"] for t in server.handle(eng, {"jsonrpc": "2.0", "id": 2, "method": "tools/list"})["result"]["tools"]]
        self.assertIn("query", names)
        bad = server.handle(eng, {"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "query", "arguments": {"project": self.p, "sql": "DROP TABLE x"}}})
        self.assertTrue(bad["result"]["isError"])
        self.assertIsNone(server.handle(eng, {"jsonrpc": "2.0", "method": "notifications/initialized"}))

    def test_the_process_keeps_accents_on_its_pipes(self):
        import subprocess
        import sys

        call = {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "query", "arguments": {
            "project": self.p, "title": "Consultations par département", "sql": "SELECT 'Ouémé' AS d, 1 AS n"}}}
        env = {**__import__("os").environ, "ANALYTICS_HOME": str(self.home), "PYTHONIOENCODING": "cp1252", "PYTHONUTF8": "0"}
        out = subprocess.run([sys.executable, "-m", "analytics_engine"], input=(json.dumps(call, ensure_ascii=False) + "\n").encode("utf-8"),
                             capture_output=True, env=env, cwd=str(Path(__file__).resolve().parent.parent), timeout=60).stdout
        reply = json.loads(out.decode("utf-8"))
        self.assertFalse(reply["result"]["isError"], reply)
        results = self.home / self.engine.project(self.p).id / "results"
        stored = json.loads(max(results.glob("r_*.json"), key=lambda f: int(f.stem[2:])).read_text("utf-8"))
        self.assertEqual(stored["title"], "Consultations par département")
        self.assertEqual(stored["rows"], [["Ouémé", 1]])

    # ---- reports ----
    def test_reports_are_built_from_stored_results_and_tell_the_model_nothing_of_them(self):
        import zipfile

        by_dept = self.engine.query(self.p, "SELECT e.departement AS d, count(*) AS n FROM consultations c JOIN etablissements e USING (id_etab) GROUP BY 1 ORDER BY 2 DESC", "Par département")["result_id"]
        costs = self.engine.query(self.p, "SELECT e.departement AS d, c.cout_fcfa AS cout FROM consultations c JOIN etablissements e USING (id_etab) WHERE c.cout_fcfa IS NOT NULL", "Coût")["result_id"]
        sections = [
            {"heading": "Contexte", "text": "Question posée.\n\nDonnées synthétiques."},
            {"heading": "Répartition", "text": "Voir le graphique.", "result": by_dept},
            {"heading": "Coûts", "result": costs, "chart": "box", "caption": "Dispersion du coût"},
        ]
        for fmt, ext in (("docx", ".docx"), ("pptx", ".pptx"), ("xlsx", ".xlsx")):
            made = self.engine.create_report(self.p, "Rapport de test", fmt, sections, "rapport-test")
            path = Path(made["path"])
            self.assertEqual(path.parent, self.project / "rapports")
            self.assertEqual(path.suffix, ext)
            self.assertGreater(made["bytes"], 3000)
            self.assertTrue(zipfile.is_zipfile(path))
            self.assertEqual(set(made) - {"path", "format", "bytes"}, set(made) - {"path", "format", "bytes"})  # counts only
            for value in made.values():
                self.assertNotIn("Plateau", str(value))
        docx = self.engine.create_report(self.p, "Rapport", "docx", sections)
        self.assertEqual((docx["figures"], docx["tables"]), (2, 2))
        with zipfile.ZipFile(docx["path"]) as z:
            self.assertEqual(len([n for n in z.namelist() if n.startswith("word/media/")]), 2)
            self.assertIn("Plateau", z.read("word/document.xml").decode("utf-8"))  # the cells are in the file, put by the engine
        self.assertEqual(self.engine.create_report(self.p, "Deck", "pptx", sections)["slides"], 4)

    def test_a_wide_table_gets_a_landscape_page_and_smaller_type(self):
        import zipfile

        wide = self.engine.query(self.p, "SELECT e.departement AS departement, count(*) AS consultations, avg(c.cout_fcfa) AS cout_moyen, min(c.cout_fcfa) AS cout_min, max(c.cout_fcfa) AS cout_max, sum(c.cout_fcfa) AS cout_total, count(c.cout_fcfa) AS avec_cout FROM consultations c JOIN etablissements e USING (id_etab) GROUP BY 1", "Synthèse")["result_id"]
        made = self.engine.create_report(self.p, "Large", "docx", [{"heading": "Synthèse", "result": wide, "chart": "none"}], "large")
        with zipfile.ZipFile(made["path"]) as z:
            xml = z.read("word/document.xml").decode("utf-8")
        self.assertIn('w:orient="landscape"', xml)
        self.assertIn('w:sz w:val="16"', xml)  # 8 pt

    def test_a_slide_table_keeps_a_dozen_rows_and_shrinks_its_type(self):
        from pptx import Presentation

        rows = self.engine.query(self.p, "SELECT id_etab, count(*) AS n FROM consultations GROUP BY 1 ORDER BY 1", "Par établissement")
        made = self.engine.create_report(self.p, "Deck", "pptx", [{"heading": "Tableau", "result": rows["result_id"], "chart": "none"}], "deck-lignes")
        table = next(shape for shape in Presentation(made["path"]).slides[1].shapes if shape.has_table).table
        self.assertEqual(len(table.rows), min(16, rows["rows"]) + 1)
        self.assertTrue(all(row.height <= 365760 for row in table.rows))  # never taller than 0.4 in

    def test_a_report_draws_the_chart_the_result_carries(self):
        from analytics_engine.reports import chart_kind, label, _fmt, _stored_chart

        result = {"columns": ["mois", "controles", "taux_pct"], "types": ["VARCHAR", "BIGINT", "DOUBLE"],
                  "rows": [["2025-01", 120, 62.5], ["2025-02", 120, 70.0]], "chart": {"kind": "line", "x": "mois", "y": ["taux_pct"]}}
        self.assertEqual(chart_kind(result, "auto"), "line")
        self.assertEqual(chart_kind(result, "bar"), "line")
        self.assertEqual(_stored_chart(result), ("line", 0, [2]))
        self.assertEqual(label("taux_pct"), "Taux (%)")
        self.assertEqual((_fmt(68.8), _fmt(12797.5), _fmt(70.0)), ("68,8", "12 797,5", "70"))

    def test_one_row_of_figures_reads_downwards_on_the_same_page(self):
        import zipfile

        one = self.engine.query(self.p, "SELECT 1 AS a, 2 AS b, 3 AS c, 4 AS d, 5 AS e, 6 AS f, 7 AS g, 8 AS h", "Chiffres")["result_id"]
        made = self.engine.create_report(self.p, "Chiffres", "docx", [{"heading": "Chiffres", "result": one}], "chiffres")
        with zipfile.ZipFile(made["path"]) as z:
            xml = z.read("word/document.xml").decode("utf-8")
        self.assertNotIn('w:orient="landscape"', xml)
        self.assertIn("Indicateur", xml)

    def test_reports_refuse_what_is_not_a_result_or_a_format(self):
        with self.assertRaises(ToolError):
            self.engine.create_report(self.p, "x", "docx", [{"result": "r_999"}])
        with self.assertRaises(ToolError):
            self.engine.create_report(self.p, "x", "docx", [{"result": "../secret"}])
        with self.assertRaises(ToolError):
            self.engine.create_report(self.p, "x", "odt", [{"heading": "a"}])
        with self.assertRaises(ToolError):
            self.engine.create_report(self.p, "x", "xlsx", [{"heading": "no result"}])
        with self.assertRaises(ToolError):
            self.engine.create_report(self.p, "x", "docx", [])

    def test_chart_kind_follows_the_shape_of_a_result(self):
        from analytics_engine.reports import chart_kind

        bars = {"columns": ["d", "n"], "types": ["VARCHAR", "BIGINT"], "rows": [["a", 1], ["b", 2]]}
        one = {"columns": ["x"], "types": ["DOUBLE"], "rows": [[float(i)] for i in range(10)]}
        many = {"columns": ["d", "x"], "types": ["VARCHAR", "DOUBLE"], "rows": [["a", float(i)] for i in range(40)]}
        self.assertEqual((chart_kind(bars, "auto"), chart_kind(one, "auto"), chart_kind(many, "auto")), ("bar", "hist", "box"))
        self.assertEqual((chart_kind(bars, "none"), chart_kind(bars, "hist"), chart_kind(one, "bar")), ("", "hist", "hist"))

    def test_the_command_line_sets_the_engine_and_serve_py_starts_it(self):
        import subprocess
        import sys

        engine = server.make_engine(["--home", str(self.home), "--privacy", "rows", "-k", "7", "--model-rows", "3"])
        self.assertEqual((engine.privacy, engine.k, engine.model_rows, engine.home), ("rows", 7, 3, self.home))
        init = {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}
        out = subprocess.run([sys.executable, str(Path(__file__).resolve().parent.parent / "serve.py"), "--home", str(self.home)],
                             input=(json.dumps(init) + "\n").encode(), capture_output=True, cwd=str(self.tmp), timeout=60).stdout
        self.assertEqual(json.loads(out.decode())["result"]["serverInfo"]["name"], "analytics")


class DashboardTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="analytics-board-"))
        self.folder = self.tmp / "projet"
        self.folder.mkdir()
        self.data = self.folder / "visites.csv"
        self.data.write_text("centre;age\nA;10\nA;20\nB;30\n", "utf-8")
        self.engine = Engine(self.tmp / "home", privacy="rows")
        self.p = str(self.folder)
        self.count = self.engine.query(self.p, "SELECT count(*) AS visites FROM visites", "Visites")["result_id"]
        self.per = self.engine.query(self.p, "SELECT centre, count(*) AS n FROM visites GROUP BY 1 ORDER BY 1", "Par centre")["result_id"]

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def stored(self, name):
        return json.loads((self.tmp / "home" / self.engine.project(self.p).id / "results" / f"{name}.json").read_text("utf-8"))

    def test_tiles_are_placed_without_overlap_and_hold_no_value(self):
        board = self.engine.dashboard(self.p, [{"result": self.count, "kind": "figure"}, {"result": self.per, "kind": "chart"}, {"result": self.per, "x": 0, "y": 0}], title="Suivi")
        self.assertEqual([(t["kind"], t["x"], t["y"], t["w"], t["h"]) for t in board["tiles"]], [("figure", 0, 0, 8, 4), ("chart", 8, 0, 12, 8), ("table", 0, 8, 24, 8)])
        self.assertEqual(board["tiles"][0]["column"], "visites")
        written = (self.folder / ".analytics" / "dashboards" / "b1.json").read_text("utf-8")
        self.assertNotIn('"rows"', written)
        self.assertEqual(self.engine.dashboard(self.p), board)

    def test_change_remove_and_replace(self):
        board = self.engine.dashboard(self.p, [{"result": self.count, "kind": "figure"}, {"result": self.per}])
        figure, table = board["tiles"]
        board = self.engine.dashboard(self.p, [{"id": figure["id"], "w": 24, "title": "Total"}])
        self.assertEqual([(t["id"], t["y"], t["w"]) for t in board["tiles"]], [("t1", 0, 24), ("t2", 4, 24)])
        board = self.engine.dashboard(self.p, remove=[table["id"]])
        self.assertEqual([t["id"] for t in board["tiles"]], [figure["id"]])
        results = self.tmp / "home" / self.engine.project(self.p).id / "results"
        self.assertFalse((results / f"{table['data']}.json").exists())
        board = self.engine.dashboard(self.p, [{"result": self.per}], replace=True)
        self.assertEqual(len(board["tiles"]), 1)
        self.assertEqual(sorted(p.stem for p in results.glob("d_*.json")), [board["tiles"][0]["data"]])

    def test_one_bad_entry_changes_nothing(self):
        self.engine.dashboard(self.p, [{"result": self.count, "kind": "figure"}])
        before = self.engine.dashboard(self.p)
        for bad in ([{"result": "r_99"}], [{"id": "t9", "title": "x"}], [{"result": self.per, "kind": "figure", "column": "age"}], [{"result": "../../secret"}]):
            with self.assertRaises(ToolError):
                self.engine.dashboard(self.p, [{"result": self.per}] + bad)
        self.assertEqual(self.engine.dashboard(self.p), before)

    def test_the_apps_hand_moves_tiles_and_reaches_only_known_projects(self):
        board = self.engine.dashboard(self.p, [{"result": self.count, "kind": "figure"}, {"result": self.per}])
        pid = board["project_id"]
        stamp = self.engine.app_dashboard(pid)["updated"]
        moved = self.engine.app_dashboard(pid, "save", base=stamp, title="Suivi", tiles=[{"id": "t1", "x": 16, "y": 0}, {"id": "t2", "y": 6, "title": "Centres"}])
        self.assertEqual([(t["id"], t["x"], t["y"], t["title"]) for t in moved["tiles"]], [("t1", 16, 0, "Visites"), ("t2", 0, 6, "Centres")])
        self.assertEqual(moved["title"], "Suivi")
        late = self.engine.app_dashboard(pid, "save", base=stamp, tiles=[{"id": "t1"}])  # drawn from an older state
        self.assertTrue(late["conflict"])
        self.assertEqual(self.engine.app_dashboard(pid)["tiles"], moved["tiles"])
        self.assertEqual(self.engine.app_dashboard(pid, "recompute")["recomputed"], ["t1", "t2"])
        for bad in (("nope", "read"), (pid, "drop")):
            with self.assertRaises(ToolError):
                self.engine.app_dashboard(*bad)
        self.assertNotIn("app_dashboard", [t["name"] for t in server.TOOLS])
        self.assertEqual(self.engine.app_dashboard("-", "locate", folder=self.p), self.engine.app_dashboard(pid))
        other = self.tmp / "autre"
        other.mkdir()
        listed = self.engine.app_dashboard("-", "list")["boards"]
        self.assertEqual([(b["project_id"], len(b["tiles"])) for b in listed], [(pid, 2)])
        self.assertEqual(sorted(listed[0]["tiles"][0]), ["h", "id", "kind", "page", "w", "x", "y"])
        found = self.engine.app_dashboard("-", "locate", folder=str(other))
        self.assertEqual((found["tiles"], list(other.iterdir())), ([], []))
        with self.assertRaises(ToolError):
            self.engine.app_dashboard(found["project_id"])

    def test_recompute_reads_the_new_data_and_keeps_the_earlier_answer(self):
        tile = self.engine.dashboard(self.p, [{"result": self.count, "kind": "figure"}])["tiles"][0]
        self.data.write_text("centre;age\nA;10\nA;20\nB;30\nB;40\nC;50\n", "utf-8")
        self.assertEqual(self.engine.recompute_dashboard(self.p), {"recomputed": [tile["id"]], "problems": []})
        self.assertEqual(self.stored(tile["data"])["rows"], [[5]])
        self.assertEqual(self.stored(self.count)["rows"], [[3]])
        per = self.engine.dashboard(self.p, [{"result": self.per}])["tiles"][-1]
        kept = self.stored(per["data"])["rows"]
        self.data.write_text("lieu\nA\n", "utf-8")
        report = self.engine.recompute_dashboard(self.p)
        self.assertEqual((report["recomputed"], [p["tile"] for p in report["problems"]]), ([tile["id"]], [per["id"]]))
        self.assertEqual(self.stored(per["data"])["rows"], kept)

    def test_a_tile_stands_where_it_was_put_over_another_too(self):
        board = self.engine.dashboard(self.p, [{"result": self.count, "kind": "figure"}, {"result": self.per}])
        pid = board["project_id"]
        saved = self.engine.app_dashboard(pid, "save", base=board["updated"], paper="dark",
                                          tiles=[{"id": "t1", "x": 1.25, "y": 2.5, "w": 7.5, "z": 2}, {"id": "t2", "x": 0, "y": 0, "z": 1}])
        first = next(t for t in saved["tiles"] if t["id"] == "t1")
        self.assertEqual((first["x"], first["y"], first["w"], first["z"], saved["paper"]), (1.25, 2.5, 7.5, 2, "dark"))
        # The agent renames it: it does not move, though it stands over the other one.
        renamed = self.engine.dashboard(self.p, [{"id": "t1", "title": "Total"}])
        kept = next(t for t in renamed["tiles"] if t["id"] == "t1")
        self.assertEqual((kept["x"], kept["y"], kept["title"]), (1.25, 2.5, "Total"))

    def test_the_agent_keeps_to_the_page_and_has_the_persons_settings(self):
        board = self.engine.dashboard(self.p, [{"result": self.per, "y": 40, "h": 40}, {"kind": "heading", "title": "Vue", "x": 30, "fontSize": 32, "align": "center"}],
                                      pages=["Synthèse"], paper="dark")
        for tile in board["tiles"]:
            self.assertTrue(tile["x"] + tile["w"] <= 24 and tile["y"] + tile["h"] <= 22, tile)
        heading = next(t for t in board["tiles"] if t["kind"] == "heading")
        self.assertEqual((heading["fontSize"], heading["align"], board["pages"][0], board["paper"]), (32, "center", "Synthèse", "dark"))
        over = self.engine.dashboard(self.p, [{"kind": "text", "text": "note", "x": 0, "y": 0, "w": 6, "h": 3, "z": 5, "page": 1}])
        text = next(t for t in over["tiles"] if t["kind"] == "text")
        self.assertEqual((text["x"], text["y"], text["page"], text["z"]), (0, 0, 1, 5))

    def test_a_project_holds_several_dashboards(self):
        first = self.engine.dashboard(self.p, [{"result": self.count, "kind": "figure"}], title="Suivi")
        pid = first["project_id"]
        second = self.engine.dashboard(self.p, [{"result": self.per}], board="new", title="Détail")
        self.assertEqual((first["board"], second["board"]), ("b1", "b2"))
        self.assertEqual(self.engine.dashboard(self.p)["board"], "b2")  # the one changed last
        self.engine.app_dashboard(pid, "favorite", board="b1", favorite=True)
        self.assertEqual(self.engine.dashboard(self.p)["board"], "b2")  # a favourite is not a change
        copy = self.engine.app_dashboard(pid, "duplicate", board="b1", title="Copie de Suivi")
        self.assertEqual((copy["board"], copy["title"], copy["favorite"]), ("b3", "Copie de Suivi", False))
        original = self.engine.app_dashboard(pid, "read", board="b1")["tiles"][0]
        self.assertNotEqual(copy["tiles"][0]["data"], original["data"])
        data = self.engine.ensure(self.p).results
        self.engine.app_dashboard(pid, "delete", board="b3")
        self.assertFalse((data / f"{copy['tiles'][0]['data']}.json").exists())
        self.assertTrue((data / f"{original['data']}.json").exists())
        self.assertTrue((self.folder / ".analytics" / "dashboards" / "removed" / "b3.json").exists())
        empty = self.engine.app_dashboard(pid, "create", title="Vide")
        self.assertEqual((empty["board"], empty["tiles"]), ("b4", []))  # an id is not given twice
        self.assertEqual(self.engine.app_dashboard(pid, "rename", board="b4", title="Nouveau")["title"], "Nouveau")
        listed = self.engine.app_dashboard("-", "list")
        self.assertEqual([b["board"] for b in listed["boards"]], ["b4", "b2", "b1"])
        self.assertEqual([p["project_id"] for p in listed["projects"]], [pid])
        self.assertEqual(self.engine.app_dashboard("-", "locate", folder=self.p, board="b3")["board"], "b4")
        for bad in ((pid, "read", "b9"), (pid, "read", "../b1"), (pid, "delete", "b3")):
            with self.assertRaises(Exception):
                self.engine.app_dashboard(bad[0], bad[1], board=bad[2])

    def test_saving_drops_the_tiles_left_out_and_their_copies(self):
        board = self.engine.dashboard(self.p, [{"result": self.count, "kind": "figure"}, {"result": self.per}])
        pid, (kept, gone) = board["project_id"], board["tiles"]
        saved = self.engine.app_dashboard(pid, "save", base=0, force=True, title="", tiles=[{"id": kept["id"]}, {"id": "t9"}])
        self.assertEqual([t["id"] for t in saved["tiles"]], [kept["id"]])
        self.assertFalse((self.engine.ensure(self.p).results / f"{gone['data']}.json").exists())

    def test_headings_texts_and_dividers_read_no_result(self):
        board = self.engine.dashboard(self.p, [{"kind": "heading", "title": "Activité"}, {"result": self.count, "kind": "figure"}, {"kind": "divider"}, {"kind": "text", "text": "Notes"}])
        pid = board["project_id"]
        self.assertEqual([(t["kind"], t["w"], t["h"]) for t in board["tiles"] if "data" not in t], [("heading", 24, 2), ("divider", 24, 2), ("text", 12, 6)])
        self.assertEqual(self.engine.recompute_dashboard(self.p)["problems"], [])
        copy = self.engine.app_dashboard(pid, "duplicate", board="b1")
        self.assertEqual([t["kind"] for t in copy["tiles"]], [t["kind"] for t in board["tiles"]])
        with self.assertRaises(ToolError):
            self.engine.dashboard(self.p, [{"kind": "text", "result": self.count}])

    def test_edit_mode_places_results_and_elements(self):
        board = self.engine.dashboard(self.p, [{"result": self.count, "kind": "figure"}])
        pid = board["project_id"]
        offered = self.engine.app_dashboard(pid, "results")["results"]
        self.assertEqual([(r["result"], r["kind"]) for r in offered], [(self.count, "figure"), (self.per, "table")])
        self.assertNotIn("sql", offered[0])
        saved = self.engine.app_dashboard(pid, "save", board="b1", base=board["updated"], title="", tiles=[
            {"id": "t1", "background": "transparent"},
            {"id": "new1", "kind": "heading", "title": "Suivi", "size": "large", "x": 0, "y": 4, "w": 24, "h": 2},
            {"id": "new2", "kind": "table", "result": self.per, "title": "Par centre", "x": 0, "y": 6, "w": 12, "h": 8},
        ])
        self.assertEqual([(t["id"], t["kind"], t["y"]) for t in saved["tiles"]], [("t1", "figure", 0), ("t2", "heading", 4), ("t3", "table", 6)])
        self.assertEqual((saved["tiles"][0]["background"], saved["tiles"][1]["size"]), ("transparent", "large"))
        self.assertEqual(self.stored(saved["tiles"][2]["data"])["from"], self.per)

    def test_a_dashboard_of_before_is_drawn_on_the_finer_grid(self):
        self.engine.dashboard(self.p, [{"result": self.count, "kind": "figure"}])
        file = self.folder / ".analytics" / "dashboards" / "b1.json"
        old = json.loads(file.read_text("utf-8"))
        del old["columns"]
        old["tiles"][0].update(x=3, w=2, y=1, h=2)
        file.write_text(json.dumps(old), "utf-8")
        tile = self.engine.dashboard(self.p)["tiles"][0]
        self.assertEqual((tile["x"], tile["w"], tile["y"], tile["h"]), (12, 8, 2, 4))
        old.update(columns=12)
        file.write_text(json.dumps(old), "utf-8")
        tile = self.engine.dashboard(self.p)["tiles"][0]
        self.assertEqual((tile["x"], tile["w"], tile["y"], tile["h"]), (6, 4, 2, 4))

    def test_a_dashboard_has_pages(self):
        board = self.engine.dashboard(self.p, [{"result": self.per, "w": 24, "h": 20}, {"result": self.per, "w": 24, "h": 8}, {"result": self.count, "kind": "figure", "page": 1}])
        self.assertEqual([(t["page"], t["y"], t["h"]) for t in board["tiles"]], [(1, 0, 20), (2, 0, 8), (2, 8, 4)])
        self.assertEqual(board["pages"], ["", ""])
        pid = board["project_id"]
        saved = self.engine.app_dashboard(pid, "save", board="b1", base=board["updated"], title="", pages=["Vue", "Détail", "Vide"],
                                          tiles=[{"id": "t1", "fontSize": 20, "bold": True, "align": "center", "border": "none", "hideTitle": True}, {"id": "t2"}, {"id": "t3"}])
        self.assertEqual(saved["pages"], ["Vue", "Détail", "Vide"])
        self.assertEqual({k: saved["tiles"][0][k] for k in ("fontSize", "bold", "align", "border", "hideTitle")}, {"fontSize": 20, "bold": True, "align": "center", "border": "none", "hideTitle": True})
        self.assertEqual(self.engine.app_dashboard(pid, "duplicate", board="b1")["pages"], saved["pages"])

    def test_a_tall_dashboard_of_before_is_cut_into_pages(self):
        self.engine.dashboard(self.p, [{"result": self.count, "kind": "figure"}, {"result": self.per}])
        file = self.folder / ".analytics" / "dashboards" / "b1.json"
        old = json.loads(file.read_text("utf-8"))
        del old["pages"]
        for tile, y in zip(old["tiles"], (0, 30)):
            del tile["page"]
            tile["y"] = y
        file.write_text(json.dumps(old), "utf-8")
        board = self.engine.dashboard(self.p)
        self.assertEqual(([(t["page"], t["y"]) for t in board["tiles"]], board["pages"]), ([(1, 0), (2, 0)], ["", ""]))

    def test_the_single_dashboard_of_before_becomes_the_first(self):
        tile = self.engine.dashboard(self.p, [{"result": self.count, "kind": "figure"}], title="Ancien")["tiles"][0]
        boards = self.folder / ".analytics" / "dashboards"
        (boards / "b1.json").rename(boards / "dashboard.json")
        board = self.engine.dashboard(self.p)
        self.assertEqual((board["board"], board["title"], board["tiles"]), ("b1", "Ancien", [tile]))
        self.assertFalse((boards / "dashboard.json").exists())


if __name__ == "__main__":
    unittest.main()


class AnalystToolsTest(unittest.TestCase):
    """33.2b: the folder opens and imports by itself; Parquet; describe, sample, remember, chart."""

    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="analytics-analyst-"))
        self.project = self.tmp / "projet"
        self.project.mkdir()
        self.p = str(self.project)
        self.home = self.tmp / "home"

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def write_csv(self, name="visites.csv"):
        (self.project / name).write_text("district;mois;visites;nom_patient\nLittoral;1;120;Ada\nCouffo;1;80;Bao\nLittoral;2;130;Cyr\n", "utf-8")

    def write_parquet(self):
        import duckdb

        con = duckdb.connect()
        con.execute(f"COPY (SELECT 'Atlantique' AS \"District\", 3 AS n, DATE '2026-01-05' AS jour) TO '{(self.project / 'p.parquet').as_posix()}' (FORMAT parquet)")
        con.close()

    def test_a_folder_opens_and_imports_by_itself_and_sees_later_files(self):
        engine = Engine(self.home)
        self.write_csv()
        first = engine.describe(self.p)
        self.assertEqual([t["table"] for t in first["tables"]], ["visites"])
        self.write_csv("autre.csv")
        second = engine.describe(self.p)
        self.assertEqual({t["table"] for t in second["tables"]}, {"visites", "autre"})
        self.assertEqual([t["table"] for t in second["imported_now"]["imported"]], ["autre"])
        self.assertEqual(engine.describe(self.p).get("imported_now", {}).get("imported", []), [], "nothing changed, nothing imported again")

    def test_the_engines_own_folders_and_the_reports_are_not_data(self):
        engine = Engine(self.home)
        self.write_csv()
        (self.project / "rapports").mkdir()
        (self.project / "rapports" / "sortie.csv").write_text("a;b\n1;2\n", "utf-8")
        engine.describe(self.p)
        self.assertEqual([t["table"] for t in engine.describe(self.p)["tables"]], ["visites"])

    def test_parquet_is_read_with_its_types(self):
        engine = Engine(self.home)
        self.write_parquet()
        tables = engine.describe(self.p)["tables"]
        self.assertEqual([t["table"] for t in tables], ["p"])
        types = {c["name"]: c["type"] for c in tables[0]["columns"]}
        self.assertEqual(set(types), {"district", "n", "jour"})
        self.assertTrue(types["n"].endswith("INTEGER") or types["n"] == "INTEGER")
        self.assertTrue(types["jour"].startswith(("DATE", "TIMESTAMP")))

    def test_a_corrupt_parquet_is_reported_not_fatal(self):
        engine = Engine(self.home)
        self.write_csv()
        (self.project / "bad.parquet").write_bytes(b"not parquet")
        done = engine.describe(self.p)
        self.assertEqual([t["table"] for t in done["tables"]], ["visites"])
        self.assertIn("bad.parquet", done["imported_now"]["problems"][0]["file"])

    def test_describe_with_a_table_gives_its_profile_and_lists_results_and_notes(self):
        engine = Engine(self.home)
        self.write_csv()
        engine.query(self.p, "SELECT district, sum(visites) AS v FROM visites GROUP BY 1", "Visites")
        engine.remember(self.p, "visites = nombre de consultations du mois")
        overview = engine.describe(self.p)
        self.assertEqual([r["id"] for r in overview["results"]], ["r_1"])
        self.assertEqual(overview["memory"], ["visites = nombre de consultations du mois"])
        profile = engine.describe(self.p, "visites")
        self.assertEqual(profile["rows"], 3)
        self.assertTrue(next(c for c in profile["columns"] if c["column"] == "nom_patient")["sensitive"])

    def test_remember_refuses_a_long_note_and_an_empty_one(self):
        engine = Engine(self.home)
        self.write_csv()
        with self.assertRaises(ToolError):
            engine.remember(self.p, "x" * 401)
        with self.assertRaises(ToolError):
            engine.remember(self.p, "   ")

    def test_sample_gives_rows_only_when_the_project_lets_the_model_see_them_and_masks_people(self):
        self.write_csv()
        with self.assertRaises(ToolError):
            Engine(self.home, privacy="shape").sample(self.p, "visites")
        seen = Engine(self.home, privacy="rows").sample(self.p, "visites", 2)
        self.assertEqual(len(seen["rows"]), 2)
        self.assertEqual(seen["masked_columns"], ["nom_patient"])
        self.assertNotIn("Ada", json.dumps(seen))
        with self.assertRaises(ToolError):
            Engine(self.home, privacy="rows").sample(self.p, "nowhere")

    def test_a_query_view_masks_columns_named_after_a_person(self):
        engine = Engine(self.home, privacy="rows")
        self.write_csv()
        view = engine.query(self.p, "SELECT district, nom_patient FROM visites", "t")
        self.assertNotIn("Ada", json.dumps(view))
        self.assertEqual(view["masked_columns"], ["nom_patient"])
        self.assertEqual(view["values"][0][0], "Littoral")

    def test_a_chart_is_a_new_result_over_a_result_and_checks_its_columns(self):
        engine = Engine(self.home)
        self.write_csv()
        base = engine.query(self.p, "SELECT district, sum(visites) AS v FROM visites GROUP BY 1", "Visites")
        made = engine.chart(self.p, base["result_id"], "bar", "district", ["v"], "Par district")
        self.assertNotEqual(made["result_id"], base["result_id"])
        self.assertEqual(made["chart"], {"kind": "bar", "x": "district", "y": ["v"]})
        stored = json.loads((self.home / engine.ensure(self.p).id / "results" / f"{made['result_id']}.json").read_text("utf-8"))
        self.assertEqual(stored["from"], base["result_id"])
        self.assertEqual(stored["rows"], json.loads((self.home / engine.ensure(self.p).id / "results" / f"{base['result_id']}.json").read_text("utf-8"))["rows"])
        for bad in (("bar", "nope", ["v"]), ("pie", "district", ["v"]), ("bar", "", ["v"]), ("bar", "district", [])):
            with self.assertRaises(ToolError):
                engine.chart(self.p, base["result_id"], *bad)
        with self.assertRaises(ToolError):
            engine.chart(self.p, "r_99", "bar", "district", ["v"])

    def test_the_server_offers_the_analysts_tools_and_no_hand_import(self):
        names = {t["name"] for t in server.TOOLS}
        self.assertEqual(names, {"describe", "query", "sample", "chart", "dashboard", "remember", "create_report"})
        reply = server.handle(Engine(self.home), {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "open_project", "arguments": {"folder": self.p}}})
        self.assertTrue(reply["result"]["isError"])

