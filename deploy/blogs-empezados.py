#!/usr/bin/env python3
"""Calcula cuándo empezó de verdad cada blog importado de Movable Type (blogs.started_at).

En MT el autor podía cambiar a mano la fecha de una entrada, y hay blogs con entradas «de 1998»
escritas en 2003. Los entry_id sí van en orden de creación, así que la fecha real de una entrada
se estima con la mediana de las fechas de las entradas de otros blogs con ids vecinos.
Lee un TSV (entry_id, entry_blog_id, entry_authored_on) ordenado por entry_id y escribe el SQL.

Uso: blogs-empezados.py entradas.tsv > empezados.sql
"""
import bisect
import sys

INICIO_MT = "2003-01-26 00:00:00"  # primera entrada del Movable Type de zonalibre
filas = []
for l in open(sys.argv[1]):
    a, b, c = l.rstrip("\n").split("\t")[:3]
    filas.append((int(a), int(b), c[:19]))
ids = [f[0] for f in filas]


def estimada(i):
    vecinas, lo, hi = [], i - 1, i + 1
    while len(vecinas) < 30 and (lo >= 0 or hi < len(filas)):
        for j in (lo, hi):
            if 0 <= j < len(filas) and filas[j][1] != filas[i][1]:
                vecinas.append(filas[j][2])
        lo, hi = lo - 1, hi + 1
    return sorted(vecinas)[len(vecinas) // 2] if vecinas else filas[i][2]


primera = {}
for i, f in enumerate(filas):
    primera.setdefault(f[1], i)
for blog, i in sorted(primera.items()):
    d = max(estimada(i), INICIO_MT)
    print(f"UPDATE blogs SET started_at = '{d}' WHERE legacy_mt_id = {blog};")
