#!/usr/bin/env python3
"""Lista as pendências dos Markdown do projeto sem ler os arquivos inteiros.

`PENDENCIAS.md` e `PROXIMOS_PASSOS.md` passam de milhares de linhas. Este script
extrai só os itens de checkbox (`- [ ]` / `- [x]`), com arquivo, linha, seção e
texto curto, e filtra pelo que interessa.

Uso:
    python3 scripts/pendencias.py
    python3 scripts/pendencias.py --termo memoria --termo hook
    python3 scripts/pendencias.py --feitos --desde 2026-12-01
    python3 scripts/pendencias.py --resumo
    python3 scripts/pendencias.py --json --limite 0
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

from argus_comum import RAIZ, cortar

PADRAO_ARQUIVOS = ["PENDENCIAS.md", "PROXIMOS_PASSOS.md"]
CHECKBOX = re.compile(r"^(\s*)[-*]\s+\[([ xX])\]\s*(.*)")
TITULO = re.compile(r"^(#{1,6})\s+(.*)")


def ler_itens(caminho: Path):
    linhas = caminho.read_text(encoding="utf-8", errors="replace").splitlines()
    secao: list[str] = []
    i = 0
    while i < len(linhas):
        m = TITULO.match(linhas[i])
        if m:
            nivel = len(m.group(1))
            secao = secao[: nivel - 1] + [m.group(2).strip()]
            i += 1
            continue
        m = CHECKBOX.match(linhas[i])
        if not m:
            i += 1
            continue
        texto = m.group(3).strip()
        j = i + 1
        while j < len(linhas):
            nxt = linhas[j]
            if not nxt.strip() or CHECKBOX.match(nxt) or TITULO.match(nxt) or not nxt.startswith((" ", "\t")):
                break
            texto += " " + nxt.strip()
            j += 1
        yield {
            "arquivo": caminho.name,
            "linha": i + 1,
            "secao": " › ".join(secao[-2:]),
            "feito": m.group(2).lower() == "x",
            "texto": texto,
        }
        i = j


def datas(texto: str) -> list[str]:
    return re.findall(r"\b(20\d{2}-\d{2}-\d{2})\b", texto)


def main(argv: list[str]) -> int:
    p = argparse.ArgumentParser(description="Lista as pendências em Markdown, filtradas e resumidas.")
    p.add_argument("--arquivo", action="append", default=[], help="Markdown a ler (pode repetir)")
    p.add_argument("--termo", action="append", default=[], help="só itens que tenham todos os termos (pode repetir)")
    p.add_argument("--feitos", action="store_true", help="mostra os feitos em vez dos abertos")
    p.add_argument("--todos", action="store_true", help="abertos e feitos")
    p.add_argument("--desde", default="", help="só itens com data (no texto) maior ou igual a AAAA-MM-DD")
    p.add_argument("--resumo", action="store_true", help="só a contagem por arquivo e seção")
    p.add_argument("--limite", type=int, default=40, help="itens a mostrar (0 = todos)")
    p.add_argument("--completo", action="store_true", help="texto inteiro, sem cortar")
    p.add_argument("--json", action="store_true", help="saída em JSON")
    args = p.parse_args(argv)

    arquivos = [Path(a) for a in args.arquivo] if args.arquivo else [RAIZ / a for a in PADRAO_ARQUIVOS]
    arquivos = [a for a in arquivos if a.is_file()]
    if not arquivos:
        print("nenhum Markdown de pendências encontrado.")
        return 2

    termos = [t.lower() for t in args.termo]
    itens = []
    contagem = {}
    for caminho in arquivos:
        lidos = list(ler_itens(caminho))
        abertos = sum(1 for i in lidos if not i["feito"])
        contagem[caminho.name] = {"abertos": abertos, "feitos": len(lidos) - abertos, "total": len(lidos)}
        for item in lidos:
            if not args.todos:
                if args.feitos and not item["feito"]:
                    continue
                if not args.feitos and item["feito"]:
                    continue
            alvo = (item["texto"] + " " + item["secao"]).lower()
            if termos and not all(t in alvo for t in termos):
                continue
            if args.desde and (not datas(item["texto"]) or max(datas(item["texto"])) < args.desde):
                continue
            itens.append(item)

    if args.json:
        print(json.dumps({"contagem": contagem, "itens": itens}, ensure_ascii=False, indent=2))
        return 0

    for nome, c in contagem.items():
        print(f"{nome}: {c['abertos']} abertas, {c['feitos']} feitas")
    if args.resumo:
        por_secao: dict[tuple[str, str], int] = {}
        for item in itens:
            chave = (item["arquivo"], item["secao"] or "(sem seção)")
            por_secao[chave] = por_secao.get(chave, 0) + 1
        for (arquivo, secao), n in sorted(por_secao.items(), key=lambda x: -x[1]):
            print(f"  {n:>4}  {arquivo}  {secao}")
        return 0

    mostrar = itens if args.limite <= 0 else itens[: args.limite]
    for item in mostrar:
        marca = "x" if item["feito"] else " "
        texto = item["texto"] if args.completo else cortar(item["texto"], 180)
        print(f"[{marca}] {item['arquivo']}:{item['linha']}  {item['secao']}  {texto}")
    if len(mostrar) < len(itens):
        print(f"... {len(itens) - len(mostrar)} item(ns) a mais (use --limite 0 ou filtre com --termo)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
