#!/usr/bin/env python3
"""Ajuda comum dos scripts de desenvolvimento do Argus.

Sem dependência: só a biblioteca padrão do Python 3.10+. Cada script da pasta
`scripts/` importa daqui (eles precisam ficar juntos).
"""

from __future__ import annotations

import datetime as dt
import json
import os
import re
import sqlite3
import subprocess
from pathlib import Path

def achar_raiz() -> Path:
    """Raiz do repositório do Argus a partir da pasta atual (os scripts podem
    rodar da pasta de dados, longe do repo)."""
    for p in [Path.cwd(), *Path.cwd().parents]:
        if (p / "crates/core/assets/skills").is_dir():
            return p
    return Path.cwd()


RAIZ = achar_raiz()


# ------------------------------------------------------------------ caminhos


def pasta_dados() -> Path | None:
    """Pasta de dados do Argus: `%APPDATA%/argus` ou `~/.config/argus`."""
    base = None
    if os.environ.get("APPDATA"):
        base = Path(os.environ["APPDATA"])
    elif os.environ.get("XDG_CONFIG_HOME"):
        base = Path(os.environ["XDG_CONFIG_HOME"])
    elif os.environ.get("HOME"):
        base = Path(os.environ["HOME"]) / ".config"
    if base is None:
        return None
    perfil = (os.environ.get("ARGUS_PROFILE") or "").strip().lower()
    return base / ("argus-dev" if perfil == "dev" else "argus")


def caminho_db() -> Path | None:
    d = pasta_dados()
    return (d / "argus.db") if d else None


def abrir_db(caminho: str | None = None) -> sqlite3.Connection:
    """Abre o banco em modo somente leitura (`query_only`), com espera curta."""
    p = Path(caminho) if caminho else caminho_db()
    if p is None or not p.is_file():
        raise SystemExit(f"banco do Argus não encontrado: {p} (use --db CAMINHO)")
    con = sqlite3.connect(str(p), timeout=10)
    con.row_factory = sqlite3.Row
    con.execute("PRAGMA query_only=ON")
    con.execute("PRAGMA busy_timeout=5000")
    return con


# ------------------------------------------------------------------ texto


def cortar(texto: object, limite: int = 120) -> str:
    s = " ".join(str(texto).split())
    return s if len(s) <= limite else s[: max(0, limite - 1)] + "…"


def numero(n: object) -> str:
    """Inteiro em pt-BR: 1234567 -> 1.234.567."""
    try:
        return f"{int(n):,}".replace(",", ".")
    except (TypeError, ValueError):
        return str(n)


def quando(ts: int | float | None, milissegundos: bool = False) -> str:
    if ts is None:
        return "-"
    s = float(ts) / (1000 if milissegundos else 1)
    return dt.datetime.fromtimestamp(s).strftime("%Y-%m-%d %H:%M")


def duracao(segundos: float) -> str:
    s = int(max(0, segundos))
    if s >= 86_400:
        return f"{s // 86_400}d {s % 86_400 // 3600}h"
    if s >= 3_600:
        return f"{s // 3_600}h {s % 3_600 // 60}m"
    if s >= 60:
        return f"{s // 60}m {s % 60}s"
    return f"{s}s"


def desde_quando(valor: str | None) -> int | None:
    """`7d`, `12h`, `30m` ou `AAAA-MM-DD` → segundos Unix; None = sem limite."""
    if not valor:
        return None
    m = re.fullmatch(r"(\d+)([dhm])", valor.strip().lower())
    if m:
        mult = {"d": 86_400, "h": 3_600, "m": 60}[m.group(2)]
        return int(dt.datetime.now().timestamp()) - int(m.group(1)) * mult
    try:
        return int(dt.datetime.strptime(valor, "%Y-%m-%d").timestamp())
    except ValueError:
        raise SystemExit(f"data ou período inválido: {valor!r} (use 7d, 12h ou 2026-12-01)")


# ------------------------------------------------------------------ saída


def imprimir_json(dados: object) -> None:
    print(json.dumps(dados, ensure_ascii=False, indent=2, default=str))


def tabela(linhas: list[sqlite3.Row] | list[dict], limite_coluna: int = 60) -> None:
    """Imprime linhas de banco alinhadas, cortando coluna larga."""
    if not linhas:
        print("(nenhuma linha)")
        return
    colunas = list(linhas[0].keys())
    celulas = [[cortar(l[c], limite_coluna) for c in colunas] for l in linhas]
    larguras = [max(len(c), *(len(l[i]) for l in celulas)) for i, c in enumerate(colunas)]
    print("  ".join(c.ljust(w) for c, w in zip(colunas, larguras)))
    print("  ".join("-" * w for w in larguras))
    for l in celulas:
        print("  ".join(v.ljust(w) for v, w in zip(l, larguras)))


# ------------------------------------------------------------------ sql e git

_PERIGO = re.compile(
    r"\b(insert|update|delete|drop|alter|create|replace|vacuum|attach|detach|reindex|truncate)\b",
    re.I,
)


def sql_seguro(sql: str) -> bool:
    """Só leitura: SELECT/WITH/EXPLAIN e PRAGMA de consulta (sem `=`)."""
    limpo = re.sub(r"--[^\n]*|/\*.*?\*/", " ", sql, flags=re.S).strip()
    if not limpo:
        return False
    primeira = limpo.split(None, 1)[0].lower()
    if primeira == "pragma":
        return "=" not in limpo
    if primeira not in ("select", "with", "explain"):
        return False
    return not _PERIGO.search(limpo)


def git(pasta: Path, *args: str) -> subprocess.CompletedProcess:
    return subprocess.run(
        ["git", "-C", str(pasta), *args],
        capture_output=True,
        text=True,
        errors="replace",
        timeout=60,
    )
