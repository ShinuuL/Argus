/**
 * Área "Configurações" em tela cheia (tela 12 do mockup docs/mockups/argus-telas.html):
 * menu lateral em 5 grupos com chips de estado, busca de configuração e a página
 * Permissões como tabela de ações. Reaproveita as views antigas e as APIs existentes.
 */
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { api, errorMessage, formatIntPt, NO_WINDOWS, plural, samePath, type AuditAnchor, type AutostartInfo, type Path } from "@/api";
import { CODE_FONTS, THEMES, UI_SCALES, useApp, useEditorSettings, useTheme, useWorkbench, VIDRO_PADRAO } from "@/store";
import { gravarConfig, useIlhaConfig, type Aparencia } from "@/ilha/config";
import { Btn, Seg } from "@/ui/components";
import { Chip, SideHeading, SideItem, SideList, type Tone, AreaStatus } from "@/ui";
import ProvidersView, { useProviders } from "@/views/agents";
import AutoWorkPanel from "@/views/autowork";
import DepsView from "@/views/deps";
import RemoteView from "@/views/remote";
import PetPage from "@/views/pet/Page";
import PlayerPage from "@/views/player/Page";
import { Select } from "@/shell/Select";
import AgentDefsPage from "./AgentDefs";
import PermissionsPage from "./Permissions";
import MemoryPage from "./Memory";
import { McpServers, Plugins } from "./McpServers";
import { PageBody } from "./PageBody";
import { ImagensContent } from "@/views/settings/imagens";
import { UpdatesContent } from "@/views/settings/updates";
import "@/views/settings/settings.css";
import "./settings-area.css";

type Page =
  | "aparencia"
  | "atalhos"
  | "inicializacao"
  | "provedores"
  | "subagentes"
  | "contexto"
  | "segundoplano"
  | "auditoria"
  | "pedido"
  | "memoria"
  | "permissoes"
  | "mcp"
  | "deps"
  | "auxiliares"
  | "remoto"
  | "pet"
  | "player"
  | "imagens"
  | "updates"
  | "autowork";

import { polishModeSet } from "@/views/chat/backend";
import { polishMode, setPolishModeCache, type PolishMode } from "@/views/chat/polish";

interface Item {
  id: Page;
  label: string;
  keywords: string;
}

const GROUPS: { label: string; items: Item[] }[] = [
  {
    label: "Você",
    items: [
      { id: "aparencia", label: "Aparência", keywords: "tema cores ardósia grafite noite oceano vidro fundo ilha flutuante som" },
      { id: "atalhos", label: "Atalhos", keywords: "teclado ctrl" },
    ],
  },
  {
    label: "Agentes",
    items: [
      { id: "provedores", label: "Provedores", keywords: "claude codex gemini opencode login modelo" },
      { id: "subagentes", label: "Subagentes", keywords: "agentes skills frontmatter AGENTS.md claude agents arquivo" },
      { id: "contexto", label: "Contexto", keywords: "compactar compact tokens janela resumo economia" },
      { id: "segundoplano", label: "Segundo plano", keywords: "tarefas historico retencao servidor rotina build sincronizacao subagente limpeza" },
      { id: "auditoria", label: "Auditoria", keywords: "trilha retencao prazo apagar exportar arquivo cadeia hash" },
      {
        id: "pedido",
        label: "Melhorar pedido",
        keywords: "prompt reescrever melhorar better-prompt briefing entrevista ctrl+i rascunho",
      },
      { id: "memoria", label: "Preferências e memória", keywords: "prompt global instruções obsidian notas vault lembrar" },
      { id: "permissoes", label: "Permissões", keywords: "política comandos git push permitir bloquear modo trabalho" },
      { id: "mcp", label: "Ferramentas MCP", keywords: "celular screen-mirror servidores mcp adicionar remover login oauth conectores plugins" },
      // Estava em "Extras", ao lado do mascote e do tocador de música. O que o
      // agente faz sozinho na sua pasta não é penduricalho — e o nome em
      // inglês escondia o assunto de quem lia a lista procurando por ele.
      { id: "autowork", label: "Trabalho automático", keywords: "autowork automático pendências sozinho fila trabalho" },
      {
        id: "imagens",
        label: "Imagens",
        keywords: "imagem gemini google ai studio chave api fallback gerar galeria plano free pago",
      },
    ],
  },
  {
    label: "Este computador",
    items: [
      { id: "inicializacao", label: "Inicialização", keywords: "iniciar com o windows login abrir sozinho minimizado rotinas tarefas agendadas" },
      { id: "updates", label: "Atualizações", keywords: "update atualizar versão release github instalador nsis reiniciar" },
      { id: "deps", label: "Dependências", keywords: "node npm instalar" },
      { id: "auxiliares", label: "Auxiliares", keywords: "helper elevado uac" },
      { id: "remoto", label: "Acesso remoto", keywords: "celular qr pareamento rede" },
    ],
  },
  {
    label: "Extras",
    items: [
      { id: "pet", label: "Pet", keywords: "mascote" },
      { id: "player", label: "Player", keywords: "música mídia" },
    ],
  },
];

const ALL = GROUPS.flatMap((g) => g.items);

/** Seção antiga do store (openSettings) → página nova. */
const FROM_SECTION: Record<string, Page> = { theme: "aparencia", agents: "permissoes", providers: "provedores", imagens: "imagens", updates: "updates", project: "permissoes", subagentes: "subagentes", mcp: "mcp" };

const fold = (s: string) => s.normalize("NFD").replace(/[̀-ͯ]/g, "").toLowerCase();

/**
 * Chips de estado do menu, a partir de dados reais. O chip do acesso remoto
 * também acompanha o ligar/desligar feito dentro da página (`setRemote`), senão
 * ficaria preso ao estado do momento em que as Configurações abriram.
 */
function useSideStatus(project: Path | null) {
  const providers = useProviders();
  const [deps, setDeps] = useState<number | null>(null);
  const [remote, setRemote] = useState<boolean | null>(null);
  const [mcp, setMcp] = useState<boolean | null>(null);
  useEffect(() => {
    let alive = true;
    api.remoteInfo().then((i) => alive && setRemote(i != null), () => {});
    api.devicesStatus().then((s) => alive && setMcp(s.agentsMcp), () => {});
    return () => void (alive = false);
  }, []);
  useEffect(() => {
    let alive = true;
    setDeps(null);
    if (project) api.depsAnalyze(project).then((l) => alive && setDeps(l.length), () => {});
    return () => void (alive = false);
  }, [project]);

  const chip = (text: string, tone?: Tone) => <Chip tone={tone}>{text}</Chip>;
  const meta: Partial<Record<Page, ReactNode>> = {};
  if (providers.length) meta.provedores = chip(String(providers.length), "ok");
  if (mcp != null) meta.mcp = chip(mcp ? "1" : "0");
  if (deps != null) meta.deps = deps ? chip(`${deps} falta${deps > 1 ? "m" : ""}`, "warn") : chip("ok", "ok");
  if (remote != null) meta.remoto = remote ? chip("ligado", "ok") : chip("desligado");
  return { meta, setRemote };
}

function ThemePage() {
  const theme = useTheme((s) => s.theme);
  const setTheme = useTheme((s) => s.setTheme);
  const { uiScale, setUiScale, codeFont, setCodeFont, accentColor, setAccentColor, vidroColor, setVidroColor } = useTheme();
  const ilha = useIlhaConfig();
  return (
    <PageBody title="Aparência" lead="Tema, tamanho da interface e fonte do código. Vale para toda a interface, o editor e os terminais; a escolha fica lembrada.">
      <p className="sa-group-h">Tema de cores</p>
      <div className="set-themes" role="radiogroup" aria-label="Tema de cores">
        {THEMES.map((t) => (
          <button
            key={t.id}
            role="radio"
            aria-checked={theme === t.id}
            className={theme === t.id ? "set-theme on" : "set-theme"}
            title={`Usar o tema ${t.label}`}
            onClick={() => setTheme(t.id)}
          >
            <span className="set-swatch" data-theme={t.id} aria-hidden="true">
              <span className="set-sw-side" />
              <span className="set-sw-main">
                <span className="set-sw-line" />
                <span className="set-sw-line short" />
                <span className="set-sw-btn" />
              </span>
            </span>
            <span className="set-theme-name">
              <b>{t.label}</b>
              <span className="small">{t.hint}</span>
            </span>
          </button>
        ))}
      </div>
      <div className="set-appear-rows">
        {theme === "bento" && (
          <div className="set-appear-row">
            <div>
              <b>Cor de destaque</b>
              <p className="small">Troca o violeta dos botões, da seleção e do foco. Vale só no Bento e fica lembrada.</p>
            </div>
            <div className="set-accent-actions">
              <input
                type="color"
                className="set-accent-input"
                aria-label="Cor de destaque do tema Bento"
                title="Escolher cor de destaque"
                value={accentColor ?? "#7c6df2"}
                onChange={(e) => setAccentColor(e.target.value)}
              />
              <button
                type="button"
                className="ui-btn g sm"
                disabled={!accentColor}
                onClick={() => setAccentColor(null)}
              >
                Restaurar
              </button>
            </div>
          </div>
        )}
        {theme === "vidro" && (
          <div className="set-appear-row">
            <div>
              <b>Cor do fundo</b>
              <p className="small">
                Tinge o fundo do Vidro e a ilha flutuante. O brilho fica sempre escuro, para o texto continuar legível.
              </p>
            </div>
            <div className="set-accent-actions">
              <input
                type="color"
                className="set-accent-input"
                aria-label="Cor do fundo do tema Vidro"
                title="Escolher a cor do fundo"
                value={vidroColor ?? VIDRO_PADRAO}
                onChange={(e) => setVidroColor(e.target.value)}
              />
              <button type="button" className="ui-btn g sm" disabled={!vidroColor} onClick={() => setVidroColor(null)}>
                Restaurar o jade
              </button>
            </div>
          </div>
        )}
      </div>
      <p className="sa-group-h">Ilha flutuante</p>
      <div className="set-appear-rows">
        <div className="set-appear-row">
          <div>
            <b>Aparência da ilha</b>
            <p className="small">Vidro segue o tema Vidro e a cor do fundo; OLED é uma pílula preta opaca, de contraste alto.</p>
          </div>
          <Seg
            label="Aparência da ilha"
            value={ilha.aparencia}
            options={[
              { value: "spatial", label: "Vidro" },
              { value: "oled", label: "OLED" },
            ]}
            onChange={(v) => gravarConfig({ aparencia: v as Aparencia })}
          />
        </div>
        <div className="set-appear-row">
          <div>
            <b>Esconder a ilha</b>
            <p className="small">
              Escondida, fica só uma faixa fina na borda. Passe o mouse para ver a compacta; clique nela ou deixe o mouse
              parado para abrir a completa. Avisos e pedidos abrem sozinhos.
            </p>
          </div>
          <Seg
            label="Esconder a ilha"
            value={ilha.ocultar ? "on" : "off"}
            options={[
              { value: "on", label: "Esconder" },
              { value: "off", label: "Sempre visível" },
            ]}
            onChange={(v) => gravarConfig({ ocultar: v === "on" })}
          />
        </div>
        <div className="set-appear-row">
          <div>
            <b>Som no fim do turno</b>
            <p className="small">Toca só quando nem o Argus nem a ilha estão em foco.</p>
          </div>
          <Seg
            label="Som no fim do turno"
            value={ilha.som ? "on" : "off"}
            options={[
              { value: "on", label: "Ligado" },
              { value: "off", label: "Desligado" },
            ]}
            onChange={(v) => gravarConfig({ som: v === "on" })}
          />
        </div>
        <div className="set-appear-row">
          <div>
            <b>Posição</b>
            <p className="small">Arraste a ilha para qualquer borda da tela. Aqui ela volta para o topo, no centro do monitor do Argus.</p>
          </div>
          <button type="button" className="ui-btn g sm" onClick={() => void api.ilhaReposicionar().catch(() => undefined)}>
            Reposicionar
          </button>
        </div>
      </div>
      <p className="sa-group-h">Tamanho e fonte</p>
      <div className="set-appear-rows">
        <div className="set-appear-row">
          <div>
            <b>Tamanho da interface</b>
            <p className="small">Aumenta ou diminui tudo: textos, botões e painéis.</p>
          </div>
          <Seg
            label="Tamanho da interface"
            value={String(uiScale)}
            options={UI_SCALES.map((v) => ({ value: String(v), label: `${v}%` }))}
            onChange={(v) => setUiScale(Number(v) as typeof uiScale)}
          />
        </div>
        <div className="set-appear-row">
          <div>
            <b>Fonte do editor e dos terminais</b>
            <p className="small">Só o código: arquivos abertos, diffs no editor e terminais.</p>
          </div>
          <Seg
            label="Fonte do editor e dos terminais"
            value={String(codeFont)}
            options={CODE_FONTS.map((v) => ({ value: String(v), label: `${v} px` }))}
            onChange={(v) => setCodeFont(Number(v) as typeof codeFont)}
          />
        </div>
        <div className="set-appear-row">
          <div>
            <b>Configurações do editor</b>
            <p className="small">Salvar automaticamente, formatar ao salvar, tabulação, quebra de linha, minimapa e cursor, para todos os projetos ou só um. Atalho: Ctrl+,</p>
          </div>
          <Btn variant="ghost" onClick={() => useEditorSettings.getState().openDialog(useApp.getState().selected)}>
            Abrir
          </Btn>
        </div>
      </div>
    </PageBody>
  );
}

const SHORTCUT_GROUPS: { title: string; items: [string, string][] }[] = [
  {
    title: "Paleta e painéis",
    items: [
      ["Ctrl+K", "Abrir a paleta de comandos"],
      ["Ctrl+,", "Configurações do editor"],
      ["Ctrl+.", "Mostrar ou esconder o inspetor"],
      ["Ctrl+B", "Mostrar ou esconder a lista de projetos"],
      ["Ctrl+J", "Mostrar ou esconder o painel inferior"],
      ["/", "Buscar configuração (nesta tela)"],
    ],
  },
  {
    title: "Conversas, abas e editor",
    items: [
      ["Ctrl+N", "Nova conversa"],
      ["Ctrl+Tab", "Próxima aba (Ctrl+Shift+Tab volta)"],
      ["Ctrl+W", "Fechar a aba"],
      ["Ctrl+\\", "Dividir o editor"],
    ],
  },
];

const COMPACT_OPTIONS: { value: number; label: string; hint: string }[] = [
  { value: 100_000, label: "100 mil tokens", hint: "Recorta mais cedo: o resumo vem antes de a conversa encher." },
  { value: 150_000, label: "150 mil tokens (padrão)", hint: "Nem cedo demais nem tarde demais." },
  { value: 200_000, label: "200 mil tokens", hint: "Deixa a conversa crescer mais antes de resumir." },
  { value: 400_000, label: "400 mil tokens", hint: "Só para quem precisa de muito histórico de uma vez." },
  { value: 0, label: "Nunca", hint: "Desliga os dois: por limite e por cache expirado." },
];

function ContextPage() {
  const [limit, setLimit] = useState<number | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    api.autocompactGet().then(setLimit, (e) => setErr(errorMessage(e)));
  }, []);
  const choose = (v: number) => {
    setLimit(v);
    api.autocompactSet(v).catch((e) => setErr(errorMessage(e)));
  };
  return (
    <PageBody
      title="Contexto"
      lead="Quando a conversa passa do limite, o Argus a compacta antes do próximo turno e o agente segue com um resumo. Vale para o Claude Code."
    >
      {err && <div className="err" role="alert">{err}</div>}
      <div className="ui-card sa-card sa-group">
        <p className="sa-group-h">Compactar a conversa a partir de</p>
        <div className="set-radio wide" role="radiogroup" aria-label="Compactar a conversa a partir de">
          {COMPACT_OPTIONS.map((o) => (
            <label key={o.value} className="set-radio-it">
              <input type="radio" name="autocompact" checked={limit === o.value} disabled={limit == null} onChange={() => choose(o.value)} />
              <span>
                {o.label}
                <span className="small">{o.hint}</span>
              </span>
            </label>
          ))}
          {limit != null && !COMPACT_OPTIONS.some((o) => o.value === limit) && <span className="small">Atual: {formatIntPt(limit)} tokens</span>}
        </div>
      </div>
      <div className="sa-note">
        <p>
          Com o resumo, cada ferramenta deixa de reler o histórico inteiro. O Argus também compacta a conversa parada há
          mais de 60 minutos com mais de 60 mil tokens: o cache já expirou e o próximo turno regravaria tudo.
          “Nunca” desliga os dois gatilhos.
        </p>
      </div>
    </PageBody>
  );
}

const BG_HISTORY_OPTIONS: { value: number; label: string; hint: string }[] = [
  { value: 1, label: "1 dia", hint: "Só o de ontem para cá." },
  { value: 7, label: "7 dias (padrão)", hint: "Uma semana: dá para voltar a um build da semana passada." },
  { value: 30, label: "30 dias", hint: "Um mês de servidores, rotinas e builds." },
  { value: 0, label: "Guardar tudo", hint: "Nada é apagado. O arquivo cresce sem teto." },
];

function BackgroundPage() {
  const [dias, setDias] = useState<number | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    api.bgHistoryDaysGet().then(setDias, (e) => setErr(errorMessage(e)));
  }, []);
  const choose = (v: number) => {
    setDias(v);
    api.bgHistoryDaysSet(v).catch((e) => setErr(errorMessage(e)));
  };
  return (
    <PageBody
      title="Segundo plano"
      lead="Subagentes, servidores, rotinas, builds e sincronizações ficam consultáveis por um tempo depois de terminar. O que ainda está rodando nunca é apagado; a limpeza roda ao abrir o Argus."
    >
      {err && <div className="err" role="alert">{err}</div>}
      <div className="ui-card sa-card sa-group">
        <p className="sa-group-h">Guardar o que já terminou por</p>
        <div className="set-radio wide" role="radiogroup" aria-label="Guardar o que já terminou por">
          {BG_HISTORY_OPTIONS.map((o) => (
            <label key={o.value} className="set-radio-it">
              <input type="radio" name="bghistory" checked={dias === o.value} disabled={dias == null} onChange={() => choose(o.value)} />
              <span>
                {o.label}
                <span className="small">{o.hint}</span>
              </span>
            </label>
          ))}
          {dias != null && !BG_HISTORY_OPTIONS.some((o) => o.value === dias) && <span className="small">Atual: {plural(dias, "dia", "dias")}</span>}
        </div>
      </div>
    </PageBody>
  );
}

const AUDIT_RETENTION_OPTIONS: { value: number; label: string; hint: string }[] = [
  { value: 0, label: "Guardar tudo (padrão)", hint: "Nada sai da trilha. O banco cresce sem teto." },
  { value: 90, label: "90 dias", hint: "Três meses à mão; o resto vai para arquivo." },
  { value: 180, label: "180 dias", hint: "Meio ano." },
  { value: 365, label: "1 ano", hint: "Um ano inteiro de ações na tela de Auditoria." },
];

function AuditPage() {
  const [dias, setDias] = useState<number | null>(null);
  const [ancora, setAncora] = useState<AuditAnchor | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    api.auditRetentionGet().then(setDias, (e) => setErr(errorMessage(e)));
    api.auditAnchor().then(setAncora, () => undefined);
  }, []);
  const choose = (v: number) => {
    setDias(v);
    api.auditRetentionSet(v).catch((e) => setErr(errorMessage(e)));
  };
  return (
    <PageBody
      title="Auditoria"
      lead="A trilha guarda as ações do Argus, dos agentes e do celular. Com um prazo, o que passar dele sai da trilha ao abrir o Argus, guardado antes num arquivo."
    >
      {err && <div className="err" role="alert">{err}</div>}
      <div className="ui-card sa-card sa-group">
        <p className="sa-group-h">Manter na trilha por</p>
        <div className="set-radio wide" role="radiogroup" aria-label="Manter na trilha por">
          {AUDIT_RETENTION_OPTIONS.map((o) => (
            <label key={o.value} className="set-radio-it">
              <input type="radio" name="auditretention" checked={dias === o.value} disabled={dias == null} onChange={() => choose(o.value)} />
              <span>
                {o.label}
                <span className="small">{o.hint}</span>
              </span>
            </label>
          ))}
          {dias != null && !AUDIT_RETENTION_OPTIONS.some((o) => o.value === dias) && <span className="small">Atual: {plural(dias, "dia", "dias")}</span>}
        </div>
        <p className="small">
          O arquivo é um JSONL na pasta auditoria, ao lado do banco. A verificação da cadeia continua valendo: ela
          recomeça no primeiro evento que ficou, e o arquivo termina no hash desse ponto.
        </p>
        {ancora && (
          <p className="small">
            Já saíram {plural(ancora.removed, "evento", "eventos")} por retenção. A trilha recomeça no evento {formatIntPt(ancora.seq)}; o último arquivo é {ancora.archive}.
          </p>
        )}
      </div>
    </PageBody>
  );
}

const POLISH_OPTIONS: { value: PolishMode; label: string; hint: string }[] = [
  { value: "off", label: "Desligado", hint: "O botão de melhorar pedido e o Ctrl+I somem da caixa." },
  { value: "button", label: "Só no botão (padrão)", hint: "Você decide quando vale a reescrita: o botão da caixa ou o Ctrl+I." },
  {
    value: "auto",
    label: "Em todo envio",
    hint: "O Enter reescreve e devolve o texto à caixa; o envio sai no Enter seguinte, depois de você conferir.",
  },
];

function PolishPage() {
  const [mode, setMode] = useState<PolishMode | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    polishMode().then(setMode, (e) => setErr(errorMessage(e)));
  }, []);
  const choose = (m: PolishMode) => {
    setMode(m);
    setPolishModeCache(m);
    polishModeSet(m).catch((e) => setErr(errorMessage(e)));
  };
  return (
    <PageBody
      title="Melhorar pedido"
      lead="Reescreve o rascunho antes de ele ir ao agente: objetivo, o que muda, onde, o que não mexer e como saber que ficou pronto. O que estiver ambíguo vira uma lista “Em aberto”. O texto volta para a caixa, nada é enviado sem você ver, e o Desfazer devolve o original."
    >
      {err && <div className="err" role="alert">{err}</div>}
      <div className="ui-card sa-card sa-group">
        <p className="sa-group-h">Quando melhorar o pedido</p>
        <div className="set-radio wide" role="radiogroup" aria-label="Quando melhorar o pedido">
          {POLISH_OPTIONS.map((o) => (
            <label key={o.value} className="set-radio-it">
              <input type="radio" name="polish" checked={mode === o.value} disabled={mode == null} onChange={() => choose(o.value)} />
              <span>
                {o.label}
                <span className="small">{o.hint}</span>
              </span>
            </label>
          ))}
        </div>
      </div>
      <div className="sa-note">
        <p>
          A reescrita roda um <code>claude -p</code> curto no modelo mais barato (haiku), fora da pasta do projeto e sem
          nenhuma ferramenta: ela não lê arquivo, não roda comando e não grava sessão. Texto colado de fora entra
          delimitado e marcado como dado, não como instrução. O custo aparece normalmente nas Métricas.
        </p>
        <p>
          Em projeto novo, a primeira conversa oferece a <b>entrevista de briefing</b>: o agente lê o que já existe,
          pergunta em blocos e grava o <code>BRIEFING.md</code> com escopo, restrições e critério de pronto, sem alterar
          nada. Também dá para chamar a qualquer momento com <code>/briefing</code>.
        </p>
      </div>
    </PageBody>
  );
}

function StartupPage() {
  const [info, setInfo] = useState<AutostartInfo | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    api.autostartGet().then(setInfo, (e) => setErr(errorMessage(e)));
  }, []);
  const toggle = (on: boolean) => {
    setBusy(true);
    setErr(null);
    api
      .autostartSet(on)
      .then(setInfo, (e) => setErr(errorMessage(e)))
      .finally(() => setBusy(false));
  };
  return (
    <PageBody
      title="Inicialização"
      lead="As rotinas só rodam com o Argus aberto. Para não depender de lembrar de abri-lo, ele pode iniciar minimizado junto com o sistema."
    >
      {err && <div className="err" role="alert">{err}</div>}
      <div className="ui-card sa-card sa-init">
        <label className="sa-check">
          <input type="checkbox" checked={info?.enabled ?? false} disabled={!info?.available || busy} onChange={(e) => toggle(e.target.checked)} />
          Iniciar com o sistema
        </label>
        {info && !info.available && info.reason && <p className="ui-sm ui-mut">{info.reason}</p>}
        {NO_WINDOWS && <p className="ui-sm ui-mut sa-lead">Vale só para o seu usuário do Windows e não pede permissão de administrador.</p>}
      </div>
    </PageBody>
  );
}

function ShortcutsPage() {
  return (
    <PageBody title="Atalhos" lead="Atalhos de teclado do Argus. Ainda não dá para trocar as teclas.">
      <div className="set-shortcuts">
        {SHORTCUT_GROUPS.map((g) => (
          <div className="ui-card sa-card sa-group" key={g.title}>
            <p className="sa-group-h">{g.title}</p>
            <table className="ui-t">
              <thead>
                <tr>
                  <th style={{ width: 110 }}>Tecla</th>
                  <th>Ação</th>
                </tr>
              </thead>
              <tbody>
                {g.items.map(([k, d]) => (
                  <tr key={k}>
                    <td>
                      <span className="kbd">{k}</span>
                    </td>
                    <td>{d}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        ))}
      </div>
    </PageBody>
  );
}

function McpPage() {
  const [on, setOn] = useState<boolean | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    api.devicesStatus().then((s) => setOn(s.agentsMcp), (e) => setErr(String(e)));
  }, []);
  const toggle = (v: boolean) =>
    api.devicesSetAgents(v).then((s) => setOn(s.agentsMcp), (e) => setErr(String(e)));
  return (
    <PageBody title="Ferramentas MCP" lead="Servidores MCP das conversas de agente: o do Argus (celular) e os da CLI do Claude.">
      {err && <div className="err small">{err}</div>}
      <table className="ui-t">
        <thead>
          <tr>
            <th>Servidor</th>
            <th>Descrição</th>
            <th style={{ width: 120 }}>Nas conversas</th>
          </tr>
        </thead>
        <tbody>
          <tr>
            <td className="ui-mono">screen-mirror</td>
            <td className="ui-mut">Controle do celular Android por ADB (toques, telas, logcat).</td>
            <td>
              <div className="ui-seg" role="radiogroup" aria-label="MCP do Screen-Mirror">
                <button type="button" role="radio" aria-checked={on === true} className={on ? "on-ok" : undefined} onClick={() => void toggle(true)}>
                  Ligado
                </button>
                <button type="button" role="radio" aria-checked={on === false} className={on === false ? "on" : undefined} onClick={() => void toggle(false)}>
                  Desligado
                </button>
              </div>
            </td>
          </tr>
        </tbody>
      </table>
      <McpServers />
      <Plugins />
    </PageBody>
  );
}

function SoonPage({ title, lead, text }: { title: string; lead: string; text: string }) {
  return (
    <PageBody title={title} lead={lead}>
      <div className="ui-empty sa-soon">
        <Chip>em breve</Chip>
        <span>{text}</span>
      </div>
    </PageBody>
  );
}

function AutoworkPage() {
  const projects = useApp((s) => s.projects);
  const selected = useApp((s) => s.selected);
  const [chosen, setChosen] = useState<Path | null>(null);
  const project = projects.find((p) => samePath(p.path, chosen ?? selected)) ?? projects[0] ?? null;
  return (
    <PageBody title="Trabalho automático" lead="O agente tira pendências da lista do projeto sozinho, um item por vez.">
      {project ? (
        <>
          <label className="set-field sa-narrow">
            <span className="small">Projeto</span>
            <Select ariaLabel="Projeto" value={project.path} options={projects.map((p) => ({ value: p.path, label: p.name }))} onChange={setChosen} />
          </label>
          <div className="ui-card sa-narrow">
            <AutoWorkPanel key={project.path} project={project.path} />
          </div>
        </>
      ) : (
        <p className="ui-empty">Abra uma pasta raiz para configurar os projetos.</p>
      )}
    </PageBody>
  );
}

export default function SettingsArea() {
  const section = useWorkbench((s) => s.settingsSection);
  const selected = useApp((s) => s.selected);
  const [page, setPage] = useState<Page>(FROM_SECTION[section] ?? "aparencia");
  useEffect(() => {
    setPage(FROM_SECTION[section] ?? "aparencia");
  }, [section]);
  const [query, setQuery] = useState("");
  const search = useRef<HTMLInputElement>(null);
  const { meta, setRemote } = useSideStatus(selected);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement | null;
      if (e.key !== "/" || e.ctrlKey || e.altKey || e.metaKey) return;
      if (t && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName))) return;
      if (!search.current?.offsetParent) return; // área escondida
      e.preventDefault();
      search.current.focus();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const groups = useMemo(() => {
    const q = fold(query.trim());
    if (!q) return GROUPS;
    return GROUPS.map((g) => ({ ...g, items: g.items.filter((i) => fold(`${g.label} ${i.label} ${i.keywords}`).includes(q)) })).filter(
      (g) => g.items.length,
    );
  }, [query]);

  const label = ALL.find((i) => i.id === page)?.label ?? "";

  return (
    <div className="ui-area sa">
      <SideList width={220} label="Seções de Configurações">
        <div className="sa-search">
          <input
            ref={search}
            type="search"
            placeholder="Buscar configuração…"
            aria-label="Buscar configuração"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") setQuery("");
              if (e.key === "Enter" && groups[0]?.items[0]) setPage(groups[0].items[0].id);
            }}
          />
          <span className="kbd">/</span>
        </div>
        {groups.map((g) => (
          <div key={g.label}>
            <SideHeading>{g.label}</SideHeading>
            {g.items.map((i) => (
              <SideItem key={i.id} on={page === i.id} onClick={() => setPage(i.id)} meta={meta[i.id]}>
                {i.label}
              </SideItem>
            ))}
          </div>
        ))}
        {!groups.length && <p className="ui-empty ui-sm">Nada encontrado.</p>}
      </SideList>
      {page === "permissoes" ? (
        <PermissionsPage />
      ) : (
        <div className="ui-area-main sa-main sa-page" aria-label={label}>
          {page === "aparencia" && <ThemePage />}
          {page === "atalhos" && <ShortcutsPage />}
          {page === "provedores" && (
            <PageBody title="Provedores" lead="As CLIs de agente instaladas e o login de cada uma.">
              <ProvidersView />
            </PageBody>
          )}
          {page === "subagentes" && <AgentDefsPage />}
          {page === "contexto" && <ContextPage />}
          {page === "segundoplano" && <BackgroundPage />}
          {page === "auditoria" && <AuditPage />}
          {page === "pedido" && <PolishPage />}
          {page === "memoria" && <MemoryPage />}
          {page === "mcp" && <McpPage />}
          {page === "inicializacao" && <StartupPage />}
          {page === "deps" && (
            <PageBody title="Dependências" lead="Ferramentas que faltam no projeto, cada uma com o comando de correção.">
              <DepsView />
            </PageBody>
          )}
          {page === "auxiliares" && (
            <SoonPage
              title="Auxiliares"
              lead="Processos de apoio do Argus, como o helper elevado para firewall e serviços."
              text="O Argus ainda não informa o estado dos auxiliares."
            />
          )}
          {page === "remoto" && (
            <PageBody title="Acesso remoto" lead="Use o Argus pelo celular na mesma rede.">
              <RemoteView onRunningChange={setRemote} />
            </PageBody>
          )}
          {page === "pet" && (
            <PageBody title="Pet" lead="O mascote da barra de status: o humor dele vem do uso do Argus.">
              <PetPage />
            </PageBody>
          )}
          {page === "player" && (
            <PageBody title="Player" lead="Controle a música sem sair do Argus: a mídia do sistema ou uma pasta de arquivos.">
              <PlayerPage />
            </PageBody>
          )}
          {page === "autowork" && <AutoworkPage />}
          {page === "imagens" && (
            <PageBody
              title="Imagens"
              lead="Fallback pago para quando o plano free do agente não cobre imagem. A chave do Google AI Studio vem do ambiente ou da tela (só nesta sessão); os agentes seguem com o login das CLIs oficiais."
            >
              <ImagensContent />
            </PageBody>
          )}
          {page === "updates" && (
            <PageBody
              title="Atualizações"
              lead="Verifica novas versões publicadas no GitHub Releases e instala a atualização com assinatura verificada."
            >
              <UpdatesContent />
            </PageBody>
          )}
          {/* Preferências e memória tem Salvar manual: ali o rodapé não promete salvamento automático. */}
          {page !== "memoria" && <AreaStatus>salvo automaticamente</AreaStatus>}
        </div>
      )}
    </div>
  );
}
