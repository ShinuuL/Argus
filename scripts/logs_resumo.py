#!/usr/bin/env python3
"""Resume os logs do Argus antes de alguém abrir os arquivos.

Agrega por provedor, tipo de linha, nível e mensagem, junta as latências por
etapa e esconde credencial. Lê os N arquivos mais recentes por padrão (a pasta
de logs chega a centenas de MB).

Uso:
    python3 scripts/logs_resumo.py
    python3 scripts/logs_resumo.py --desde 2d --erros
    python3 scripts/logs_resumo.py --grep opencode --tudo
    python3 scripts/logs_resumo.py --json --top 20
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import re
import sys
from collections import Counter
from pathlib import Path

from argus_comum import cortar, desde_quando, imprimir_json, numero, pasta_dados

CAMPOS = re.compile(r'(\w+)=("(?:[^"\\]|\\.)*"|\S*)')
ISO = re.compile(r"^(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z)\s+(.*)$")
LEVEL = re.compile(r"\blevel=([A-Za-z]+)")
LAT = re.compile(r"^lat\s+(\w+)=(\d+)")
SEGREDO = re.compile(
    r"(sk-[A-Za-z0-9_-]{8,}|gh[pousr]_[A-Za-z0-9]{8,}|Bearer\s+[A-Za-z0-9._-]+|(?:api[_-]?key|token|senha)\s*[=:]\s*\S+)",
    re.I,
)
NIVEL_RUIM = {"error", "erro", "warn", "warning", "fatal", "panic"}


def mascarar(texto: str) -> str:
    return SEGREDO.sub("***", texto)


def campos(linha: str) -> dict[str, str]:
    return {k: v.strip('"') for k, v in CAMPOS.findall(linha)}


def ts(valor: str) -> float | None:
    try:
        return dt.datetime.fromisoformat(valor.replace("Z", "+00:00")).timestamp()
    except (ValueError, AttributeError):
        return None


def rotulo(tipo: str, resto: str) -> str:
    """Nome curto e estável para agrupar: `out tool_use write`, `cmd opencode`..."""
    if tipo in ("out", "in"):
        try:
            v = json.loads(resto[len(tipo) :].strip())
        except (json.JSONDecodeError, ValueError):
            return cortar(re.sub(r"\d+", "N", resto), 100)
        nome = f"{tipo} {v.get('type', '')}".strip()
        parte = v.get("part")
        if isinstance(parte, dict):
            nome = f"{nome} {parte.get('type', '')}".strip()
            if parte.get("tool"):
                nome += f" {parte['tool']}"
        return nome
    return re.sub(r"\d+", "N", resto)


def parece_erro(linha: str, tipo: str, nivel: str) -> bool:
    if nivel.lower() in NIVEL_RUIM or tipo in ("err", "error"):
        return True
    baixo = linha.lower()
    return '"level":"error"' in baixo or '"iserror":true' in baixo or '"status":"error"' in baixo


def arquivos_de_log(base: Path, desde: float | None, tudo: bool, limite: int) -> list[Path]:
    arquivos = sorted((f for f in base.iterdir() if f.is_file() and f.suffix == ".log"), key=lambda f: f.stat().st_mtime, reverse=True)
    if desde and not tudo:
        arquivos = [f for f in arquivos if f.stat().st_mtime >= desde - 86_400]
    if not tudo and limite > 0:
        arquivos = arquivos[:limite]
    return arquivos


def agregar(arquivos: list[Path], desde, grep, niveis, limite_erros) -> dict:
    r = {
        "provedores": Counter(),
        "tipos": Counter(),
        "niveis": Counter(),
        "mensagens": Counter(),
        "latencias": {},
        "erros": [],
        "linhas": 0,
        "tamanho": 0,
        "primeiro": None,
        "ultimo": None,
    }
    for arquivo in arquivos:
        r["tamanho"] += arquivo.stat().st_size
        m = re.match(r"[a-zA-Z]+", arquivo.name)
        provedor = m.group(0).lower() if m else "?"
        with open(arquivo, encoding="utf-8", errors="replace") as f:
            for n, linha in enumerate(f, 1):
                c = campos(linha)
                t = ts(c["timestamp"]) if c.get("timestamp") else None
                nivel = c.get("level", "")
                resto = linha.strip()
                mi = ISO.match(linha)
                if mi:
                    t = ts(mi.group(1)) or t
                    resto = mi.group(2)
                    mn = LEVEL.search(resto)
                    if mn:
                        nivel = mn.group(1)
                if desde and t is not None and t < desde:
                    continue
                if grep and grep.lower() not in linha.lower():
                    continue
                if niveis and nivel.lower() not in niveis:
                    continue
                r["linhas"] += 1
                r["provedores"][provedor] += 1
                r["niveis"][nivel.upper() or "(sem nível)"] += 1
                if t is not None:
                    r["primeiro"] = t if r["primeiro"] is None else min(r["primeiro"], t)
                    r["ultimo"] = t if r["ultimo"] is None else max(r["ultimo"], t)
                tipo = resto.split(None, 1)[0] if resto.split() else "?"
                r["tipos"][tipo] += 1
                ml = LAT.match(resto)
                if ml:
                    r["latencias"].setdefault(ml.group(1), []).append(float(ml.group(2)))
                else:
                    r["mensagens"][rotulo(tipo, resto)] += 1
                if parece_erro(linha, tipo, nivel) and len(r["erros"]) < limite_erros:
                    r["erros"].append({"arquivo": arquivo.name, "linha": n, "nivel": nivel or tipo, "texto": cortar(mascarar(linha), 220)})
    return r


def para_json(r: dict, top: int) -> dict:
    latencias = {
        nome: {"n": len(v), "media_ms": round(sum(v) / len(v), 1), "max_ms": max(v)}
        for nome, v in sorted(r["latencias"].items(), key=lambda x: -max(x[1]))
    }
    return {
        "arquivos_lidos": r.get("arquivos", 0),
        "tamanho_mb": round(r["tamanho"] / 1_048_576, 1),
        "linhas": r["linhas"],
        "por_provedor": dict(r["provedores"].most_common()),
        "por_tipo": dict(r["tipos"].most_common()),
        "por_nivel": dict(r["niveis"].most_common()),
        "latencias": latencias,
        "top_mensagens": [{"mensagem": m, "n": n} for m, n in r["mensagens"].most_common(top if top > 0 else len(r["mensagens"]))],
        "erros": r["erros"],
    }


def data(t: float | None) -> str:
    return dt.datetime.fromtimestamp(t).strftime("%Y-%m-%d %H:%M") if t else "-"


def mostrar(r: dict, top: int, erros: bool) -> None:
    latencias = sorted(r["latencias"].items(), key=lambda x: -max(x[1]))
    print(f"{numero(r['arquivos'])} arquivo(s) lidos · {r['tamanho'] / 1_048_576:.1f} MB · {numero(r['linhas'])} linha(s) · {data(r['primeiro'])} → {data(r['ultimo'])}")
    print("\npor provedor:")
    for k, v in r["provedores"].most_common():
        print(f"  {k:<12} {numero(v)}")
    print("\npor tipo de linha:")
    for k, v in r["tipos"].most_common(12):
        print(f"  {k:<16} {numero(v)}")
    if latencias:
        print("\nlatências (ms):")
        for nome, v in latencias[:12]:
            print(f"  {nome:<20} n {numero(len(v)):>6}  média {sum(v) / len(v):>8.1f}  máx {max(v):>8.0f}")
    print(f"\n{top if top > 0 else 'todas as'} mensagens mais repetidas:")
    for m, n in r["mensagens"].most_common(top if top > 0 else None):
        print(f"  {numero(n):>8}  {cortar(m, 150)}")
    if erros:
        print(f"\nerros/avisos ({len(r['erros'])} mostrados):")
        for e in r["erros"]:
            print(f"  {e['arquivo']}:{e['linha']}  {e['nivel']:<8} {e['texto']}")


def main(argv: list[str]) -> int:
    p = argparse.ArgumentParser(description="Resume os logs do Argus por provedor, tipo, nível e latência.")
    p.add_argument("--dir", default="", help="pasta de logs (padrão: a do Argus)")
    p.add_argument("--desde", default="", help="7d, 12h ou AAAA-MM-DD")
    p.add_argument("--arquivos", type=int, default=100, help="quantos arquivos recentes ler (0 = todos)")
    p.add_argument("--tudo", action="store_true", help="lê todos os arquivos")
    p.add_argument("--grep", default="", help="só linhas que contenham o termo")
    p.add_argument("--nivel", action="append", default=[], help="só estes níveis (pode repetir)")
    p.add_argument("--erros", action="store_true", help="mostra as linhas de erro/aviso")
    p.add_argument("--top", type=int, default=15)
    p.add_argument("--limite", type=int, default=30, help="linhas de erro mostradas")
    p.add_argument("--json", action="store_true")
    args = p.parse_args(argv)

    base = Path(args.dir) if args.dir else (pasta_dados() or Path()) / "logs"
    if not base.is_dir():
        print(f"pasta de logs não encontrada: {base}")
        return 2
    desde = desde_quando(args.desde)
    arquivos = arquivos_de_log(base, desde, args.tudo, args.arquivos)
    r = agregar(arquivos, desde, args.grep, {x.lower() for x in args.nivel}, args.limite)
    r["arquivos"] = len(arquivos)
    if args.json:
        imprimir_json(para_json(r, args.top))
        return 0
    print(f"pasta: {base}")
    mostrar(r, args.top, args.erros)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
