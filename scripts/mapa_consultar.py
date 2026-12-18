#!/usr/bin/env python3
"""Consulta o mapa de qualidade do Argus sem abrir o JSON inteiro.

O mapa é gerado pelo `qualidade.rs` (`ARGUS_QUALIDADE_JSON=...`). Este script
lê o JSON, ordena pelos piores e mostra só o que interessa: nota, linhas, a
pior rotina e os problemas. Também filtra pelos arquivos alterados no git.

Uso:
    python3 scripts/mapa_consultar.py --mapa /tmp/mapa.json
    python3 scripts/mapa_consultar.py --mapa /tmp/mapa.json --mudou
    python3 scripts/mapa_consultar.py --mapa /tmp/mapa.json --top 5 --rotinas
    python3 scripts/mapa_consultar.py --mapa /tmp/mapa.json --json
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
from pathlib import Path

from argus_comum import cortar, imprimir_json, numero


def alterados(raiz: Path) -> set[str]:
    """Caminhos mudados no git (staged, unstaged e novos), relativos à raiz."""
    out: set[str] = set()
    comandos = (
        ["diff", "--name-only", "HEAD"],
        ["ls-files", "--others", "--exclude-standard"],
    )
    for cmd in comandos:
        try:
            p = subprocess.run(["git", "-C", str(raiz), *cmd], capture_output=True, text=True, timeout=60)
        except (OSError, subprocess.TimeoutExpired):
            return set()
        if p.returncode == 0:
            out.update(l.strip().replace("\\", "/") for l in p.stdout.splitlines() if l.strip())
    return out


def main(argv: list[str]) -> int:
    p = argparse.ArgumentParser(description="Consulta o mapa de qualidade do Argus.")
    p.add_argument("--mapa", required=True, help="JSON gerado pelo mapa de qualidade")
    p.add_argument("--top", type=int, default=15, help="quantos arquivos mostrar (0 = todos)")
    p.add_argument("--limite-nota", type=int, default=80, help="só arquivos com nota abaixo disso")
    p.add_argument("--min-linhas", type=int, default=0)
    p.add_argument("--pasta", default="", help="só caminhos que começam por esta pasta")
    p.add_argument("--mudou", action="store_true", help="só arquivos alterados no git")
    p.add_argument("--rotinas", action="store_true", help="mostra as piores rotinas de cada arquivo")
    p.add_argument("--completo", action="store_true", help="mostra todos os problemas, sem cortar")
    p.add_argument("--json", action="store_true", help="saída em JSON")
    args = p.parse_args(argv)

    caminho = Path(args.mapa)
    if not caminho.is_file():
        print(f"mapa não encontrado: {caminho}")
        return 2
    try:
        mapa = json.loads(caminho.read_text(encoding="utf-8"))
    except json.JSONDecodeError as e:
        print(f"mapa ilegível: {e}")
        return 2

    raiz = Path(mapa.get("raiz") or ".")
    units = mapa.get("units") or []
    resumo = mapa.get("resumo") or {}
    mudados = alterados(raiz) if args.mudou else set()

    escolhidos = []
    for u in units:
        caminho_u = str(u.get("caminho") or "").replace("\\", "/")
        if u.get("nota", 100) >= args.limite_nota and not args.json:
            continue
        if int(u.get("linhas") or 0) < args.min_linhas:
            continue
        if args.pasta and not caminho_u.startswith(args.pasta.rstrip("/") + "/") and caminho_u != args.pasta.rstrip("/"):
            continue
        if args.mudou and caminho_u not in mudados:
            continue
        escolhidos.append(u)
    escolhidos.sort(key=lambda u: (u.get("nota", 100), -int(u.get("linhas") or 0)))
    mostrar = escolhidos if args.top <= 0 else escolhidos[: args.top]

    if args.json:
        imprimir_json({"raiz": str(raiz), "resumo": resumo, "units": mostrar})
        return 0

    nota = resumo.get("nota", "?")
    print(f"Mapa: {raiz} · nota {nota} · {numero(resumo.get('arquivos', 0))} arquivos · {numero(resumo.get('linhas', 0))} linhas")
    print(f"vermelhos {resumo.get('vermelhas', '?')} · amarelos {resumo.get('amarelas', '?')} · verdes {resumo.get('verdes', '?')}")
    if args.mudou:
        print(f"filtro: {len(mudados)} arquivo(s) alterado(s) no git")
    print(f"\n{len(mostrar)} de {len(escolhidos)} arquivo(s):")
    for u in mostrar:
        print(f"  nota {u.get('nota', '?'):>3}  {numero(u.get('linhas', 0)):>7} l  {u.get('caminho')}")
        rotinas = sorted(u.get("rotinas") or [], key=lambda r: (-int(r.get("ruim") or 0), -int(r.get("linhas") or 0)))
        if args.rotinas and rotinas:
            for r in rotinas[:3]:
                print(f"      rotina {r.get('nome')}  ({r.get('linhas')} l, cx {r.get('complexidade')}, ruim {r.get('ruim')})")
        elif rotinas:
            r = rotinas[0]
            print(f"      pior: {r.get('nome')}  ({r.get('linhas')} l, cx {r.get('complexidade')}, ruim {r.get('ruim')})")
        for problema in u.get("problemas") or []:
            print(f"      problema: {problema if args.completo else cortar(problema, 160)}")
    if len(mostrar) < len(escolhidos):
        print(f"... {len(escolhidos) - len(mostrar)} a mais (use --top 0 ou filtre)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
