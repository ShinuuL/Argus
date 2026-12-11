/**
 * Rótulos em português dos enums e das ações da trilha.
 *
 * O backend grava chave estável (`tarefa.iniciou`, `denied`), e a tradução mora
 * só aqui: mudar o texto da tela não pode mudar o que está gravado, senão o
 * filtro por ação deixa de casar com os eventos antigos.
 */

/** Ações emitidas hoje. Ação sem entrada aparece com a chave crua, de propósito:
 *  emissor novo tem de ficar visível, não sumir num rótulo genérico. */
export const ACTION_LABELS: Record<string, string> = {
  "tarefa.criou": "Conversa criada",
  "tarefa.retomou": "Conversa retomada",
  "tarefa.trocou_provedor": "Agente trocado na conversa",
  "worktree.criou": "Cópia isolada criada",
  "tarefa.iniciou": "Conversa começou",
  "tarefa.terminou": "Conversa terminou",
  "tarefa.cancelou": "Conversa cancelada",
  "tarefa.falhou": "Conversa falhou",
  "tarefa.concorrente": "Outra conversa no Direto na mesma pasta",
  "hook.executou": "Hook executado",
  "worktree.aplicou": "Alterações aplicadas",
  "worktree.descartou": "Alterações descartadas",
  "ferramenta.negada": "Ferramenta negada",
  "comando.bloqueado": "Comando nocivo bloqueado",
  "comando.executou": "Comando executado",
  "arquivo.lido": "Arquivo lido (credencial ou fora do projeto)",
  "auditoria.retencao": "Retenção da trilha",
  "auditoria.alerta": "Alerta de falhas repetidas",
  "processo.encerrou": "Processo encerrado",
  "servidor.reiniciou": "Servidor reiniciado",
  "permissao.comandos_alterou": "Comandos liberados alterados",
  "remoto.ligou": "Acesso remoto ligado",
  "remoto.desligou": "Acesso remoto desligado",
  "remoto.pareou": "Aparelho pareado",
  "remoto.revogou": "Pareamento revogado",
  "remoto.auth_falhou": "Falha de autenticação",
};

export function actorLabel(v: string): string {
  return { user: "Usuário", agent: "Agente", system: "Argus", device: "Aparelho" }[v] ?? v;
}

export function originLabel(v: string): string {
  return { desktop: "Janela", mobile: "Celular", cli: "CLI", remote: "Remoto", module: "Módulo" }[v] ?? v;
}

export function decisionLabel(v: string): string {
  return { allowed: "Permitido", denied: "Negado", not_applicable: "Não se aplica" }[v] ?? v;
}

export function resultLabel(v: string): string {
  return { success: "Sucesso", failure: "Falha", partial: "Parcial" }[v] ?? v;
}
