#!/usr/bin/env python3
"""Genera `cities.tsv.gz`: las ciudades del mundo que ofrece el buscador de los widgets.

Datos de GeoNames (https://www.geonames.org), CC BY 4.0. Uso:

    python3 generar-ciudades.py <carpeta>

La carpeta tiene los archivos de https://download.geonames.org/export/dump/ sin descomprimir:
`cities1000.zip`, `alternateNamesV2.zip`, `admin1CodesASCII.txt` y `countryInfo.txt`.

Tres bloques de líneas separados por una vacía, con las columnas separadas por tabuladores:
  zonas horarias
  regiones: nombre en español, nombre en inglés
  ciudades, de más a menos habitantes: nombre, en español, en inglés, sin tildes, región, zona,
  latitud, longitud. Los tres nombres que siguen al primero van vacíos si no aportan nada.
"""
import gzip
import io
import sys
import unicodedata
import zipfile
from pathlib import Path

# Barrios, sitios históricos y pueblos abandonados o destruidos: no son ciudades, y muchos se llaman
# como una de verdad (hay un barrio Campo Grande en la ciudad de São Paulo).
NOT_CITIES = {"PPLX", "PPLH", "PPLQ", "PPLW", "PPLCH"}
PREFIXES = ("Estado de ", "Provincia de ", "Departamento de ", "Comunidad Autónoma de ", "Comunidad Autónoma del ",
            "Ciudad Autónoma de ")

# Donde ya se habla español, los otros nombres suelen ser antiguos o de un barrio: solo se cambia el
# de las grandes, si hay uno preferido («Mexico City», «Donostia / San Sebastián»).
SPANISH_SPEAKING = set("AR BO CL CO CR CU DO EC ES GQ GT HN MX NI PA PE PR PY SV UY VE".split())

source = Path(sys.argv[1])


def rows(name):
    with zipfile.ZipFile(source / f"{name}.zip") as z, z.open(f"{name}.txt") as raw:
        for line in io.TextIOWrapper(raw, "utf-8"):
            yield line.rstrip("\n").split("\t")


def plain(text):
    text = unicodedata.normalize("NFKD", text)
    return "".join(c for c in text if not unicodedata.combining(c)).lower()


cities = [c for c in rows("cities1000") if c[7] not in NOT_CITIES]
cities.sort(key=lambda c: (-int(c[14]), int(c[0])))

countries, regions = {}, {}
for line in (source / "countryInfo.txt").read_text("utf-8").splitlines():
    if not line.startswith("#"):
        c = line.split("\t")
        countries[c[0]] = (c[4], c[16])
for line in (source / "admin1CodesASCII.txt").read_text("utf-8").splitlines():
    code, name, _, geoid = line.split("\t")
    regions[code] = (name, geoid)

wanted = {c[0] for c in cities} | {i for _, i in countries.values()} | {i for _, i in regions.values()}
names = {}
for a in rows("alternateNamesV2"):
    if a[2] in ("es", "en") and a[1] in wanted and "1" not in (a[6], a[7]):
        names.setdefault((a[1], a[2]), []).append((a[4] == "1", a[5] != "1", a[3]))


def name_in(language, geoid, main):
    """El de GeoNames si vale en ese idioma, aunque haya uno más largo («Puebla de Zaragoza»); si no,
    el preferido."""
    found = names.get((geoid, language), [])
    same = [n for _, _, n in found if plain(n) == plain(main)]
    if same and main.isascii() and main not in same:
        return same[0]  # El mismo, con las tildes de ese idioma.
    if not found or any(plain(main) in plain(n) for _, _, n in found):
        return main
    return max(found, key=lambda n: (n[0], n[1]))[2]


def region_name(language, code):
    country = code.split(".")[0]
    main, geoid = regions.get(code) or countries.get(country) or ("", "")
    if not geoid:
        return ""
    name = name_in(language, geoid, main)
    full = [n for _, _, n in names.get((geoid, language), []) if n.startswith(PREFIXES)]
    if country in countries and plain(name) == plain(name_in(language, countries[country][1], countries[country][0])):
        # «Estado de México», para no confundirlo con el país.
        return min(full, key=len, default=name)
    for prefix in PREFIXES:
        name = name.removeprefix(prefix)
    return name


zone_at, region_at, zone_rows, region_rows, city_rows = {}, {}, [], [], []
for c in cities:
    geoid, main, code, zone = c[0], c[1], f"{c[8]}.{c[10]}", c[17]
    if not zone:
        continue
    if zone not in zone_at:
        zone_at[zone] = len(zone_at)
        zone_rows.append(zone)
    if code not in region_at:
        region_at[code] = len(region_at)
        region_rows.append(f"{region_name('es', code)}\t{region_name('en', code)}")
    es, en = name_in("es", geoid, main), name_in("en", geoid, main)
    preferred = [n for good, _, n in names.get((geoid, "es"), []) if good]
    if c[8] in SPANISH_SPEAKING and (es not in preferred or int(c[14]) < 100_000 or plain(es) == plain(main)):
        es = main
    ascii_key = c[2] if not plain(main).isascii() else ""
    city_rows.append("\t".join([
        main, "" if es == main else es, "" if en == main else en, ascii_key,
        str(region_at[code]), str(zone_at[zone]), f"{float(c[4]):.2f}", f"{float(c[5]):.2f}",
    ]))

text = "\n\n".join("\n".join(block) for block in (zone_rows, region_rows, city_rows)) + "\n"
target = Path(__file__).with_name("cities.tsv.gz")
target.write_bytes(gzip.compress(text.encode(), 9, mtime=0))
print(f"{len(city_rows)} ciudades, {len(region_rows)} regiones, {len(text) >> 10} KiB, {target.stat().st_size >> 10} KiB comprimido")
