#!/usr/bin/env python3
"""Mostra só as linhas que mudaram entre o esperado e o atual da caracterização.

Mesma regra do `caracterizacao::comparar` do core: multiconjunto de linhas, sem
espaço no fim e sem linha vazia. O `esperado.txt` nunca é alterado daqui.

Uso:
    python3 scripts/caracterizacao_diff.py
    python3 scripts/caracterizacao_diff.py --esperado testes/orquestrador/esperado.txt --atual testes/orquestrador/atual.txt
    python3 scripts/caracterizacao_diff.py --json
"""

from __future__ import annotations

import argparse
import json
import sys
from collections import Counter
from pathlib import Path

from argus_comum import RAIZ, cortar


def linhas(texto: str) -> list[str]:
    return [l.rstrip() for l in texto.splitlines() if l.strip()]


def comparar(esperado: str, atual: str) -> dict:
    conta = Counter(linhas(atual))
    faltaram = []
    for linha in linhas(esperado):
        if conta[linha] > 0:
            conta[linha] -= 1
        else:
            faltaram.append(linha)
    sobraram = []
    for linha in linhas(atual):
        if conta[linha] > 0:
            conta[linha] -= 1
            sobraram.append(linha)
    return {
        "total_esperado": len(linhas(esperado)),
        "total_atual": len(linhas(atual)),
        "faltaram": faltaram,
        "sobraram": sobraram,
        "igual": not faltaram and not sobraram,
    }


def main(argv: list[str]) -> int:
    p = argparse.ArgumentParser(description="Diff da caracterização (esperado x atual).")
    p.add_argument("--esperado", default=str(RAIZ / "testes/orquestrador/esperado.txt"))
    p.add_argument("--atual", default=str(RAIZ / "testes/orquestrador/atual.txt"))
    p.add_argument("--limite", type=int, default=40, help="linhas mostradas de cada lado (0 = todas)")
    p.add_argument("--json", action="store_true")
    args = p.parse_args(argv)

    esperado, atual = Path(args.esperado), Path(args.atual)
    for caminho in (esperado, atual):
        if not caminho.is_file():
            print(f"arquivo não encontrado: {caminho}")
            if caminho == atual:
                print("gere o atual com: cargo test -q -p argus-core --lib caracterizacao_do_orquestrador -- --ignored")
            return 2
    r = comparar(esperado.read_text(encoding="utf-8"), atual.read_text(encoding="utf-8"))
    if args.json:
        print(json.dumps(r, ensure_ascii=False, indent=2))
        return 0 if r["igual"] else 1

    print(f"esperado {r['total_esperado']} linha(s) · atual {r['total_atual']} · ", end="")
    print("sem diferença." if r["igual"] else f"{len(r['faltaram'])} faltando, {len(r['sobraram'])} sobrando")
    mostrar = lambda v: v if args.limite <= 0 else v[: args.limite]
    if r["faltaram"]:
        print("\nfaltaram no atual (o esperado tinha):")
        for l in mostrar(r["faltaram"]):
            print(f"  - {cortar(l, 200)}")
        if len(r["faltaram"]) > len(mostrar(r["faltaram"])):
            print(f"  ... {len(r['faltaram']) - len(mostrar(r['faltaram']))} a mais")
    if r["sobraram"]:
        print("\nsobraram no atual (não estavam no esperado):")
        for l in mostrar(r["sobraram"]):
            print(f"  + {cortar(l, 200)}")
        if len(r["sobraram"]) > len(mostrar(r["sobraram"])):
            print(f"  ... {len(r['sobraram']) - len(mostrar(r['sobraram']))} a mais")
    return 0 if r["igual"] else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
