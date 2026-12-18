#!/usr/bin/env python3
"""Roda os gates do AGENTS.md em ordem e mostra só o que interessa.

A saída inteira de cada gate vai para um arquivo de log; no terminal fica uma
linha por gate e, quando falha, o fim do log. Assim o agente gasta poucos
tokens em vez de ler milhares de linhas de `cargo test` e `vite build`.

Uso:
    python3 scripts/gates.py                  # os gates padrão
    python3 scripts/gates.py --completo       # inclui cargo check do desktop
    python3 scripts/gates.py --so typecheck,build
    python3 scripts/gates.py --parar          # para no primeiro que falhar
    python3 scripts/gates.py --verboso --log-dir /tmp/meus-logs
"""

from __future__ import annotations

import argparse
import datetime as dt
import shutil
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass
from pathlib import Path

from argus_comum import RAIZ, cortar, duracao

@dataclass(frozen=True)
class Gate:
    nome: str
    cmd: list[str]
    timeout: int = 900


PADRAO = [
    Gate("typecheck", ["npm", "run", "typecheck"], 300),
    Gate("testes-rust", ["cargo", "test", "-q", "--workspace"], 900),
    Gate("teste-celular", ["npm", "run", "teste:celular"], 300),
    Gate("build", ["npm", "run", "build"], 600),
    Gate("sintaxe-celular", ["node", "--check", "crates/core/assets/remote/app.js"], 60),
]
DESKTOP = Gate("check-desktop", ["cargo", "check", "-q", "-p", "argus-desktop"], 600)


def segundos(n: float) -> str:
    return f"{n:.1f}".replace(".", ",") + " s"


def erro_resumido(texto: str) -> str:
    for linha in reversed(texto.splitlines()):
        if linha.strip() and ("error" in linha.lower() or "erro" in linha.lower() or "failed" in linha.lower()):
            return cortar(linha.strip(), 160)
    return ""


def rodar(gate: Gate, log_dir: Path, verboso: bool, timeout_global: int | None) -> bool:
    log = log_dir / f"{dt.datetime.now():%Y-%m-%d_%H-%M-%S}-{gate.nome}.log"
    if shutil.which(gate.cmd[0]) is None:
        print(f"FALHA {gate.nome:<16} não rodou: {gate.cmd[0]} fora do PATH")
        return False
    limite = min(gate.timeout, timeout_global) if timeout_global else gate.timeout
    inicio = time.monotonic()
    estourou = False
    try:
        with open(log, "w", encoding="utf-8", errors="replace") as saida:
            p = subprocess.run(gate.cmd, cwd=RAIZ, stdout=saida, stderr=subprocess.STDOUT, timeout=limite)
        codigo = p.returncode
    except subprocess.TimeoutExpired:
        estourou = True
        codigo = -1
    tempo = time.monotonic() - inicio

    texto = log.read_text(encoding="utf-8", errors="replace") if log.is_file() else ""
    if verboso and texto:
        print(texto)
    if codigo == 0 and not estourou:
        print(f"ok    {gate.nome:<16} {segundos(tempo)}")
        return True

    motivo = f"estourou {duracao(limite)}" if estourou else f"código {codigo}"
    print(f"FALHA {gate.nome:<16} {segundos(tempo)} · {motivo} · log: {log}")
    resumo = erro_resumido(texto)
    if resumo:
        print(f"      primeiro erro no fim: {resumo}")
    fim = [l for l in texto.splitlines() if l.strip()][-15:]
    if fim:
        print("      últimas linhas:")
        for linha in fim:
            print(f"      | {cortar(linha, 180)}")
    return False


def main(argv: list[str]) -> int:
    p = argparse.ArgumentParser(description="Roda os gates do Argus e resume a saída.")
    p.add_argument("--completo", action="store_true", help="inclui cargo check do crate Tauri")
    p.add_argument("--so", default="", help="nomes separados por vírgula (typecheck,testes-rust,...)")
    p.add_argument("--parar", action="store_true", help="para no primeiro gate que falhar")
    p.add_argument("--verboso", action="store_true", help="mostra a saída inteira de cada gate")
    p.add_argument("--timeout", type=int, default=0, help="teto em segundos por gate (0 = o de cada um)")
    p.add_argument("--log-dir", default=str(Path(tempfile.gettempdir()) / "argus-gates"))
    args = p.parse_args(argv)

    gates = list(PADRAO)
    if args.completo:
        gates.insert(2, DESKTOP)
    if args.so:
        querem = {n.strip() for n in args.so.split(",") if n.strip()}
        gates = [g for g in gates if g.nome in querem]
        faltam = querem - {g.nome for g in gates}
        if faltam:
            print(f"gate desconhecido: {', '.join(sorted(faltam))}")
            return 2
    if not gates:
        print("nenhum gate para rodar.")
        return 0

    log_dir = Path(args.log_dir)
    log_dir.mkdir(parents=True, exist_ok=True)
    print(f"{len(gates)} gate(s) · logs em {log_dir}")
    falhas = []
    for i, gate in enumerate(gates, 1):
        print(f"[{i}/{len(gates)}] {gate.nome} ...")
        if not rodar(gate, log_dir, args.verboso, args.timeout or None):
            falhas.append(gate.nome)
            if args.parar:
                break
    print(f"\nresumo: {len(gates) - len(falhas)} ok, {len(falhas)} falhou" + (f" ({', '.join(falhas)})" if falhas else ""))
    return 1 if falhas else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
