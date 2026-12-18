#!/usr/bin/env python3
"""Procura um assunto no histórico de conversas do Argus (somente leitura).

Varre o pedido, o título e o payload dos eventos no `argus.db` e devolve poucos
trechos com tarefa, data e tipo do evento, em vez de obrigar o agente a abrir
transcrições inteiras.

Uso:
    python3 scripts/conversas.py "cache de contexto"
    python3 scripts/conversas.py memoria --desde 30d
    python3 scripts/conversas.py --tarefa 49
    python3 scripts/conversas.py --recentes
"""

from __future__ import annotations

import argparse
import sys

from argus_comum import abrir_db, cortar, desde_quando, imprimir_json, quando


def like(termo: str) -> str:
    """Termo para LIKE, com % e _ literais."""
    return "%" + termo.replace("\\", "\\\\").replace("%", "\\%").replace("_", "\\_") + "%"


def trecho(texto: str, termos: list[str], contexto: int = 90) -> str:
    baixo = texto.lower()
    pos = min((baixo.find(t) for t in termos if baixo.find(t) >= 0), default=-1)
    if pos < 0:
        return cortar(texto, contexto * 2)
    inicio = max(0, pos - contexto)
    fim = min(len(texto), pos + contexto)
    prefixo = "…" if inicio else ""
    sufixo = "…" if fim < len(texto) else ""
    return prefixo + " ".join(texto[inicio:fim].split()) + sufixo


def main(argv: list[str]) -> int:
    p = argparse.ArgumentParser(description="Procura termos no histórico de conversas do Argus.")
    p.add_argument("termos", nargs="*", help="palavras a procurar")
    p.add_argument("--db", default="")
    p.add_argument("--desde", default="", help="7d, 12h ou AAAA-MM-DD")
    p.add_argument("--tarefa", type=int, default=None)
    p.add_argument("--recentes", action="store_true", help="sem termos, lista as conversas recentes")
    p.add_argument("--limite", type=int, default=15)
    p.add_argument("--json", action="store_true")
    args = p.parse_args(argv)

    con = abrir_db(args.db or None)
    desde = desde_quando(args.desde)
    try:
        if not args.termos:
            where, vals = ["1=1"], []
            if desde:
                where.append("created_at >= ?")
                vals.append(desde)
            if args.tarefa is not None:
                where.append("id = ?")
                vals.append(args.tarefa)
            linhas = con.execute(
                f"SELECT id, project, provider, created_at, title, prompt FROM tasks WHERE {' AND '.join(where)} ORDER BY id DESC LIMIT ?",
                vals + [args.limite],
            ).fetchall()
            if args.json:
                imprimir_json([dict(l) for l in linhas])
                return 0
            for l in linhas:
                titulo = l["title"] or cortar(l["prompt"], 90)
                print(f"#{l['id']:<5} {quando(l['created_at'])}  {l['project']:<14} {l['provider']:<10} {titulo}")
            return 0

        termos = [t.lower() for t in args.termos]
        cond = " AND ".join("(e.payload LIKE ? ESCAPE '\\' OR t.prompt LIKE ? ESCAPE '\\' OR COALESCE(t.title, '') LIKE ? ESCAPE '\\')" for _ in termos)
        where, vals = [cond], []
        for t in termos:
            vals += [like(t)] * 3
        if desde:
            where.append("e.created_at >= ?")
            vals.append(desde)
        if args.tarefa is not None:
            where.append("e.task_id = ?")
            vals.append(args.tarefa)
        linhas = con.execute(
            f"""SELECT e.id, e.task_id, e.kind, e.created_at, e.payload, t.title, t.project, t.prompt
                FROM events e LEFT JOIN tasks t ON t.id = e.task_id
                WHERE {' AND '.join(where)} ORDER BY e.id DESC LIMIT ?""",
            vals + [args.limite],
        ).fetchall()
        if args.json:
            imprimir_json([dict(l) for l in linhas])
            return 0
        if not linhas:
            print(f"nada encontrado para {' '.join(args.termos)}.")
            return 1
        for l in linhas:
            base = f"{l['title'] or ''} {l['prompt'] or ''} {l['payload'] or ''}"
            print(f"#{l['task_id']} {quando(l['created_at'])} {l['kind']}: {trecho(base, termos)}")
        return 0
    finally:
        con.close()


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
