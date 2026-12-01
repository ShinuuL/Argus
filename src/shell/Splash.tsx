/**
 * Abertura em tela cheia: o obturador do ícone se fecha e depois abre.
 *
 * Os três arcos chegam girando de fora, um atrás do outro, até o lugar deles
 * (é o diafragma fechando); a pupila aparece no meio; então tudo gira mais um
 * pouco, abre para fora e o véu some — e a interface, que já começou a se
 * montar por baixo, fica à vista. É o mesmo desenho de `docs/icone/argus.svg`.
 *
 * O tempo está todo em shell.css (`.sp-*`); aqui só vai o desenho. Quem monta
 * e desmonta é o Shell, que mede os mesmos marcos em milissegundos.
 */
export function Splash() {
  return (
    <div className="sp" aria-hidden="true">
      <svg className="sp-mark" viewBox="0 0 1024 1024" width="168" height="168" fill="none">
        <g strokeWidth="110" strokeLinecap="round" strokeDasharray="400 1490">
          <circle className="sp-arc sp-a1" cx="512" cy="512" r="300" />
          <circle className="sp-arc sp-a2" cx="512" cy="512" r="300" />
          <circle className="sp-arc sp-a3" cx="512" cy="512" r="300" />
        </g>
        <circle className="sp-pupil" cx="512" cy="512" r="140" />
      </svg>
    </div>
  );
}
