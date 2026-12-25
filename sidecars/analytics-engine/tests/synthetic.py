"""A synthetic health dataset for Benin, written the way the real exports are expected to look (separator `;`, decimal comma,
`jj/mm/aaaa` dates, accents, a Windows-1252 file, `NA` for a missing value), with reference answers computed here in plain Python,
apart from the engine. Every name and number is invented."""

from __future__ import annotations

import csv
import random
import statistics
from datetime import date, timedelta
from pathlib import Path

from openpyxl import Workbook

COMMUNES = [
    ("Cotonou", "Littoral"), ("Porto-Novo", "Ouémé"), ("Parakou", "Borgou"), ("Abomey-Calavi", "Atlantique"),
    ("Djougou", "Donga"), ("Bohicon", "Zou"), ("Natitingou", "Atacora"), ("Lokossa", "Mono"), ("Ouidah", "Atlantique"),
    ("Kandi", "Alibori"), ("Dassa-Zoumè", "Collines"), ("Aplahoué", "Couffo"), ("Pobè", "Plateau"), ("Sakété", "Plateau"),
]
TYPES = ["Centre de santé", "Hôpital de zone", "CHD", "Clinique privée"]
MOTIFS = ["Paludisme", "Hypertension", "Diabète", "Consultation prénatale", "Traumatisme", "Infection respiratoire"]
CRITERES = ["Hygiène des mains", "Identitovigilance", "Gestion des déchets", "Sécurité transfusionnelle", "Prévention des chutes"]
PRENOMS = ["Koffi", "Afi", "Ibrahim", "Fatou", "Codjo", "Mariam", "Séraphin", "Rokiyath", "Gildas", "Prisca"]
NOMS = ["Adjovi", "Sossou", "Dossou", "Gbaguidi", "Houngbo", "Tchibozo", "Agbo", "Zinsou", "Bio", "Ahouandjinou"]
TODAY = date(2026, 1, 1)


def _fr(x: float) -> str:
    return f"{x:.1f}".replace(".", ",")


def _age(born: date, on: date) -> int:
    return on.year - born.year - ((on.month, on.day) < (born.month, born.day))


def build(folder: Path) -> dict:
    rnd = random.Random(2026)
    folder.mkdir(parents=True, exist_ok=True)

    etabs = []
    for i in range(1, 61):
        commune, dep = rnd.choice(COMMUNES)
        etabs.append({"id": i, "nom": f"Établissement fictif {i}", "commune": commune, "departement": dep,
                      "type": rnd.choice(TYPES), "lits": rnd.randint(5, 220), "secteur": rnd.choice(["Public", "Privé"])})
    with open(folder / "etablissements.csv", "w", newline="", encoding="cp1252") as f:  # an old export: Windows-1252
        w = csv.writer(f, delimiter=";")
        w.writerow(["id_etab", "nom", "commune", "departement", "type", "nb_lits", "secteur"])
        for e in etabs:
            w.writerow([e["id"], e["nom"], e["commune"], e["departement"], e["type"], e["lits"], e["secteur"]])

    patients = []
    for i in range(1, 2001):
        born = date(1950, 1, 1) + timedelta(days=rnd.randint(0, (date(2025, 12, 31) - date(1950, 1, 1)).days))
        patients.append({"id": i, "nom": rnd.choice(NOMS), "prenom": rnd.choice(PRENOMS), "sexe": rnd.choice("MF"),
                         "born": born, "commune": rnd.choice(COMMUNES)[0]})
    with open(folder / "patients.csv", "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f, delimiter=";")
        w.writerow(["id_patient", "nom", "prenom", "sexe", "date_naissance", "commune"])
        for p in patients:
            w.writerow([p["id"], p["nom"], p["prenom"], p["sexe"], p["born"].strftime("%d/%m/%Y"), p["commune"]])

    consults = []
    for i in range(1, 8001):
        p = rnd.choice(patients)
        e = rnd.choice(etabs)
        cost = None if rnd.random() < 0.05 else round(rnd.uniform(500, 25000), 1)
        consults.append({"id": i, "patient": p["id"], "etab": e["id"], "date": date(2025, 1, 1) + timedelta(days=rnd.randint(0, 364)),
                         "motif": rnd.choice(MOTIFS), "cout": cost})
    with open(folder / "consultations.csv", "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f, delimiter=";")
        w.writerow(["id_consultation", "id_patient", "id_etab", "date_consultation", "motif", "cout_fcfa"])
        for c in consults:
            w.writerow([c["id"], c["patient"], c["etab"], c["date"].strftime("%d/%m/%Y"), c["motif"], "NA" if c["cout"] is None else _fr(c["cout"])])

    marks = []
    for e in etabs:
        for year in (2023, 2024):
            for crit in CRITERES:
                marks.append({"etab": e["id"], "annee": year, "critere": crit, "ok": rnd.random() < 0.7})
    wb = Workbook()
    ws = wb.active
    ws.title = "indicateurs"
    ws.append(["id_etab", "annee", "critère", "conforme"])
    for m in marks:
        ws.append([m["etab"], m["annee"], m["critere"], "Oui" if m["ok"] else "Non"])
    ws2 = wb.create_sheet("criteres")
    ws2.append(["critère", "description"])
    for c in CRITERES:
        ws2.append([c, f"Critère de sécurité des patients : {c.lower()}"])
    wb.save(folder / "indicateurs_securite.xlsx")

    # ---- reference answers, computed apart from the engine ----
    ref = {}
    ref["patients_15_16"] = sum(1 for p in patients if 15 <= _age(p["born"], TODAY) <= 16)
    by_commune: dict[str, int] = {}
    for e in etabs:
        by_commune[e["commune"]] = by_commune.get(e["commune"], 0) + 1
    ref["etabs_par_commune"] = sorted(by_commune.items(), key=lambda kv: (-kv[1], kv[0]))
    costs: dict[str, list[float]] = {}
    for c in consults:
        if c["cout"] is not None:
            costs.setdefault(c["motif"], []).append(c["cout"])
    ref["cout_moyen_par_motif"] = {k: sum(v) / len(v) for k, v in costs.items()}
    dep_of = {e["id"]: e["departement"] for e in etabs}
    per_dep: dict[str, int] = {}
    for c in consults:
        per_dep[dep_of[c["etab"]]] = per_dep.get(dep_of[c["etab"]], 0) + 1
    ref["consultations_par_departement"] = per_dep
    rate = {}
    for crit in CRITERES:
        rows = [m for m in marks if m["annee"] == 2024 and m["critere"] == crit]
        rate[crit] = sum(m["ok"] for m in rows) / len(rows)
    ref["taux_conforme_2024"] = rate
    ref["etabs_tous_criteres_2024"] = sum(
        1 for e in etabs if all(m["ok"] for m in marks if m["etab"] == e["id"] and m["annee"] == 2024)
    )
    ages_f = [_age(p["born"], TODAY) for p in patients if p["sexe"] == "F"]
    ref["age_median_femmes"] = statistics.median(ages_f)
    n_cons: dict[int, int] = {}
    for c in consults:
        n_cons[c["etab"]] = n_cons.get(c["etab"], 0) + 1
    xs = [e["lits"] for e in etabs]
    ys = [n_cons.get(e["id"], 0) for e in etabs]
    ref["correlation_lits_consultations"] = statistics.correlation(xs, ys)
    ref["n_patients"], ref["n_consultations"], ref["n_etabs"] = len(patients), len(consults), len(etabs)
    ref["cout_manquants"] = sum(1 for c in consults if c["cout"] is None)
    return ref
