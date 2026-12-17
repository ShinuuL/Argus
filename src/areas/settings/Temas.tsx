/**
 * Configurações → Temas (mockup .argus/mockups/temas.html): o tema do Argus e o
 * da ilha flutuante, com as cores e os efeitos de cada um, e a prévia da ilha
 * presa ao lado. A ilha lê a mesma configuração (ilha/config.ts) e repinta pelo
 * evento `storage`; a prévia usa os mesmos materiais (ilha/materiais.css)
 * dentro de um `data-theme` próprio.
 */
import type { CSSProperties, ReactNode } from "react";
import { THEMES, useTheme, VIDRO_PADRAO } from "@/store";
import {
  ALFA_NEBULOSA,
  gravarConfig,
  LIVRES_PADRAO,
  useIlhaConfig,
  type Aparencia,
  type CoresLivres,
  type CoresNebulosa,
  type Intensidade,
} from "@/ilha/config";
import "@/ilha/materiais.css";
import { Seg } from "@/ui/components";
import { PageBody } from "./PageBody";

function Linha({ titulo, texto, sub, children }: { titulo: string; texto?: string; sub?: boolean; children?: ReactNode }) {
  return (
    <div className={sub ? "tm-linha tm-linha--sub" : "tm-linha"}>
      <div>
        <b>{titulo}</b>
        {texto && <p>{texto}</p>}
      </div>
      {children}
    </div>
  );
}

export default function TemasPage({ onAparencia }: { onAparencia: () => void }) {
  const { theme, setTheme, accentColor, setAccentColor, vidroColor, setVidroColor } = useTheme();
  const ilha = useIlhaConfig();
  const nebulosa = ilha.aparencia === "nebulosa";
  const temCores = ilha.aparencia !== "oled";
  const livre = (parcial: Partial<CoresLivres>) => gravarConfig({ livres: { ...ilha.livres, ...parcial } });

  return (
    <PageBody
      title="Temas"
      lead="Tema do Argus e da ilha flutuante, com as cores e os efeitos de cada um. A prévia ao lado muda na hora; a escolha fica lembrada."
    >
      <div className="tm">
        <section className="tm-opcoes">
          <p className="tm-grupo">Tema do Argus</p>
          <div className="tm-temas" role="radiogroup" aria-label="Tema do Argus">
            {THEMES.map((t) => (
              <button
                key={t.id}
                type="button"
                role="radio"
                aria-checked={theme === t.id}
                className="tm-tema"
                title={`Usar o tema ${t.label}`}
                onClick={() => setTheme(t.id)}
              >
                <i data-theme={t.id} aria-hidden="true" />
                {t.label}
                <small>{t.hint}</small>
              </button>
            ))}
          </div>
          {(theme === "bento" || theme === "vidro") && (
            <div className="tm-linhas tm-linhas--depois">
              {theme === "bento" ? (
                <Linha titulo="Cor de destaque" texto="Botões, seleção e foco. Vale só no Bento.">
                  <div className="tm-cores">
                    <input
                      type="color"
                      aria-label="Cor de destaque do tema Bento"
                      value={accentColor ?? "#7c6df2"}
                      onChange={(e) => setAccentColor(e.target.value)}
                    />
                    <button type="button" className="ui-btn g sm" disabled={!accentColor} onClick={() => setAccentColor(null)}>
                      Restaurar
                    </button>
                  </div>
                </Linha>
              ) : (
                <Linha titulo="Cor do fundo" texto="Tinge o fundo do Vidro. O brilho fica sempre escuro, para o texto continuar legível.">
                  <div className="tm-cores">
                    <input
                      type="color"
                      aria-label="Cor do fundo do tema Vidro"
                      value={vidroColor ?? VIDRO_PADRAO}
                      onChange={(e) => setVidroColor(e.target.value)}
                    />
                    <button type="button" className="ui-btn g sm" disabled={!vidroColor} onClick={() => setVidroColor(null)}>
                      Restaurar o jade
                    </button>
                  </div>
                </Linha>
              )}
            </div>
          )}

          <p className="tm-grupo">Ilha flutuante</p>
          <div className="tm-linhas">
            <Linha
              titulo="Material"
              texto="Nebulosa: fundo de espaço com estrelas. Vidro: o vidro de hoje. OLED: pílula preta de contraste alto."
            >
              <Seg
                label="Material da ilha"
                value={ilha.aparencia}
                options={[
                  { value: "nebulosa", label: "Nebulosa" },
                  { value: "spatial", label: "Vidro" },
                  { value: "oled", label: "OLED" },
                ]}
                onChange={(v) => gravarConfig({ aparencia: v as Aparencia })}
              />
            </Linha>
            {temCores && (
              <Linha
                titulo="Cores"
                texto="Do tema segue o tema do Argus. VS Code usa o azul do Dark Modern sobre um fundo quase preto, com qualquer tema."
              >
                <Seg
                  label="Cores da ilha"
                  value={ilha.cores}
                  options={[
                    { value: "tema", label: "Do tema" },
                    { value: "vscode", label: "VS Code" },
                    { value: "livre", label: "Personalizada" },
                  ]}
                  onChange={(v) => gravarConfig({ cores: v as CoresNebulosa })}
                />
              </Linha>
            )}
            {temCores && ilha.cores === "livre" && (
              <Linha titulo="Cores personalizadas" texto="O fundo fica sempre escuro, para o texto continuar legível." sub>
                <div className="tm-cores">
                  <label>
                    <input type="color" value={ilha.livres.c1} onChange={(e) => livre({ c1: e.target.value })} />
                    Cor 1
                  </label>
                  <label>
                    <input type="color" value={ilha.livres.c2} onChange={(e) => livre({ c2: e.target.value })} />
                    Cor 2
                  </label>
                  <label>
                    <input type="color" value={ilha.livres.fundo} onChange={(e) => livre({ fundo: e.target.value })} />
                    Fundo
                  </label>
                  <button type="button" className="ui-btn g sm" onClick={() => gravarConfig({ livres: LIVRES_PADRAO })}>
                    Restaurar
                  </button>
                </div>
              </Linha>
            )}
          </div>

          {nebulosa && (
            <>
              <p className="tm-grupo">Personalização da nebulosa</p>
              <div className="tm-linhas">
                <Linha titulo="Intensidade" texto="Quanto a cor da nebulosa aparece atrás dos blocos.">
                  <Seg
                    label="Intensidade da nebulosa"
                    value={ilha.intensidade}
                    options={[
                      { value: "suave", label: "Suave" },
                      { value: "media", label: "Média" },
                      { value: "forte", label: "Forte" },
                    ]}
                    onChange={(v) => gravarConfig({ intensidade: v as Intensidade })}
                  />
                </Linha>
                <Linha titulo="Estrelas">
                  <Seg
                    label="Estrelas"
                    value={ilha.estrelas ? "on" : "off"}
                    options={[
                      { value: "on", label: "Mostrar" },
                      { value: "off", label: "Esconder" },
                    ]}
                    onChange={(v) => gravarConfig({ estrelas: v === "on" })}
                  />
                </Linha>
                <Linha titulo="Movimento" texto="Deriva lenta da nebulosa. Para sozinha com movimento reduzido no sistema.">
                  <Seg
                    label="Movimento da nebulosa"
                    value={ilha.movimento ? "on" : "off"}
                    options={[
                      { value: "on", label: "Ligado" },
                      { value: "off", label: "Parado" },
                    ]}
                    onChange={(v) => gravarConfig({ movimento: v === "on" })}
                  />
                </Linha>
              </div>
            </>
          )}

          <p className="tm-grupo">Comportamento da ilha</p>
          <div className="tm-linhas">
            <Linha titulo="Esconder, som e posição" texto="Ficam em Aparência.">
              <button type="button" className="ui-btn g sm" onClick={onAparencia}>
                Abrir Aparência
              </button>
            </Linha>
          </div>
        </section>
        <Previa />
      </div>
    </PageBody>
  );
}

/**
 * A ilha como ela vai pintar, compacta e aberta, sobre um pedaço de tela. Fica
 * presa ao lado das opções (sticky) para acompanhar toda a personalização.
 */
function Previa() {
  const theme = useTheme((s) => s.theme);
  const ilha = useIlhaConfig();
  const tema = ilha.aparencia === "oled" ? "vidro" : ilha.cores === "vscode" ? "vscode" : theme;
  const [a1, a2, a3] = ALFA_NEBULOSA[ilha.intensidade];
  const vars: Record<string, string> = { "--ilha-neb-a1": a1, "--ilha-neb-a2": a2, "--ilha-neb-a3": a3 };
  if (ilha.aparencia !== "oled" && ilha.cores === "livre") {
    vars["--ilha-neb-1"] = ilha.livres.c1;
    vars["--ilha-neb-2"] = ilha.livres.c2;
    vars["--ilha-neb-fundo"] = `color-mix(in srgb, ${ilha.livres.fundo} 18%, var(--ilha-neb-escuro))`;
  }
  const nebulosa = ilha.aparencia === "nebulosa";
  const classe = (forma: string) =>
    [
      "tm-ilha",
      forma,
      `ilha--${ilha.aparencia}`,
      nebulosa && !ilha.estrelas ? "ilha--sem-estrelas" : "",
      nebulosa && !ilha.movimento ? "ilha--parada" : "",
    ]
      .filter(Boolean)
      .join(" ");
  const estilo = vars as CSSProperties;
  return (
    <aside className="tm-previa" aria-label="Prévia da ilha">
      <h2>Prévia</h2>
      <div className="tm-mesa">
        <span className="tm-rot">compacta</span>
        <div className={classe("tm-ilha--compacta")} data-theme={tema} style={estilo} role="img" aria-label="Ilha compacta">
          <span className="tm-capa" />
          <span className="tm-faixa">
            Só Tinha de Ser Com Você <small>· Elis Regina</small>
          </span>
          <span className="tm-ponto" />
          <span className="tm-num">2</span>
          <span className="tm-num tm-num--fraco">63%</span>
        </div>
        <span className="tm-rot">aberta</span>
        <div className={classe("ilha--aberta")} data-theme={tema} style={estilo} role="img" aria-label="Ilha aberta">
          <div className="tm-topo">
            <span className="tm-alca" />
            <span>2 trabalhando</span>
            <span className="tm-link">Abrir no Argus</span>
          </div>
          <div className="tm-mod tm-midia">
            <span className="tm-capa tm-capa--g" />
            <div>
              <b>Só Tinha de Ser Com Você</b>
              <small>Elis Regina · 1:42 / 3:18</small>
              <div className="tm-barra">
                <i style={{ width: "52%" }} />
              </div>
            </div>
          </div>
          <div className="tm-mod tm-uso">
            <div>
              <small>Hoje</small>
              <b className="tm-num">128,4 mil tokens</b>
              <small>US$ 3,82</small>
            </div>
            <div>
              <small>Janela de 5h</small>
              <b className="tm-num">63%</b>
              <small>renova às 14:20</small>
              <div className="tm-barra">
                <i style={{ width: "63%" }} />
              </div>
            </div>
            <div>
              <small>CPU</small>
              <b className="tm-num">18%</b>
              <small>do sistema</small>
            </div>
            <div>
              <small>Memória</small>
              <b className="tm-num">7.412 MB</b>
              <small>de 15.922 MB</small>
            </div>
          </div>
          <div className="tm-mod">
            <div className="tm-conv">
              <span className="tm-av">CC</span>
              <span>
                Corrigir foco do editor
                <small>Claude Code · trabalhando</small>
              </span>
              <span className="tm-ponto" />
            </div>
            <div className="tm-conv">
              <span className="tm-av">OC</span>
              <span>
                Permissões no Windows
                <small>OpenCode · pede permissão</small>
              </span>
            </div>
          </div>
        </div>
      </div>
    </aside>
  );
}
