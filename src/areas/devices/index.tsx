/** Área "Dispositivos" (tela 08 do mockup): aparelhos à esquerda, o painel do Screen-Mirror no quadro e os dados do aparelho à direita. */
import { useState } from "react";
import { api, type Device, type DeviceList, type MirrorStatus } from "@/api";
import { AreaHeader, Btn, Chip, SideHeading, SideItem, SideList, StatusDot, AreaStatus } from "@/ui";
import { ApkBar } from "@/views/devices/ApkBar";
import { useScreenMirror } from "@/views/devices/useScreenMirror";
import "./devices-area.css";

const STATE_LABEL: Record<string, string> = {
  device: "conectado",
  unauthorized: "autorize a depuração no celular",
  offline: "offline",
};

/** O mesmo estado, curto, para a lista de 200 px: lá o recado inteiro não cabe. */
const STATE_META: Record<string, string> = { unauthorized: "não autorizado" };

/**
 * Quatro das cinco abas desta área existiam só para dizer que não existem.
 *
 * Logcat, Apps, Arquivos e Rede não têm tela nativa no Argus — cada uma abria
 * um painel inteiro cuja única frase mandava olhar a moldura ao lado, onde o
 * Logcat e os Arquivos de verdade estão. O resultado eram duas fileiras de aba
 * na mesma tela, com "Logcat" e "Arquivos" escritos duas vezes cada, apontando
 * para coisas diferentes.
 *
 * Sobrou o que é real: os dados do aparelho e a configuração do sidecar. O
 * roteiro do que falta virou uma linha no fim do painel, em vez de quatro abas
 * vazias. Quando alguma dessas telas existir de verdade, a fileira volta.
 */
const SEM_TELA_NATIVA = "Logcat, Apps, Arquivos e Rede (AllSeenEye) ainda não têm tela nativa no Argus: eles estão no painel do Screen-Mirror, ao lado.";

/** O que falta para o Screen-Mirror poder iniciar (null = pronto). */
function missing(s: MirrorStatus): string | null {
  if (!s.dir) return "Screen-Mirror não encontrado. Informe a pasta do projeto no painel à direita.";
  if (!s.node) return "Node.js não encontrado no PATH. O Screen-Mirror precisa do Node 22.18 ou mais novo.";
  if (s.nodeTooOld) return `Node.js ${s.node} é antigo demais. Instale o 22.18 ou mais novo.`;
  if (s.needsInstall) return `Dependências não instaladas. Rode \`npm install\` em ${s.dir}.`;
  return null;
}

const portOf = (url: string | null) => url?.match(/:(\d+)/)?.[1] ?? "?";
const devName = (d: Device) => d.model ?? d.serial;

/**
 * Painel da direita recolhido. Fica no localStorage porque é preferência de
 * quem usa, não estado da sessão: numa tela grande o espelho é o que importa,
 * e os dados do aparelho só se olham de vez em quando.
 */
const PANE_KEY = "argus.devices.pane";

/** Painel da direita recolhível, lembrado entre aberturas. */
function usePainel() {
  const [paneOpen, setPaneOpen] = useState(() => localStorage.getItem(PANE_KEY) !== "off");
  const togglePane = () =>
    setPaneOpen((on) => {
      localStorage.setItem(PANE_KEY, on ? "off" : "on");
      return !on;
    });
  return [paneOpen, togglePane] as const;
}

export default function DevicesArea() {
  const m = useScreenMirror(missing);
  const { status, list, devices, error, busy, url, problem } = m;
  const [frameKey, setFrameKey] = useState(0);
  const [sel, setSel] = useState<string | null>(null);
  const [paneOpen, togglePane] = usePainel();

  const current = devices.find((d) => d.serial === sel) ?? devices[0];
  // No quadro, o painel abre no modo só tela do Screen-Mirror: o espelho e a
  // coluna de ferramentas ao lado. Logcat, arquivos e o resto ficam no "abrir
  // fora". O aparelho só vai no endereço depois que o usuário escolhe um aqui;
  // antes disso o painel usa o último que ele mesmo lembrou.
  const frameUrl = url ? `${url}${url.includes("?") ? "&" : "?"}tela=1${sel ? `&serial=${encodeURIComponent(sel)}` : ""}` : null;

  return (
    <div className="ui-area">
      <ListaAparelhos devices={devices} current={current} onSelect={setSel} url={url} list={list} />

      <div className="ui-area-main">
        <AreaHeader
          title={
            current ? (
              <>
                Dispositivos <span className="ui-mut">/</span> {devName(current)}
              </>
            ) : (
              "Dispositivos"
            )
          }
          actions={<AcoesCabecalho m={m} paneOpen={paneOpen} onTogglePane={togglePane} />}
        >
          {current && (
            <Chip tone={current.state === "device" ? "ok" : "warn"}>{current.connection === "wifi" ? "Wi-Fi" : "USB"}</Chip>
          )}
        </AreaHeader>

        {error && <div className="dva-err">{error}</div>}

        <div className="dva-center">
          {/*
            * O quadro ganhou legenda. O que está aqui dentro é o painel do
            * Screen-Mirror, outro aplicativo servido em 127.0.0.1 — com cor,
            * fonte e botões próprios. Sem dizer isso, ele parecia um pedaço
            * mal-acabado do Argus; dito, vira o que é, uma janela para outro
            * programa. É mais honesto que tentar disfarçar o que não é nosso.
            */}
          <div className="dva-phone">
            <div className="dva-phone-cap">
              <span>Painel do Screen-Mirror</span>
              {url && (
                <button type="button" className="dva-phone-link" title="Abrir o painel numa janela do navegador" onClick={() => void api.systemOpenUrl(url)}>
                  abrir fora
                </button>
              )}
            </div>
            {url ? (
              <iframe
                key={frameKey}
                src={frameUrl ?? url}
                title="Painel do Screen-Mirror"
                allow="clipboard-read; clipboard-write; fullscreen"
              />
            ) : (
              <div className="dva-phone-empty ui-mut">{problem ?? (busy ? "iniciando…" : "espelho parado")}</div>
            )}
          </div>

          {paneOpen && <PainelDados m={m} current={current} onRecarregar={() => setFrameKey((k) => k + 1)} />}
        </div>

        {/*
          * O PID saiu da barra e virou dica do estado do sidecar: número de
          * processo é dado de depuração, e barra permanente não é lugar de
          * depuração — quem precisa dele está investigando, e aí passa o mouse.
          */}
        <AreaStatus>
          <span title={status?.pid != null ? `processo do sidecar: PID ${status.pid}` : undefined}>
            {url ? `sidecar Screen-Mirror ok · :${portOf(url)}` : `sidecar Screen-Mirror ${busy ? "iniciando" : "parado"}`}
          </span>
        </AreaStatus>
      </div>
    </div>
  );
}

type Mirror = ReturnType<typeof useScreenMirror>;

/** Coluna da esquerda: aparelhos, estado do sidecar e o atalho de pareamento. */
function ListaAparelhos({
  devices,
  current,
  onSelect,
  url,
  list,
}: {
  devices: Device[];
  current: Device | undefined;
  onSelect: (serial: string) => void;
  url: string | null;
  list: DeviceList | null;
}) {
  return (
    <SideList width={200} label="Aparelhos">
      <SideHeading>Aparelhos</SideHeading>
      {devices.map((d) => (
        <SideItem
          key={d.serial}
          on={current?.serial === d.serial}
          onClick={() => onSelect(d.serial)}
          icon={<StatusDot tone={d.state === "device" ? "ok" : "warn"} />}
          meta={d.state !== "device" ? STATE_META[d.state] ?? STATE_LABEL[d.state] ?? d.state : d.connection === "wifi" ? "Wi-Fi" : undefined}
          title={d.state !== "device" ? `${d.serial} — ${STATE_LABEL[d.state] ?? d.state}` : d.serial}
        >
          {devName(d)}
        </SideItem>
      ))}
      {url && list && devices.length === 0 && <div className="dva-none ui-mut ui-sm">Nenhum celular conectado por ADB.</div>}
      {!url && <div className="dva-none ui-mut ui-sm">Sidecar parado.</div>}
      <SideItem title="O pareamento por Wi-Fi é feito no painel do Screen-Mirror, ao lado.">
        <span className="ui-mut">+ Parear por Wi-Fi</span>
      </SideItem>
    </SideList>
  );
}

/** APK, MCP dos agentes, painel e iniciar/parar. */
function AcoesCabecalho({ m, paneOpen, onTogglePane }: { m: Mirror; paneOpen: boolean; onTogglePane: () => void }) {
  const { status, devices, busy, url, problem } = m;
  return (
    <>
      {url && <ApkBar devices={devices} />}
      {/*
        * O chip do MCP vive aqui, e não no painel da direita: é um
        * interruptor que vale para as conversas inteiras, não um dado
        * deste aparelho — e, no painel, sumia junto quando ele fosse
        * recolhido.
        */}
      {status?.dir && <McpChip status={status} busy={busy} onToggle={() => m.setAgents(!status.agentsMcp)} />}
      <Btn
        variant="ghost"
        small
        aria-pressed={paneOpen}
        title={paneOpen ? "Recolher os dados do aparelho e dar a largura toda ao espelho" : "Mostrar os dados do aparelho"}
        onClick={onTogglePane}
      >
        {paneOpen ? "Recolher painel" : "Dados do aparelho"}
      </Btn>
      {url ? (
        <Btn variant="ghost" small onClick={m.stop} disabled={busy}>
          Parar
        </Btn>
      ) : (
        <Btn small onClick={m.start} disabled={busy || !status || !!problem}>
          {busy ? "Iniciando…" : "Iniciar"}
        </Btn>
      )}
    </>
  );
}

function McpChip({ status, busy, onToggle }: { status: MirrorStatus; busy: boolean; onToggle: () => void }) {
  return (
    <Chip
      tone={status.agentsMcp ? "ok" : undefined}
      onClick={busy ? undefined : onToggle}
      title="Claude e Codex recebem as ferramentas do Screen-Mirror (mcp__screen-mirror__*). Clique para alternar."
    >
      {status.agentsMcp ? "MCP liberado" : "MCP desligado"}
    </Chip>
  );
}

/** Painel da direita: dados do aparelho, pasta do Screen-Mirror e atalhos. */
function PainelDados({ m, current, onRecarregar }: { m: Mirror; current: Device | undefined; onRecarregar: () => void }) {
  const { list, busy, url, dirInput, setDirInput, saveDir } = m;
  return (
    <div className="dva-tools">
      <div className="dva-pane">
        <div className="dva-info">
          {current ? (
            <dl>
              <dt>Modelo</dt>
              <dd>{current.model ?? "—"}</dd>
              <dt>Serial</dt>
              <dd className="ui-mono">{current.serial}</dd>
              <dt>Estado</dt>
              <dd>{STATE_LABEL[current.state] ?? current.state}</dd>
              <dt>Conexão</dt>
              <dd>{current.connection === "wifi" ? "Wi-Fi" : "USB"}</dd>
              <dt>Espelhando</dt>
              <dd>{list?.mirroring.includes(current.serial) ? "sim" : "não"}</dd>
            </dl>
          ) : (
            <p className="ui-mut">Nenhum aparelho selecionado.</p>
          )}
          <label className="dva-field">
            <span className="ui-sm ui-mut">Pasta do projeto Screen-Mirror</span>
            <div className="dva-row">
              <input
                value={dirInput}
                placeholder="D:\…\Screen-Mirror"
                onChange={(e) => setDirInput(e.target.value)}
                onKeyDown={(e) => e.key === "Enter" && saveDir()}
              />
              <Btn variant="ghost" small onClick={saveDir} disabled={busy || !dirInput.trim()}>
                Salvar
              </Btn>
            </div>
          </label>
          {url && (
            <div className="dva-row">
              <Btn variant="ghost" small onClick={onRecarregar}>
                Recarregar espelho
              </Btn>
              <Btn variant="ghost" small onClick={() => void api.systemOpenUrl(url)}>
                Abrir no navegador
              </Btn>
            </div>
          )}
          <p className="ui-sm ui-mut">
            O Screen-Mirror roda só em 127.0.0.1, numa porta livre escolhida pelo Argus, e é encerrado junto
            com a janela.
          </p>
          <p className="ui-sm ui-mut">{SEM_TELA_NATIVA}</p>
        </div>
      </div>
    </div>
  );
}
