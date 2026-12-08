/**
 * Aviso sonoro do fim de turno: duas notas curtas, sintetizadas, em volume
 * baixo. Sem arquivo de áudio e sem repetir.
 */
let ctx: AudioContext | null = null;

export function tocarAviso(falhou: boolean): void {
  try {
    ctx ??= new AudioContext();
    const agora = ctx.currentTime;
    // Subindo quando concluiu, descendo quando falhou ou parou.
    const notas = falhou ? [660, 440] : [660, 990];
    notas.forEach((freq, i) => {
      const osc = ctx!.createOscillator();
      const ganho = ctx!.createGain();
      const t = agora + i * 0.14;
      osc.type = "sine";
      osc.frequency.value = freq;
      ganho.gain.setValueAtTime(0, t);
      ganho.gain.linearRampToValueAtTime(0.06, t + 0.015);
      ganho.gain.exponentialRampToValueAtTime(0.0001, t + 0.22);
      osc.connect(ganho).connect(ctx!.destination);
      osc.start(t);
      osc.stop(t + 0.24);
    });
  } catch {
    // Sem saída de áudio: o aviso visual continua.
  }
}
