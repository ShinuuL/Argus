#!/usr/bin/env python3
"""Valida a skill `estilos-ui`: regras locais, páginas dos estilos e fontes.

Confere os arquivos embutidos em `crates/core/assets/skills/estilos-ui/` contra
as regras da skill e, se a rede estiver disponível, abre cada página
`https://www.uistyleguide.com/style/<slug>` do catálogo e as fontes
complementares citadas no SKILL.md.

Uso (não precisa de dependência, só a biblioteca padrão do Python 3.10+):

    python3 scripts/validar-estilos-ui.py
    python3 scripts/validar-estilos-ui.py --offline
    python3 scripts/validar-estilos-ui.py --limite 10
    python3 scripts/validar-estilos-ui.py --slug glassmorphism --slug bento-grids
    python3 scripts/validar-estilos-ui.py --mockup .argus/mockups/tela.html
    python3 scripts/validar-estilos-ui.py --json

Saída: uma linha por verificação que falha e um resumo por grupo. Código de
saída 0 quando tudo passa, 1 quando alguma verificação falha.
"""

from __future__ import annotations

import argparse
import concurrent.futures as futures
import json
import re
import sys
import urllib.error
import urllib.request
from pathlib import Path

def achar_raiz() -> Path:
    """Raiz do repositório do Argus a partir da pasta atual (o script pode
    rodar da pasta de dados, longe do repo)."""
    for p in [Path.cwd(), *Path.cwd().parents]:
        if (p / "crates/core/assets/skills/estilos-ui/SKILL.md").is_file():
            return p
    return Path(__file__).resolve().parent.parent


RAIZ = achar_raiz()
SKILL = RAIZ / "crates/core/assets/skills/estilos-ui/SKILL.md"
CATALOGO = RAIZ / "crates/core/assets/skills/estilos-ui/catalogo.md"
BASE_ESTILOS = "https://www.uistyleguide.com/style/"

# Fontes complementares citadas no SKILL.md e no catalogo.md.
FONTES = [
    ("Refero Styles", "https://styles.refero.design/"),
    ("Taste Skill", "https://github.com/Leonxlnx/taste-skill"),
    ("Awesome Frontend Skills", "https://github.com/finfin/awesome-frontend-skills"),
    ("Oil UI", "https://github.com/oil-oil/oil-ui"),
]

UA = "Mozilla/5.0 (compatible; Argus/validar-estilos-ui)"
TETO_MOCKUP = 2 * 1024 * 1024


class Relatorio:
    """Guarda cada verificação para o resumo, o modo verboso e o JSON."""

    def __init__(self) -> None:
        self.itens: list[dict] = []

    def confere(self, ok: bool, grupo: str, regra: str, detalhe: str = "") -> bool:
        self.itens.append({"ok": bool(ok), "grupo": grupo, "regra": regra, "detalhe": detalhe})
        return bool(ok)

    @property
    def falhas(self) -> list[dict]:
        return [i for i in self.itens if not i["ok"]]

    def do_grupo(self, grupo: str) -> list[dict]:
        return [i for i in self.itens if i["grupo"] == grupo]


def ler(caminho: Path) -> str:
    return caminho.read_text(encoding="utf-8")


def slugs_do_catalogo(texto: str) -> list[str]:
    """Linhas de tabela `| slug | estilo | resumo |`; ignora cabeçalho e régua."""
    slugs = []
    for linha in texto.splitlines():
        m = re.match(r"^\| ([a-z0-9-]+) \|", linha)
        if not m:
            continue
        slug = m.group(1)
        if slug == "slug" or set(slug) == {"-"}:
            continue
        slugs.append(slug)
    return slugs


def categorias_do_catalogo(texto: str) -> list[str]:
    """Seções `##` que contêm pelo menos uma linha de estilo."""
    categorias: list[str] = []
    atual = None
    for linha in texto.splitlines():
        if linha.startswith("## "):
            atual = linha[3:].strip()
        elif atual and re.match(r"^\| [a-z0-9-]+ \|", linha):
            if atual not in categorias:
                categorias.append(atual)
    return categorias


def validar_arquivos(rel: Relatorio) -> tuple[list[str], dict[str, str]]:
    grupo = "arquivos"
    rel.confere(SKILL.is_file(), grupo, "SKILL.md existe", str(SKILL))
    rel.confere(CATALOGO.is_file(), grupo, "catalogo.md existe", str(CATALOGO))
    if not (SKILL.is_file() and CATALOGO.is_file()):
        return [], {}

    skill = ler(SKILL)
    catalogo = ler(CATALOGO)

    cabecalho = re.match(r"^---\nname: estilos-ui\ndescription: ([^\n]+)\n---\n", skill)
    rel.confere(cabecalho is not None, grupo, "frontmatter com name e description")
    rel.confere("<!-- argus-estilos-ui" in skill, grupo, "marca do Argus no SKILL.md")
    rel.confere(".argus/mockups/" in skill, grupo, "mockups em .argus/mockups/")

    obrigatorios = {
        "argus-ask": "pergunta pelo bloco argus-ask",
        "de 2 a 5 variações": "até 5 mockups por pergunta",
        "1280": "largura de desktop no seletor",
        "390": "largura de celular no seletor",
        "wcag aa": "contraste WCAG AA",
        "prefers-reduced-motion": "respeita movimento reduzido",
        "prefers-reduced-transparency": "respeita transparência reduzida",
        "passe de subtração": "passe de subtração",
    }
    baixo = skill.lower()
    for termo, regra in obrigatorios.items():
        rel.confere(termo in baixo, grupo, regra, f"falta {termo!r}")

    nomes: dict[str, str] = {}
    for linha in catalogo.splitlines():
        m = re.match(r"^\| ([a-z0-9-]+) \| ([^|]+?) \|", linha)
        if m and m.group(1) != "slug" and set(m.group(1)) != {"-"}:
            nomes[m.group(1)] = m.group(2).strip()

    slugs = slugs_do_catalogo(catalogo)
    rel.confere(len(slugs) == 67, grupo, "catálogo com 67 estilos", f"achei {len(slugs)}")
    rel.confere(len(set(slugs)) == len(slugs), grupo, "slugs sem repetição")
    invalidos = [s for s in slugs if not re.fullmatch(r"[a-z0-9]+(-[a-z0-9]+)*", s)]
    rel.confere(not invalidos, grupo, "slugs em minúsculas com hífen", ", ".join(invalidos))

    categorias = categorias_do_catalogo(catalogo)
    rel.confere(len(categorias) == 10, grupo, "10 categorias de estilo", f"achei {len(categorias)}")

    return slugs, nomes


def buscar(url: str, timeout: int) -> tuple[int, str, str]:
    """GET simples: devolve (status, url final, começo do corpo em texto)."""
    pedido = urllib.request.Request(url, headers={"User-Agent": UA, "Accept": "text/html,*/*"})
    with urllib.request.urlopen(pedido, timeout=timeout) as resposta:
        corpo = resposta.read(65536).decode("utf-8", "replace")
        return resposta.status, resposta.geturl(), corpo


def validar_pagina(slug: str, timeout: int) -> tuple[str, bool, str]:
    url = BASE_ESTILOS + slug
    try:
        status, final, corpo = buscar(url, timeout)
    except urllib.error.HTTPError as e:
        return slug, False, f"HTTP {e.code}"
    except (urllib.error.URLError, OSError, TimeoutError) as e:
        return slug, False, f"{type(e).__name__}: {e}"
    if status != 200:
        return slug, False, f"HTTP {status}"
    if final.rstrip("/") != url.rstrip("/"):
        return slug, False, f"redirecionou para {final}"
    canon = re.search(r'<link rel="canonical" href="([^"]+)"', corpo)
    if canon and canon.group(1).rstrip("/") != url.rstrip("/"):
        return slug, False, f"canonical aponta para {canon.group(1)}"
    return slug, True, "200"


def validar_fonte(nome: str, url: str, timeout: int) -> tuple[str, bool, str]:
    try:
        status, final, _ = buscar(url, timeout)
    except urllib.error.HTTPError as e:
        return nome, False, f"HTTP {e.code}"
    except (urllib.error.URLError, OSError, TimeoutError) as e:
        return nome, False, f"{type(e).__name__}: {e}"
    if status != 200:
        return nome, False, f"HTTP {status}"
    if final != url:
        return nome, True, f"200 (redirecionou para {final})"
    return nome, True, "200"


def validar_mockup(rel: Relatorio, caminho: Path) -> None:
    """Heurística das regras de mockup da skill sobre um HTML gerado."""
    grupo = "mockup"
    rel.confere(caminho.is_file(), grupo, "arquivo existe", str(caminho))
    if not caminho.is_file():
        return

    tamanho = caminho.stat().st_size
    rel.confere(
        tamanho <= TETO_MOCKUP,
        grupo,
        "até 2 MB",
        f"{tamanho / 1024:.0f} KB",
    )

    html = caminho.read_text(encoding="utf-8", errors="replace")

    externos: set[str] = set()
    for padrao in (
        r"""(?:src|href)\s*=\s*["'](https?://[^"']+)""",
        r"""(?:src|href)\s*=\s*["'](//[^"']+)""",
        r"""url\(\s*["']?(https?://[^)"'\s]+)""",
        r"""url\(\s*["']?(//[^)"'\s]+)""",
        r"""@import\s+(?:url\()?\s*["'](https?://[^"']+)""",
    ):
        for m in re.finditer(padrao, html, re.I):
            externos.add(m.group(1))
    # xmlns de SVG não é recurso carregado.
    externos = {u for u in externos if not u.startswith(("http://www.w3.org/", "https://www.w3.org/"))}
    rel.confere(not externos, grupo, "nada externo (CSS, JS, fonte, imagem)", ", ".join(sorted(externos)))

    rotulos = {
        m.group(1).upper()
        for m in re.finditer(r"(?i)(?:varia[cç][aã]o|op[cç][aã]o|dire[cç][aã]o)\s*[:\-–]?\s*([A-E])\b", html)
    }
    rel.confere(len(rotulos) >= 2, grupo, "variações rotuladas", ", ".join(sorted(rotulos)) or "nenhuma")
    rel.confere("1280" in html and "390" in html, grupo, "seletor de largura 1280/390")
    rel.confere('name="viewport"' in html or "name='viewport'" in html, grupo, "meta viewport")

    if re.search(r"\b(?:animation|transition)\s*:", html):
        rel.confere("prefers-reduced-motion" in html, grupo, "movimento reduzido quando anima")


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Valida a skill estilos-ui e as páginas do catálogo.")
    parser.add_argument("--offline", action="store_true", help="só as regras locais, sem rede")
    parser.add_argument("--slug", action="append", default=[], help="confere só este slug (pode repetir)")
    parser.add_argument("--limite", type=int, default=0, help="máximo de páginas de estilo a conferir")
    parser.add_argument("--paralelo", type=int, default=6, help="pedidos simultâneos (padrão 6)")
    parser.add_argument("--timeout", type=int, default=25, help="segundos por pedido (padrão 25)")
    parser.add_argument("--mockup", action="append", default=[], help="valida um HTML de mockup gerado")
    parser.add_argument("--verboso", action="store_true", help="mostra também o que passou")
    parser.add_argument("--json", action="store_true", help="saída em JSON")
    args = parser.parse_args(argv)

    rel = Relatorio()
    slugs, _ = validar_arquivos(rel)

    for caminho in args.mockup:
        validar_mockup(rel, Path(caminho).expanduser())

    if not args.offline:
        alvo = args.slug or slugs
        if args.limite > 0:
            alvo = alvo[: args.limite]
        if alvo:
            with futures.ThreadPoolExecutor(max_workers=max(1, min(args.paralelo, 12))) as pool:
                resultados = list(pool.map(lambda s: validar_pagina(s, args.timeout), alvo))
            for slug, ok, detalhe in resultados:
                rel.confere(ok, "paginas", f"página do estilo {slug}", detalhe)
        for nome, url in FONTES:
            nome, ok, detalhe = validar_fonte(nome, url, args.timeout)
            rel.confere(ok, "fontes", f"fonte {nome}", detalhe)

    if args.json:
        print(json.dumps(rel.itens, ensure_ascii=False, indent=2))
    else:
        grupos: list[str] = []
        for item in rel.itens:
            if item["grupo"] not in grupos:
                grupos.append(item["grupo"])
        for grupo in grupos:
            itens = rel.do_grupo(grupo)
            falhas = [i for i in itens if not i["ok"]]
            if args.verboso:
                for i in itens:
                    marca = "ok   " if i["ok"] else "FALHA"
                    detalhe = f" ({i['detalhe']})" if i["detalhe"] else ""
                    print(f"{marca} [{grupo}] {i['regra']}{detalhe}")
            else:
                for i in falhas:
                    detalhe = f" ({i['detalhe']})" if i["detalhe"] else ""
                    print(f"FALHA [{grupo}] {i['regra']}{detalhe}")
                print(f"     [{grupo}] {len(itens) - len(falhas)}/{len(itens)} verificações ok")
        total = len(rel.itens)
        falhas = len(rel.falhas)
        print(f"\nResumo: {total - falhas}/{total} verificações ok, {falhas} falha(s)")

    return 1 if rel.falhas else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
