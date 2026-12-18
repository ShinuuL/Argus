#!/usr/bin/env python3
"""Consulta a trilha do Argus (o `argus.db`) em modo somente leitura.

Abre o SQLite do Argus com `query_only`, então nada é gravado. Por padrão
mostra um panorama (tarefas, eventos por tipo e consumo no período); também
aceita uma tarefa, busca por erro ou um SQL de leitura.

Uso:
    python3 scripts/trilha.py
    python3 scripts/trilha.py --desde 7d
    python3 scripts/trilha.py --erros --limite 20
    python3 scripts/trilha.py --tarefa 49
    python3 scripts/trilha.py --tabelas
    python3 scripts/trilha.py --sql "SELECT id, title FROM tasks ORDER BY id DESC LIMIT 10"
"""

from __future__ import annotations

import argparse
import json
import sys

from argus_comum import (
    abrir_db,
    cortar,
    desde_quando,
    imprimir_json,
    numero,
    quando,
    sql_seguro,
    tabela,
)

# Sinais de erro no payload JSON dos eventos (LIKE não liga para caixa em ASCII).
PADROES_ERRO = ['%"level":"error"%', '%"level":"erro"%', '%"erro"%', '%"error"%', "%falhou%", "%failed%"]


def filtro(desde=None, tarefa=None, tipo=None, coluna="created_at"):
    where, valores = ["1=1"], []
    if desde:
        where.append(f"{coluna} >= ?")
        valores.append(desde)
    if tarefa is not None:
        where.append("task_id = ?")
        valores.append(tarefa)
    if tipo:
        where.append("kind = ?")
        valores.append(tipo)
    return " AND ".join(where), valores


def panorama(con, desde, limite):
    saida = {}
    tarefas = con.execute("SELECT COUNT(*) n FROM tasks").fetchone()["n"]
    eventos = con.execute("SELECT COUNT(*) n FROM events").fetchone()["n"]
    usos = con.execute("SELECT COUNT(*) n FROM usage").fetchone()["n"]
    print(f"tarefas {numero(tarefas)} · eventos {numero(eventos)} · linhas de uso {numero(usos)}")

    where, vals = filtro(desde)
    print("\nprojetos:")
    linhas = con.execute(
        f"SELECT project, provider, COUNT(*) n FROM tasks WHERE 1=1{'' if not desde else ' AND created_at >= ?'} GROUP BY project, provider ORDER BY n DESC LIMIT ?",
        ([vals[0]] if desde else []) + [limite],
    ).fetchall()
    tabela(linhas)
    saida["projetos"] = [dict(l) for l in linhas]

    print("\neventos por tipo:")
    linhas = con.execute(
        f"SELECT kind, COUNT(*) n FROM events WHERE {where} GROUP BY kind ORDER BY n DESC LIMIT ?",
        vals + [limite],
    ).fetchall()
    tabela(linhas)
    saida["eventos"] = [dict(l) for l in linhas]

    print("\nconsumo por modelo:")
    linhas = con.execute(
        f"""SELECT COALESCE(model, '(sem modelo)') modelo, COUNT(*) linhas,
                   SUM(input_tokens) entrada, SUM(output_tokens) saida,
                   SUM(cache_read) cache_lido, SUM(cache_write) cache_escrito,
                   ROUND(SUM(COALESCE(cost_usd, 0)), 4) custo_usd
            FROM usage WHERE {where} GROUP BY modelo ORDER BY entrada + saida DESC LIMIT ?""",
        vals + [limite],
    ).fetchall()
    tabela(linhas)
    saida["consumo"] = [dict(l) for l in linhas]
    return saida


def erros(con, desde, tarefa, limite):
    where, vals = filtro(desde, tarefa)
    where += " AND (" + " OR ".join("payload LIKE ?" for _ in PADROES_ERRO) + ")"
    vals += PADROES_ERRO
    linhas = con.execute(
        f"SELECT id, task_id, kind, created_at, payload FROM events WHERE {where} ORDER BY id DESC LIMIT ?",
        vals + [limite],
    ).fetchall()
    if not linhas:
        print("nenhum evento de erro no período.")
        return []
    for l in linhas:
        print(f"#{l['task_id']} {quando(l['created_at'])} {l['kind']}: {cortar(l['payload'], 220)}")
    return [dict(l) for l in linhas]


def tarefa(con, tid, limite):
    t = con.execute("SELECT * FROM tasks WHERE id = ?", (tid,)).fetchone()
    if t is None:
        print(f"tarefa {tid} não encontrada.")
        return None
    campos = ["id", "project", "provider", "created_at", "model", "mode", "access", "archived", "fork_of", "title"]
    resumo = {c: t[c] for c in campos if c in t.keys()}
    resumo["created_at"] = quando(resumo.get("created_at"))
    resumo["prompt"] = cortar(t["prompt"], 200)
    print(json.dumps(resumo, ensure_ascii=False, indent=2, default=str))
    print("\neventos recentes:")
    linhas = con.execute(
        "SELECT id, kind, created_at, subagent, payload FROM events WHERE task_id = ? ORDER BY id DESC LIMIT ?",
        (tid, limite),
    ).fetchall()
    for l in linhas:
        print(f"  {quando(l['created_at'])} {l['kind']:<24} {cortar(l['payload'], 160)}")
    print("\nconsumo:")
    tabela(
        con.execute(
            """SELECT COALESCE(model, '(sem modelo)') modelo, COUNT(*) linhas,
                      SUM(input_tokens) entrada, SUM(output_tokens) saida,
                      ROUND(SUM(COALESCE(cost_usd, 0)), 4) custo_usd
               FROM usage WHERE task_id = ? GROUP BY modelo ORDER BY entrada + saida DESC""",
            (tid,),
        ).fetchall()
    )
    return resumo


def tabelas(con):
    nomes = [l["name"] for l in con.execute("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name")]
    for nome in nomes:
        n = con.execute(f'SELECT COUNT(*) n FROM "{nome}"').fetchone()["n"]
        colunas = [c["name"] for c in con.execute(f'PRAGMA table_info("{nome}")')]
        print(f"{nome} ({numero(n)} linhas): {', '.join(colunas)}")
    return nomes


def executar_sql(con, sql, limite, json_saida):
    if not sql_seguro(sql):
        print("só leitura: SELECT, WITH, EXPLAIN ou PRAGMA de consulta (sem `=`).")
        return 2
    cur = con.execute(sql)
    linhas = cur.fetchmany(limite if limite > 0 else 100)
    colunas = [d[0] for d in cur.description] if cur.description else []
    dados = [dict(zip(colunas, l)) for l in linhas]
    if json_saida:
        imprimir_json(dados)
    else:
        tabela(linhas)
    return 0


def main(argv: list[str]) -> int:
    p = argparse.ArgumentParser(description="Consulta a trilha do Argus (SQLite, somente leitura).")
    p.add_argument("--db", default="", help="caminho do argus.db (padrão: pasta de dados do Argus)")
    p.add_argument("--desde", default="", help="7d, 12h, 30m ou AAAA-MM-DD")
    p.add_argument("--tarefa", type=int, default=None, help="id da tarefa")
    p.add_argument("--tipo", default="", help="tipo de evento (kind)")
    p.add_argument("--erros", action="store_true", help="só eventos com sinal de erro")
    p.add_argument("--tabelas", action="store_true", help="lista tabelas, colunas e contagem")
    p.add_argument("--sql", default="", help="um SQL de leitura")
    p.add_argument("--limite", type=int, default=30)
    p.add_argument("--json", action="store_true")
    args = p.parse_args(argv)

    con = abrir_db(args.db or None)
    desde = desde_quando(args.desde)
    try:
        if args.sql:
            return executar_sql(con, args.sql, args.limite, args.json)
        if args.tabelas:
            nomes = tabelas(con)
            if args.json:
                imprimir_json(nomes)
            return 0
        if args.tarefa is not None:
            r = tarefa(con, args.tarefa, args.limite)
            if args.json:
                imprimir_json(r)
            return 0
        if args.erros:
            r = erros(con, desde, args.tarefa, args.limite)
            if args.json:
                imprimir_json(r)
            return 0
        r = panorama(con, desde, args.limite)
        if args.json:
            imprimir_json(r)
        return 0
    finally:
        con.close()


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
