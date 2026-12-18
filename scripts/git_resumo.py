#!/usr/bin/env python3
"""Resume o estado git de todos os repositórios de uma pasta.

Em vez de rodar `git status` projeto por projeto (e ler a saída inteira), lista
uma linha por repositório: branch, à frente/atrás do remoto, quantos arquivos
mudaram por tipo e o último commit.

Uso:
    python3 scripts/git_resumo.py
    python3 scripts/git_resumo.py --raiz ~/Desenvolvimento/Projetos --sujo
    python3 scripts/git_resumo.py --profundidade 4 --json
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
from pathlib import Path

PULADAS = {"node_modules", "target", "dist", "build", ".venv", "venv", ".next", ".cache", ".git", "vendor", "__pycache__"}


def achar_repos(raiz: Path, profundidade: int) -> list[Path]:
    repos = []
    raiz = raiz.resolve()
    for atual, pastas, arquivos in os.walk(raiz):
        p = Path(atual)
        nivel = len(p.relative_to(raiz).parts)
        if ".git" in pastas or ".git" in arquivos:
            repos.append(p)
            pastas[:] = []  # não entra nos projetos de dentro
            continue
        if nivel >= profundidade:
            pastas[:] = []
            continue
        pastas[:] = sorted(d for d in pastas if d not in PULADAS and not d.startswith("."))
    return repos


def git(pasta: Path, *args: str) -> str:
    try:
        r = subprocess.run(["git", "-C", str(pasta), *args], capture_output=True, text=True, errors="replace", timeout=60)
    except (OSError, subprocess.TimeoutExpired):
        return ""
    return r.stdout if r.returncode == 0 else ""


def estado(pasta: Path) -> dict:
    status = git(pasta, "status", "--porcelain=v1", "-b").splitlines()
    branch, frente, atras = "(sem branch)", 0, 0
    tipos = {"modificados": 0, "adicionados": 0, "apagados": 0, "renomeados": 0, "novos": 0, "conflitos": 0, "outros": 0}
    for linha in status:
        if linha.startswith("## "):
            cabeca = linha[3:]
            branch = cabeca.split("...")[0].split(" ")[0]
            m = re.search(r"\[([^\]]+)\]", cabeca)
            if m:
                a = re.search(r"ahead (\d+)", m.group(1))
                b = re.search(r"behind (\d+)", m.group(1))
                frente = int(a.group(1)) if a else 0
                atras = int(b.group(1)) if b else 0
            continue
        codigo = linha[:2]
        if "?" in codigo:
            tipos["novos"] += 1
        elif "U" in codigo:
            tipos["conflitos"] += 1
        elif "R" in codigo:
            tipos["renomeados"] += 1
        elif "A" in codigo:
            tipos["adicionados"] += 1
        elif "D" in codigo:
            tipos["apagados"] += 1
        elif "M" in codigo:
            tipos["modificados"] += 1
        else:
            tipos["outros"] += 1
    ultimo = git(pasta, "log", "-1", "--format=%cs %h %s").strip()
    mudados = sum(tipos.values())
    return {"caminho": str(pasta), "branch": branch, "frente": frente, "atras": atras, "mudados": mudados, "tipos": tipos, "ultimo": ultimo}


def main(argv: list[str]) -> int:
    p = argparse.ArgumentParser(description="Resumo git de vários repositórios.")
    p.add_argument("--raiz", default=".", help="pasta onde procurar (padrão: a atual)")
    p.add_argument("--profundidade", type=int, default=3, help="níveis de pasta a descer")
    p.add_argument("--sujo", action="store_true", help="só repositórios com mudança")
    p.add_argument("--json", action="store_true")
    p.add_argument("--limite", type=int, default=0, help="máximo de repositórios (0 = todos)")
    args = p.parse_args(argv)

    raiz = Path(args.raiz).expanduser()
    if not raiz.is_dir():
        print(f"pasta não encontrada: {raiz}")
        return 2
    repos = achar_repos(raiz, args.profundidade)
    estados = [estado(r) for r in repos]
    if args.sujo:
        estados = [e for e in estados if e["mudados"] or e["frente"] or e["atras"]]
    estados.sort(key=lambda e: (-e["mudados"], Path(e["caminho"]).name.lower()))
    if args.limite > 0:
        estados = estados[: args.limite]

    if args.json:
        print(json.dumps(estados, ensure_ascii=False, indent=2))
        return 0
    if not estados:
        print(f"nenhum repositório em {raiz}.")
        return 0
    print(f"{len(estados)} repositório(s) em {raiz.resolve()}")
    for e in estados:
        nome = Path(e["caminho"]).name
        remoto = ""
        if e["frente"] or e["atras"]:
            remoto = f", {e['frente']} à frente" + (f", {e['atras']} atrás" if e["atras"] else "")
        tipos = ", ".join(f"{v} {k}" for k, v in e["tipos"].items() if v)
        print(f"  {nome:<20} [{e['branch']}{remoto}]  {e['mudados']} mudado(s)" + (f" ({tipos})" if tipos else ""))
        if e["ultimo"]:
            print(f"                       último: {e['ultimo'][:120]}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
